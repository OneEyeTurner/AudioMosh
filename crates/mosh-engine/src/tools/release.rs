//! What a release of yt-dlp or Deno holds for this computer, and how to read it. Pure: no I/O.

use std::cmp::Ordering;

/// The two GitHub repositories AudioMosh downloads programs from, and no others.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Repo {
    YtDlp,
    Deno,
}

impl Repo {
    /// `owner/name` on github.com.
    pub fn slug(self) -> &'static str {
        match self {
            Repo::YtDlp => "yt-dlp/yt-dlp",
            Repo::Deno => "denoland/deno",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Repo::YtDlp => "yt-dlp",
            Repo::Deno => "Deno",
        }
    }
}

/// The release files for one OS and CPU.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Platform {
    /// yt-dlp's standalone build, which carries its own Python and the yt-dlp-ejs scripts.
    pub ytdlp: &'static str,
    /// Deno's target triple, which names its zip and checksum files.
    pub deno: &'static str,
    pub windows: bool,
}

impl Platform {
    /// The program's name in the managed folder.
    pub fn ytdlp_file(self) -> &'static str {
        if self.windows { "yt-dlp.exe" } else { "yt-dlp" }
    }

    pub fn deno_file(self) -> &'static str {
        if self.windows { "deno.exe" } else { "deno" }
    }

    pub fn deno_zip(self) -> String {
        format!("deno-{}.zip", self.deno)
    }

    /// The checksum of the zip.
    pub fn deno_zip_sum(self) -> String {
        format!("deno-{}.zip.sha256sum", self.deno)
    }

    /// The checksum of the program inside the zip.
    pub fn deno_sum(self) -> String {
        format!("deno-{}.sha256sum", self.deno)
    }
}

/// The files for `os`, `arch` and `env` as Rust names them (`std::env::consts`, `target_env`),
/// or `None` where either project publishes no build. Linux needs glibc: Deno has no musl build.
/// 32-bit Windows has no Deno either.
pub fn platform(os: &str, arch: &str, env: &str) -> Option<Platform> {
    let (ytdlp, deno, windows) = match (os, arch) {
        ("linux", "x86_64") if env == "gnu" => ("yt-dlp_linux", "x86_64-unknown-linux-gnu", false),
        ("linux", "aarch64") if env == "gnu" => {
            ("yt-dlp_linux_aarch64", "aarch64-unknown-linux-gnu", false)
        }
        // A universal build for both CPUs.
        ("macos", "x86_64") => ("yt-dlp_macos", "x86_64-apple-darwin", false),
        ("macos", "aarch64") => ("yt-dlp_macos", "aarch64-apple-darwin", false),
        ("windows", "x86_64") => ("yt-dlp.exe", "x86_64-pc-windows-msvc", true),
        ("windows", "aarch64") => ("yt-dlp_arm64.exe", "aarch64-pc-windows-msvc", true),
        _ => return None,
    };
    Some(Platform {
        ytdlp,
        deno,
        windows,
    })
}

/// This build's platform.
pub fn current() -> Option<Platform> {
    let env = if cfg!(target_env = "gnu") {
        "gnu"
    } else if cfg!(target_env = "musl") {
        "musl"
    } else if cfg!(target_env = "msvc") {
        "msvc"
    } else {
        ""
    };
    platform(std::env::consts::OS, std::env::consts::ARCH, env)
}

/// A release tag, which goes into a URL path and a file: short, plain ASCII, and a version.
pub fn valid_tag(tag: &str) -> bool {
    (1..=64).contains(&tag.len())
        && tag
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
        && Version::parse(tag).is_some()
}

/// A release version: yt-dlp's `2026.11.30` or `2026.11.30.1`, Deno's `v2.5.6`. Only numbers
/// separated by dots, so a prerelease such as `v2.6.0-rc.1` is not a version to install.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version(Vec<u64>);

impl Version {
    pub fn parse(tag: &str) -> Option<Version> {
        let s = tag.strip_prefix('v').unwrap_or(tag);
        let parts = s
            .split('.')
            .map(|p| {
                let ok = (1..=10).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit());
                ok.then(|| p.parse().ok()).flatten()
            })
            .collect::<Option<Vec<u64>>>()?;
        (1..=6).contains(&parts.len()).then_some(Version(parts))
    }
}

