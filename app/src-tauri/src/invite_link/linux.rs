//! Registers the AppImage as the handler of the app's link scheme. Nothing installs an AppImage,
//! so each start from inside one writes a hidden desktop entry that runs it with the link, and
//! makes it the default for `x-scheme-handler/<scheme>`. Packages that install, and debug builds,
//! never get here.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The `Exec` argument for `path`, or `None` for a path the Desktop Entry rules cannot carry. A
/// path of letters, digits and `/._-+,@` goes as it is: `xdg-open`, on a desktop it does not
/// recognize, splits `Exec` at spaces and runs the first word with its quotes. Any other path is
/// quoted and escaped. The string rules apply before the quoting rules, so a backslash is written
/// as four and `"`, `` ` `` and `$` as two backslashes and the character. A `%` is doubled, so it
/// is not a field code.
pub fn exec_arg(path: &str) -> Option<String> {
    if !path.starts_with('/') || path.chars().any(char::is_control) {
        return None;
    }
    let plain = |c: char| c.is_ascii_alphanumeric() || "/._-+,@".contains(c);
    if path.chars().all(plain) {
        return Some(path.to_owned());
    }
    let mut q = String::with_capacity(path.len() + 2);
    q.push('"');
    for c in path.chars() {
        match c {
            '"' | '`' | '$' => {
                q.push_str(r"\\");
                q.push(c);
            }
            '\\' => q.push_str(r"\\\\"),
            '%' => q.push_str("%%"),
            c => q.push(c),
        }
    }
    q.push('"');
    Some(q)
}

/// The desktop entry's file name. It carries the identifier, so AudioMosh and AudioMosh Dev each
/// keep their own.
pub fn file_name(identifier: &str) -> String {
    format!("{identifier}-handler.desktop")
}

/// The hidden desktop entry that opens links with the AppImage at `exec`.
pub fn entry(name: &str, exec: &str, schemes: &[String]) -> String {
    let types: String = schemes
        .iter()
        .map(|s| format!("x-scheme-handler/{s};"))
        .collect();
    format!(
        "[Desktop Entry]\nType=Application\nName={name}\nComment=Opens {name} invite links\n\
         Exec={exec} %u\nTerminal=false\nNoDisplay=true\nMimeType={types}\n"
    )
}

/// `$XDG_DATA_HOME/applications`, or `~/.local/share/applications`.
fn applications_dir() -> Option<PathBuf> {
    let data = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            let home = PathBuf::from(std::env::var_os("HOME")?);
            home.is_absolute().then(|| home.join(".local/share"))
        })?;
    Some(data.join("applications"))
}

/// Registers the running AppImage for `schemes`. Does nothing outside an AppImage. Writes the
/// entry only when it changed, and asks `xdg-mime` to make it the default only when it is not.
pub fn register(identifier: &str, name: &str, schemes: &[String]) -> Result<(), String> {
    if schemes.is_empty() || crate::update::current_blocker().is_some() {
        return Ok(());
    }
    let image = std::env::var_os("APPIMAGE").ok_or("APPIMAGE is not set")?;
    let image = image.to_str().ok_or("the AppImage's path is not UTF-8")?;
    let exec = exec_arg(image).ok_or("a desktop entry cannot hold the AppImage's path")?;
    let dir = applications_dir().ok_or("no home directory")?;
    let file = file_name(identifier);
    let path = dir.join(&file);
    let body = entry(name, &exec, schemes);
    let changed = std::fs::read_to_string(&path).ok().as_deref() != Some(body.as_str());
    if changed {
        write(&dir, &path, &body).map_err(|e| format!("could not write the desktop entry: {e}"))?;
    }
    for scheme in schemes {
        let kind = format!("x-scheme-handler/{scheme}");
        if query(&kind).as_deref() != Some(file.as_str()) {
            run(host_command("xdg-mime").args(["default", &file, &kind]))?;
        }
    }
    if changed {
        // Optional: some desktops read the cache it refreshes. Missing is fine.
        let _ = run(host_command("update-desktop-database").arg(&dir));
    }
    Ok(())
}

/// Writes through a new file with a random name, so a link planted at a fixed name is never
/// followed and two instances never write into one file. `rename` replaces a link at `path`
/// itself, not its target.
fn write(dir: &Path, path: &Path, body: &str) -> std::io::Result<()> {
    use std::io::Write;
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(".audiomosh-{:016x}.tmp", rand::random::<u64>()));
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)?;
    let written = f.write_all(body.as_bytes()).and_then(|()| f.sync_all());
    drop(f);
    match written.and_then(|()| std::fs::rename(&tmp, path)) {
        Ok(()) => Ok(()),
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            Err(e)
        }
    }
}

/// Variables the AppImage's launcher sets for the app's own libraries and GTK. Host tools such
/// as `xdg-mime` must not inherit them.
const APPIMAGE_VARS: &[&str] = &[
    "LD_LIBRARY_PATH",
    "LD_PRELOAD",
    "GDK_PIXBUF_MODULE_FILE",
    "GDK_PIXBUF_MODULEDIR",
    "GIO_MODULE_DIR",
    "GIO_EXTRA_MODULES",
    "GI_TYPELIB_PATH",
    "GSETTINGS_SCHEMA_DIR",
    "GTK_DATA_PREFIX",
    "GTK_EXE_PREFIX",
    "GTK_IM_MODULE_FILE",
    "GTK_PATH",
    "GTK_THEME",
    "PYTHONHOME",
    "PYTHONPATH",
    "PERLLIB",
    "QT_PLUGIN_PATH",
];

