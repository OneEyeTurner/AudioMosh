//! The log file a friend can send when a share goes wrong on a computer the team does not have: a
//! Windows release build has no console. It holds what `mosh_audio::log` is told and is never read
//! back. Nothing sends it anywhere.
//!
//! The types that hold a secret already leave it out of `Debug`. [`scrub`] is the second guard: no
//! line reaches the file without it.

use std::fs::File;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use regex::{Captures, Regex};
use tauri::{AppHandle, Manager};
use tauri_plugin_opener::OpenerExt;

use crate::commands::Res;

const FILE: &str = "audiomosh.log";
/// The full file moves here, over the one before it.
const OLD_EXTENSION: &str = "1.log";
/// The most bytes of one file, so the two take 1 MiB at most.
const MAX_BYTES: u64 = 512 * 1024;
/// The most bytes of a note, before its time and area.
const MAX_TEXT_BYTES: usize = 2 * 1024;

fn path(app: &AppHandle) -> Option<PathBuf> {
    let folder = app.path().app_local_data_dir().map(|d| d.join("logs"));
    crate::files::beside_identity(folder, FILE)
}

/// Writes every later note to the log file, the app's version and the system first.
pub fn setup(app: &AppHandle) {
    let Some(path) = path(app) else { return };
    // One writer at a time, or two could both move a full file.
    let path = Mutex::new(path);
    mosh_audio::log::set_sink(move |area, text| {
        let path = path.lock().unwrap_or_else(PoisonError::into_inner);
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        // A full disk costs the note, never the share.
        let _ = append(&path, now.map_or(0, |d| d.as_secs()), area, text);
    });
    let version = &app.package_info().version;
    mosh_audio::log::note("app", || {
        let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
        format!("AudioMosh {version} on {os} {arch}")
    });
}

/// Shows the log file in the system's file manager.
#[tauri::command]
pub fn show_log(app: AppHandle) -> Res<()> {
    let failed = |e: String| format!("AudioMosh could not show its log: {e}");
    let path = path(&app).ok_or_else(|| failed("this system names no data folder".into()))?;
    open(&path).map_err(|e| failed(e.to_string()))?;
    app.opener()
        .reveal_item_in_dir(path)
        .map_err(|e| failed(e.to_string()))
}

/// Opens the log to add to it, and makes it when it is missing. Only its user may read it.
fn open(path: &Path) -> io::Result<File> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.append(true).create(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    opts.open(path)
}

/// Adds one line. The file is opened for each, since notes are rare and a user may delete it.
fn append(path: &Path, unix_s: u64, area: &str, text: &str) -> io::Result<()> {
    let text = scrub(text);
    let text = &text[..text.floor_char_boundary(MAX_TEXT_BYTES)];
    let line = format!("{} {area} {text}\n", utc(unix_s));
    let mut file = open(path)?;
    if file.metadata()?.len() + line.len() as u64 > MAX_BYTES {
        drop(file);
        // When it cannot move, the line is lost and the file stays within its size.
        std::fs::rename(path, path.with_extension(OLD_EXTENSION))?;
        file = open(path)?;
    }
    file.write_all(line.as_bytes())
}