impl Ord for Version {
    /// Missing parts count as 0, so `2026.11.30` equals `2026.11.30.0` and is older than
    /// `2026.11.30.1`.
    fn cmp(&self, other: &Self) -> Ordering {
        let n = self.0.len().max(other.0.len());
        let at = |v: &Version, i: usize| v.0.get(i).copied().unwrap_or(0);
        (0..n)
            .map(|i| at(self, i).cmp(&at(other, i)))
            .find(|o| o.is_ne())
            .unwrap_or(Ordering::Equal)
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Whether `latest` should replace `installed`. Never a downgrade, and never a tag that is not a
/// plain version.
pub fn is_newer(latest: &str, installed: &str) -> bool {
    match (Version::parse(latest), Version::parse(installed)) {
        (Some(l), Some(i)) => l > i,
        (Some(_), None) => true,
        _ => false,
    }
}

pub const HOUR_MS: u64 = 60 * 60 * 1000;
pub const DAY_MS: u64 = 24 * HOUR_MS;
pub const WEEK_MS: u64 = 7 * DAY_MS;

/// How often each program is checked for a newer release: YouTube breaks old yt-dlp within
/// weeks, while a Deno that runs yt-dlp's scripts stays good for months.
pub fn every(repo: Repo) -> u64 {
    match repo {
        Repo::YtDlp => DAY_MS,
        Repo::Deno => WEEK_MS,
    }
}

/// Whether a check is due, given when the last one was `due_at`. A `due_at` further ahead than
/// one interval means the clock went back, so the check runs rather than wait for it.
pub fn due(due_at: Option<u64>, now_ms: u64, every_ms: u64) -> bool {
    match due_at {
        None => true,
        Some(at) => now_ms >= at || at - now_ms > every_ms,
    }
}

/// When to check again: one interval after a check that worked, an hour after one that failed,
/// so a GitHub hiccup does not leave a broken yt-dlp in place for a day.
pub fn next_due(now_ms: u64, ok: bool, every_ms: u64) -> u64 {
    now_ms.saturating_add(if ok { every_ms } else { HOUR_MS.min(every_ms) })
}

/// A SHA-256 digest from 64 hex digits.
fn hex32(s: &str) -> Option<[u8; 32]> {
    if s.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, pair) in s.as_bytes().chunks(2).enumerate() {
        let hi = (pair[0] as char).to_digit(16)?;
        let lo = (pair[1] as char).to_digit(16)?;
        out[i] = (hi * 16 + lo) as u8;
    }
    Some(out)
}

pub fn hex(digest: &[u8]) -> String {
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

/// The digest `sha256sum` and `shasum -a 256` list for `name`: lines of 64 hex digits, a space,
/// a space or `*` (binary mode), and the file name. Two different digests for one name mean
/// the file cannot be trusted to say which.
fn shasum_line(text: &str, name: &str) -> Result<Option<[u8; 32]>, ()> {
    let mut found = None;
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        let (Some(digest), Some(rest)) = (line.get(..64), line.get(64..)) else {
            continue;
        };
        let file = rest.strip_prefix("  ").or_else(|| rest.strip_prefix(" *"));
        if file != Some(name) {
            continue;
        }
        let Some(d) = hex32(digest) else { continue };
        match found {
            Some(prev) if prev != d => return Err(()),
            _ => found = Some(d),
        }
    }
    Ok(found)
}

/// yt-dlp's `SHA2-256SUMS`: the digest of `name`, if listed exactly once (or listed twice the
/// same).
pub fn parse_sha256sums(text: &str, name: &str) -> Option<[u8; 32]> {
    shasum_line(text, name).ok().flatten()
}

/// The text of a checksum file, which may be UTF-8 with or without a byte order mark, or
/// UTF-16LE with one (Windows PowerShell's `>` writes that).
fn decode(bytes: &[u8]) -> Option<String> {
    if let Some(rest) = bytes.strip_prefix(&[0xff, 0xfe]) {
        if rest.len() % 2 != 0 {
            return None;
        }
        let units: Vec<u16> = rest
            .chunks(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        return String::from_utf16(&units).ok();
    }
    let bytes = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes);
    String::from_utf8(bytes.to_vec()).ok()
}

/// One of Deno's `.sha256sum` files: the digest of `name`. The Linux and macOS builds write
/// `shasum -a 256` lines. The Windows build writes PowerShell's `Get-FileHash | Format-List`:
/// `Algorithm : SHA256`, `Hash : <HEX>` and `Path : <build folder>\<name>` lines.
pub fn parse_deno_sum(bytes: &[u8], name: &str) -> Option<[u8; 32]> {
    let text = decode(bytes)?;
    if let Ok(Some(d)) = shasum_line(&text, name) {
        return Some(d);
    }
    let (mut algorithm, mut digest, mut path) = (None, None, None);
    for line in text.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let (key, value) = (key.trim(), value.trim());
        let slot = match key.to_ascii_lowercase().as_str() {
            "algorithm" => &mut algorithm,
            "hash" => &mut digest,
            "path" => &mut path,
            _ => continue,
        };
        if slot.is_some() {
            return None; // one file per checksum file
        }
        *slot = Some(value);
    }
    let file = path?.rsplit(['\\', '/']).next()?;
    if !algorithm?.eq_ignore_ascii_case("SHA256") || file != name {
        return None;
    }
    hex32(digest?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_os_and_cpu_gets_its_own_files() {
        let p = |os, arch, env| platform(os, arch, env).map(|p| (p.ytdlp, p.deno));
        assert_eq!(
            p("linux", "x86_64", "gnu"),
            Some(("yt-dlp_linux", "x86_64-unknown-linux-gnu"))
        );
        assert_eq!(
            p("linux", "aarch64", "gnu"),
            Some(("yt-dlp_linux_aarch64", "aarch64-unknown-linux-gnu"))
        );
        assert_eq!(
            p("macos", "aarch64", ""),
            Some(("yt-dlp_macos", "aarch64-apple-darwin"))
        );
        assert_eq!(
            p("macos", "x86_64", ""),
            Some(("yt-dlp_macos", "x86_64-apple-darwin"))
        );
        assert_eq!(
            p("windows", "x86_64", "msvc"),
            Some(("yt-dlp.exe", "x86_64-pc-windows-msvc"))
        );
        assert_eq!(
            p("windows", "aarch64", "msvc"),
            Some(("yt-dlp_arm64.exe", "aarch64-pc-windows-msvc"))
        );
        // No Deno for these.
        assert_eq!(p("linux", "x86_64", "musl"), None);
        assert_eq!(p("windows", "x86", "msvc"), None);
        assert_eq!(p("linux", "arm", "gnu"), None);
        assert_eq!(p("freebsd", "x86_64", ""), None);

        let w = platform("windows", "x86_64", "msvc").unwrap();
        assert_eq!((w.ytdlp_file(), w.deno_file()), ("yt-dlp.exe", "deno.exe"));
        assert_eq!(w.deno_zip(), "deno-x86_64-pc-windows-msvc.zip");
        assert_eq!(
            w.deno_zip_sum(),
            "deno-x86_64-pc-windows-msvc.zip.sha256sum"
        );
        assert_eq!(w.deno_sum(), "deno-x86_64-pc-windows-msvc.sha256sum");
        let l = platform("linux", "x86_64", "gnu").unwrap();
        assert_eq!((l.ytdlp_file(), l.deno_file()), ("yt-dlp", "deno"));
    }

    #[test]
    fn this_build_has_a_platform_where_ci_runs() {
        if cfg!(any(
            all(
                target_os = "linux",
                target_arch = "x86_64",
                target_env = "gnu"
            ),
            target_os = "macos",
            all(target_os = "windows", target_arch = "x86_64")
        )) {
            assert!(current().is_some());
        }
    }

    #[test]
    fn versions_compare_by_number_and_never_downgrade() {
        assert!(is_newer("2026.12.01", "2026.11.30"));
        assert!(is_newer("2026.11.30.1", "2026.11.30"));
        assert!(is_newer("2026.11.30", "2025.12.31"));
        assert!(is_newer("v2.10.0", "v2.9.9"), "numeric, not text");
        assert!(is_newer("v3.0.0", "v2.99"));
        assert!(!is_newer("2026.11.30", "2026.11.30"));
        assert!(!is_newer("2026.11.30.0", "2026.11.30"));
        assert!(!is_newer("2026.11.29", "2026.11.30"));
        assert!(
            !is_newer("v2.6.0-rc.1", "v2.5.6"),
            "a prerelease is no version"
        );
        assert!(!is_newer("latest", "v2.5.6"));
        assert!(is_newer("v2.5.6", "garbage"), "a broken record is replaced");
        assert_eq!(
            Version::parse("v1.02.3"),
            Some(Version(vec![1, 2, 3])),
            "leading zeros"
        );
        for bad in [
            "",
            "v",
            "1..2",
            "1.2.",
            ".1",
            "1.2.3.4.5.6.7",
            "12345678901",
            "1.2a",
            "+1",
            " 1",
        ] {
            assert_eq!(Version::parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn tags_are_plain_versions() {
        for ok in ["2026.11.30", "2026.11.30.1", "v2.5.6"] {
            assert!(valid_tag(ok), "{ok}");
        }
        for bad in [
            "",
            "v2.6.0-rc.1",
            "../x",
            "2026.11.30/..",
            "2026 11 30",
            "%2e%2e",
            "v2.5.6?x",
        ] {
            assert!(!valid_tag(bad), "{bad}");
        }
        assert!(!valid_tag(&"1.".repeat(40)));
    }

    #[test]
    fn checks_run_once_an_interval_and_retry_failures_within_the_hour() {
        let t = 1_000_000 * HOUR_MS;
        assert!(due(None, t, DAY_MS), "never checked");
        let after_ok = next_due(t, true, DAY_MS);
        assert_eq!(after_ok, t + DAY_MS);
        assert!(!due(Some(after_ok), t + 1, DAY_MS));
        assert!(!due(Some(after_ok), t + DAY_MS - 1, DAY_MS));
        assert!(due(Some(after_ok), t + DAY_MS, DAY_MS));
        assert!(!due(
            Some(next_due(t, true, WEEK_MS)),
            t + 6 * DAY_MS,
            WEEK_MS
        ));
        assert!(due(Some(next_due(t, true, WEEK_MS)), t + WEEK_MS, WEEK_MS));
        let after_fail = next_due(t, false, DAY_MS);
        assert!(!due(Some(after_fail), t + HOUR_MS - 1, DAY_MS));
        assert!(due(Some(after_fail), t + HOUR_MS, DAY_MS));
        // The clock went back a week: check now rather than in eight days.
        assert!(due(Some(after_ok), t - WEEK_MS, DAY_MS));
        assert_eq!(every(Repo::YtDlp), DAY_MS);
        assert_eq!(every(Repo::Deno), WEEK_MS);
        assert_eq!(next_due(u64::MAX, true, DAY_MS), u64::MAX);
    }

    const A: &str = "cf692289fc5216cb6b5456d8273ae695bc0e5879094999a699b63966e4ad4781";
    const B: &str = "0123456789ABCDEF0123456789abcdef0123456789abcdef0123456789abcdef";

    #[test]
    fn sha256sums_give_the_named_file_only() {
        let text =
            format!("{B}  yt-dlp\n{A}  yt-dlp_linux\r\n{B} *yt-dlp.exe\n{B}  yt-dlp_linux.zip\n");
        assert_eq!(parse_sha256sums(&text, "yt-dlp_linux"), hex32(A));
        assert_eq!(
            parse_sha256sums(&text, "yt-dlp.exe"),
            hex32(B),
            "binary mode, upper case"
        );
        assert_eq!(parse_sha256sums(&text, "yt-dlp_macos"), None);
        assert_eq!(parse_sha256sums(&text, "linux"), None, "whole names only");
        let twice = format!("{A}  yt-dlp_linux\n{B}  yt-dlp_linux\n");
        assert_eq!(parse_sha256sums(&twice, "yt-dlp_linux"), None, "ambiguous");
        let same = format!("{A}  yt-dlp_linux\n{A}  yt-dlp_linux\n");
        assert_eq!(parse_sha256sums(&same, "yt-dlp_linux"), hex32(A));
        let short = format!("{}  yt-dlp_linux\n", &A[1..]);
        assert_eq!(parse_sha256sums(&short, "yt-dlp_linux"), None);
        let one_space = format!("{A} yt-dlp_linux\n");
        assert_eq!(parse_sha256sums(&one_space, "yt-dlp_linux"), None);
        let not_hex = format!("{}g  yt-dlp_linux\n", &A[1..]);
        assert_eq!(parse_sha256sums(&not_hex, "yt-dlp_linux"), None);
        assert_eq!(
            parse_sha256sums("é".repeat(40).as_str(), "x"),
            None,
            "no panic on UTF-8"
        );
    }

    #[test]
    fn deno_reads_the_windows_checksum_file_it_publishes() {
        // Deno v2.9.8's own file: PowerShell's Format-List, CRLF, a Path on the build machine.
        let real = include_bytes!("testdata/deno-v2.9.8-x86_64-pc-windows-msvc.zip.sha256sum");
        let want = hex32("CBA84B26E0DF5AE7F74FC66B86A95B866872A86292EBD84FA1E959927EDD93BF");
        assert!(want.is_some());
        assert_eq!(
            parse_deno_sum(real, "deno-x86_64-pc-windows-msvc.zip"),
            want
        );
        assert_eq!(
            parse_deno_sum(real, "deno-aarch64-pc-windows-msvc.zip"),
            None
        );
    }

    #[test]
    fn deno_sums_read_in_both_formats() {
        let unix = format!("{A}  deno-x86_64-unknown-linux-gnu.zip\n");
        assert_eq!(
            parse_deno_sum(unix.as_bytes(), "deno-x86_64-unknown-linux-gnu.zip"),
            hex32(A)
        );
        assert_eq!(parse_deno_sum(unix.as_bytes(), "deno"), None);
        let program = format!("{A}  deno\n");
        assert_eq!(parse_deno_sum(program.as_bytes(), "deno"), hex32(A));

        let upper = A.to_ascii_uppercase();
        let pwsh = format!(
            "\r\n\r\nAlgorithm : SHA256\r\nHash      : {upper}\r\nPath      : D:\\a\\deno\\deno\\target\\release\\deno-x86_64-pc-windows-msvc.zip\r\n\r\n\r\n"
        );
        let name = "deno-x86_64-pc-windows-msvc.zip";
        assert_eq!(parse_deno_sum(pwsh.as_bytes(), name), hex32(A));
        assert_eq!(
            parse_deno_sum(pwsh.as_bytes(), "deno.exe"),
            None,
            "another file"
        );
        // With a UTF-8 byte order mark, and as UTF-16LE from Windows PowerShell 5.
        let bom = [&[0xef, 0xbb, 0xbf][..], pwsh.as_bytes()].concat();
        assert_eq!(parse_deno_sum(&bom, name), hex32(A));
        let utf16: Vec<u8> = [0xff, 0xfe]
            .into_iter()
            .chain(pwsh.encode_utf16().flat_map(u16::to_le_bytes))
            .collect();
        assert_eq!(parse_deno_sum(&utf16, name), hex32(A));
        assert_eq!(parse_deno_sum(&utf16[..utf16.len() - 1], name), None);

        let md5 = pwsh.replace("SHA256", "MD5");
        assert_eq!(parse_deno_sum(md5.as_bytes(), name), None);
        let two = format!("{pwsh}Hash : {B}\r\n");
        assert_eq!(parse_deno_sum(two.as_bytes(), name), None, "two hashes");
        let no_path = pwsh.replace("Path", "Where");
        assert_eq!(parse_deno_sum(no_path.as_bytes(), name), None);
        let slash = format!("Algorithm : SHA256\nHash : {A}\nPath : /tmp/build/{name}\n");
        assert_eq!(parse_deno_sum(slash.as_bytes(), name), hex32(A));
        assert_eq!(
            parse_deno_sum(b"\xff\xfe\x00\xd8", name),
            None,
            "lone surrogate"
        );
        assert_eq!(parse_deno_sum(b"\x80\x81", name), None);
    }
}