/// A list of folders such as `XDG_DATA_DIRS` or `PATH` without the folders inside the mounted
/// AppImage, which its launcher put first.
pub fn outside_appdir(dirs: &str, appdir: &str) -> String {
    let inside = |d: &&str| !appdir.is_empty() && Path::new(d).starts_with(appdir);
    dirs.split(':')
        .filter(|d| !d.is_empty() && !inside(d))
        .collect::<Vec<_>>()
        .join(":")
}

/// A command with the host's environment, not the AppImage's.
fn host_command(program: &str) -> Command {
    let mut cmd = Command::new(program);
    for v in APPIMAGE_VARS {
        cmd.env_remove(v);
    }
    let appdir = std::env::var("APPDIR").unwrap_or_default();
    if let Ok(dirs) = std::env::var("XDG_DATA_DIRS") {
        match outside_appdir(&dirs, &appdir) {
            d if d.is_empty() => cmd.env_remove("XDG_DATA_DIRS"),
            d => cmd.env("XDG_DATA_DIRS", d),
        };
    }
    // `xdg-mime` is a script, and the helpers it runs must be the host's too.
    if let Ok(path) = std::env::var("PATH") {
        let host = outside_appdir(&path, &appdir);
        if !host.is_empty() {
            cmd.env("PATH", host);
        }
    }
    cmd
}

fn query(kind: &str) -> Option<String> {
    let out = host_command("xdg-mime")
        .args(["query", "default", kind])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    Some(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

fn run(cmd: &mut Command) -> Result<(), String> {
    let status = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| format!("could not run {:?}: {e}", cmd.get_program()))?;
    if !status.success() {
        return Err(format!("{:?} failed: {status}", cmd.get_program()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plain_path_goes_bare_and_any_other_is_quoted() {
        assert_eq!(
            exec_arg("/home/friend/Apps/AudioMosh_0.3.0_amd64.AppImage").as_deref(),
            Some("/home/friend/Apps/AudioMosh_0.3.0_amd64.AppImage")
        );
        assert_eq!(
            exec_arg("/home/friend/Apps/Ünïcode.AppImage").as_deref(),
            Some(r#""/home/friend/Apps/Ünïcode.AppImage""#)
        );
        assert_eq!(
            exec_arg("/home/friend/My Apps/a.AppImage").as_deref(),
            Some(r#""/home/friend/My Apps/a.AppImage""#)
        );
    }

    #[test]
    fn reserved_characters_are_escaped_by_both_sets_of_rules() {
        assert_eq!(exec_arg(r"/a\b").as_deref(), Some(r#""/a\\\\b""#));
        assert_eq!(exec_arg(r#"/a"b"#).as_deref(), Some(r#""/a\\"b""#));
        assert_eq!(exec_arg("/a$b").as_deref(), Some(r#""/a\\$b""#));
        assert_eq!(exec_arg("/a`b").as_deref(), Some(r#""/a\\`b""#));
        assert_eq!(exec_arg("/a%u").as_deref(), Some(r#""/a%%u""#));
        assert_eq!(
            exec_arg("/a'b;c&d|e<f>g*h?i#j(k)l~m").as_deref(),
            Some(r#""/a'b;c&d|e<f>g*h?i#j(k)l~m""#)
        );
    }

    #[test]
    fn a_path_the_rules_cannot_carry_is_not_registered() {
        assert_eq!(exec_arg("relative/a.AppImage"), None);
        assert_eq!(exec_arg(""), None);
        assert_eq!(exec_arg("/a\nExec=evil"), None);
        assert_eq!(exec_arg("/a\rb"), None);
        assert_eq!(exec_arg("/a\tb"), None);
        assert_eq!(exec_arg("/a\0b"), None);
    }

    #[test]
    fn host_tools_get_folder_lists_without_the_appimage() {
        let m = "/tmp/.mount_AudioMa1b2c3";
        assert_eq!(
            outside_appdir(&format!("{m}/usr/share:/usr/local/share:/usr/share"), m),
            "/usr/local/share:/usr/share"
        );
        assert_eq!(outside_appdir(&format!("{m}/usr/share"), m), "");
        assert_eq!(
            outside_appdir("/usr/share::/opt/x", ""),
            "/usr/share:/opt/x"
        );
        assert_eq!(
            outside_appdir("/tmp/.mount_AudioMa1b2c3x/share", m),
            "/tmp/.mount_AudioMa1b2c3x/share",
            "a sibling folder whose name starts the same is not inside"
        );
    }

    #[test]
    fn the_entry_replaces_a_link_without_following_it_and_leaves_no_temp_file() {
        let dir = std::env::temp_dir().join(format!("mosh-entry-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("target.txt");
        std::fs::write(&target, "keep").unwrap();
        let path = dir.join("a.desktop");
        std::os::unix::fs::symlink(&target, &path).unwrap();
        write(&dir, &path, "entry").unwrap();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "keep");
        assert!(!std::fs::symlink_metadata(&path).unwrap().is_symlink());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "entry");
        write(&dir, &path, "again").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "again");
        let mut left: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        assert_eq!(left, ["a.desktop", "target.txt"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_entry_is_hidden_and_opens_only_the_apps_schemes() {
        let e = entry(
            "AudioMosh Dev",
            r#""/x/a.AppImage""#,
            &["audiomosh-dev".to_string()],
        );
        assert_eq!(
            e,
            "[Desktop Entry]\nType=Application\nName=AudioMosh Dev\nComment=Opens AudioMosh Dev invite links\n\
             Exec=\"/x/a.AppImage\" %u\nTerminal=false\nNoDisplay=true\nMimeType=x-scheme-handler/audiomosh-dev;\n"
        );
        assert_eq!(
            file_name("dev.audiomosh.dev"),
            "dev.audiomosh.dev-handler.desktop"
        );
    }
}