/// `text` on one line, without room tickets and links, Discord ids, tokens, what follows `?` or `#`
/// in a URL, and the user's name in a path. Application User Model IDs stay whole: the log is
/// there to compare them.
pub fn scrub(text: &str) -> String {
    static LINK: LazyLock<Regex> = LazyLock::new(|| regex(r"(?i)audiomosh(-dev)?://\S*"));
    // As `.github/scripts/proof-scan.sh` finds tickets and join codes.
    static TICKET: LazyLock<Regex> = LazyLock::new(|| regex(r"(?i)mosh[0-9il|z][a-z0-9]{16,}"));
    // A Windows user name may hold spaces, so it ends where the path goes on, or the text does.
    static WINDOWS_HOME: LazyLock<Regex> =
        LazyLock::new(|| regex(r#"(?i)(\\+users\\+|[a-z]:/+users/+)[^\\/:"]+"#));
    static UNIX_HOME: LazyLock<Regex> = LazyLock::new(|| regex(r#"(/home/+|/Users/+)[^/\s:"']+"#));
    static DISCORD_ID: LazyLock<Regex> = LazyLock::new(|| regex("[0-9]{17,}"));
    // Discord's tokens have about 30 characters. A package family, a name and the 13 characters of
    // its publisher's hash, can be as long: group 1 takes it first and keeps it.
    static TOKEN: LazyLock<Regex> = LazyLock::new(|| {
        regex(r"\b([A-Za-z0-9.-]{3,50}_[0-9a-hjkmnp-tv-z]{13})\b|[A-Za-z0-9_-]{24,}")
    });
    let line = text.replace(char::is_control, " ");
    let line = LINK.replace_all(&line, "[link]");
    let line = mosh_engine::fetch::redact_urls(&line);
    let line = TICKET.replace_all(&line, "[ticket]");
    let line = WINDOWS_HOME.replace_all(&line, "${1}[user]");
    let line = UNIX_HOME.replace_all(&line, "${1}[user]");
    let line = DISCORD_ID.replace_all(&line, "[id]");
    let keep = |found: &Captures| found.get(1).map_or("[token]", |m| m.as_str()).to_owned();
    TOKEN.replace_all(&line, keep).into_owned()
}

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a fixed pattern")
}

/// `2027-01-01T16:20:03Z` for a Unix time.
fn utc(unix_s: u64) -> String {
    let (days, s) = (unix_s / 86_400, unix_s % 86_400);
    // Howard Hinnant's `civil_from_days`: years start in March, so a leap day ends its year.
    let days = days + 719_468;
    let (era, day) = (days / 146_097, days % 146_097);
    let year = (day - day / 1_460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let d = day - (153 * month + 2) / 5 + 1;
    let m = if month < 10 { month + 3 } else { month - 9 };
    let y = era * 400 + year + u64::from(m <= 2);
    let (hour, min, sec) = (s / 3_600, s / 60 % 60, s % 60);
    format!("{y:04}-{m:02}-{d:02}T{hour:02}:{min:02}:{sec:02}Z")
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine as _;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use iroh::{EndpointAddr, RelayUrl, SecretKey, TransportAddr};
    use mosh_core::discord::{AccessToken, RefreshToken};
    use mosh_core::ids::PeerId;
    use mosh_core::invite::InviteToken;
    use mosh_core::pass::{KeyId, ServiceKey};
    use mosh_engine::RoomTicket;

    /// 2027-01-01T16:20:03Z.
    const NOW: u64 = 1_798_820_403;

    fn fresh(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mosh-log-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir.join("logs").join(FILE)
    }

    fn clean_up(path: &Path) {
        std::fs::remove_dir_all(path.parent().unwrap().parent().unwrap()).unwrap();
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// Each secret as the real types write it, past their `Debug`, which already hides it.
    fn secrets() -> Vec<String> {
        let host = SecretKey::from_bytes(&[3; 32]).public();
        let invite = InviteToken(std::array::from_fn(|i| (i * 37 + 11) as u8));
        let ticket = RoomTicket {
            addr: EndpointAddr::from_parts(
                host,
                [
                    TransportAddr::Ip("192.0.2.7:4433".parse().unwrap()),
                    TransportAddr::Relay(
                        "https://relay.example.net./".parse::<RelayUrl>().unwrap(),
                    ),
                ],
            ),
            invite,
        };
        let access = AccessToken::parse("6qrZcUqja7812RVdnEKjpzOL4CvHBF").unwrap();
        let refresh = RefreshToken::parse("D43f5y0ahjqew82jZ4NViEr2YafMKhG").unwrap();
        let service = SecretKey::from_bytes(&[5; 32]);
        let device = PeerId(*host.as_bytes());
        let pass = mosh_engine::test_pass(&service, KeyId(1), 123_456_789_012_345_678, device);
        let pass = pass.unwrap();
        let key = ServiceKey {
            id: KeyId(1),
            public: *service.public().as_bytes(),
        };
        let issued = pass.expires_at_ms() - 1;
        let discord = pass.verify(&[key], &device, issued).unwrap().discord();
        vec![
            ticket.to_string(),
            ticket.to_string().to_uppercase(),
            ticket.join_code(),
            ticket.page_link(false),
            ticket.page_link(true),
            format!("audiomosh://join/{ticket}"),
            format!("audiomosh-dev://join/{}/", ticket.join_code()),
            hex(&invite.0),
            URL_SAFE_NO_PAD.encode([invite.0, invite.0].concat()),
            access.expose().to_owned(),
            refresh.expose().to_owned(),
            hex(&pass.to_bytes()),
            URL_SAFE_NO_PAD.encode(pass.to_bytes()),
            discord.get().to_string(),
        ]
    }

    #[test]
    fn no_secret_reaches_the_file_and_an_aumid_report_stays_whole() {
        let path = fresh("secrets");
        for secret in secrets() {
            for text in [
                secret.clone(),
                format!("it failed: {secret}"),
                format!("{{\"key\":\"{secret}\"}},"),
                format!("(key={secret}) at\n{secret}"),
            ] {
                append(&path, NOW, "test", &text).unwrap();
                let file = std::fs::read_to_string(&path).unwrap();
                let line = file.lines().last().unwrap();
                // Nor a part of it, besides the invite page's own address. A Discord id has 18 digits.
                let secret = secret
                    .strip_prefix(mosh_engine::JOIN_PAGE)
                    .unwrap_or(&secret);
                for part in secret.as_bytes().windows(secret.len().min(24)) {
                    let part = std::str::from_utf8(part).unwrap();
                    assert!(!line.contains(part), "{part} of {secret} in {line}");
                }
            }
        }
        for (text, want) in [
            (
                r"C:\Users\Ada Lovelace\AppData\x.exe: no",
                r"C:\Users\[user]\AppData\x.exe: no",
            ),
            (
                r#""c:\\users\\ada\\x.exe""#,
                r#""c:\\users\\[user]\\x.exe""#,
            ),
            ("C:/Users/Ada Lovelace/x", "C:/Users/[user]/x"),
            (r"no C:\Users\Ada Lovelace", r"no C:\Users\[user]"),
            ("/home/ada/x is missing", "/home/[user]/x is missing"),
            (
                "/Users/ada/Music and /home/ada",
                "/Users/[user]/Music and /home/[user]",
            ),
            (
                "https://cdn.example.net/a.jpg?token=abc#x failed",
                "https://cdn.example.net/a.jpg?… failed",
            ),
        ] {
            append(&path, NOW, "test", text).unwrap();
            let file = std::fs::read_to_string(&path).unwrap();
            let line = file.lines().last().unwrap();
            assert_eq!(line, format!("2027-01-01T16:20:03Z test {want}"));
        }

        // Each rule by its own mark, so a narrower token rule cannot hide a broken one.
        let ticket = &secrets()[0];
        assert_eq!(scrub(ticket), "[ticket]");
        assert_eq!(scrub(&format!("audiomosh://join/{ticket} x")), "[link] x");
        assert_eq!(scrub("id 123456789012345678."), "id [id].");

        let report = "apps [(a name), AMPLibraryAgent]; sessions: \
             AppleInc.AppleMusicWin_nzyj5cx40ttqa!App matched: Family, \
             Contoso.AMusicPlayerWithALongName_8wekyb3d8bbwe!App unmatched, \
             SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify unmatched, \
             308046B0AF4A39CB unmatched, Chrome.UserData unmatched, \
             com.squirrel.Discord.Discord unmatched; processes: AMPLibraryAgent (AUMID none, \
             families AppleInc.AppleMusicWin_nzyj5cx40ttqa)";
        append(&path, NOW, "playing", report).unwrap();
        let file = std::fs::read_to_string(&path).unwrap();
        assert!(file.ends_with(&format!("\n2027-01-01T16:20:03Z playing {report}\n")));
        clean_up(&path);
    }

    #[test]
    fn a_full_file_moves_to_the_one_old_file_and_both_stay_in_bounds() {
        let path = fresh("rotation");
        let old = path.with_file_name("audiomosh.1.log");
        // Longer than a line may be, and its cut falls inside a character.
        let text = "é ".repeat(MAX_TEXT_BYTES);
        let size = |p: &Path| std::fs::metadata(p).map_or(0, |m| m.len());
        append(&path, NOW, "test", "the first line").unwrap();
        let mut moves = 0;
        for _ in 0..700 {
            let before = size(&path);
            append(&path, NOW, "test", &text).unwrap();
            moves += u32::from(size(&path) < before);
            assert!(size(&path) <= MAX_BYTES && size(&old) <= MAX_BYTES);
        }
        assert_eq!(
            moves, 2,
            "700 lines of 2 KiB fill two files and start a third"
        );
        assert!(!std::fs::read_to_string(&old).unwrap().contains("first"));
        let file = std::fs::read_to_string(&path).unwrap();
        assert!(file.lines().all(|l| l.len() <= MAX_TEXT_BYTES + 32));
        let files = std::fs::read_dir(path.parent().unwrap()).unwrap().count();
        assert_eq!(files, 2);
        #[cfg(unix)]
        for p in [&path, &old] {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(p).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        clean_up(&path);
    }

    #[test]
    fn a_time_reads_as_its_utc_date() {
        for (unix_s, want) in [
            (0, "1970-01-01T00:00:00Z"),
            (951_782_399, "2000-02-28T23:59:59Z"),
            (951_782_400, "2000-02-29T00:00:00Z"),
            (951_868_800, "2000-03-01T00:00:00Z"),
            (NOW, "2027-01-01T16:20:03Z"),
            (4_107_542_400, "2100-03-01T00:00:00Z"),
        ] {
            assert_eq!(utc(unix_s), want);
        }
    }
}
