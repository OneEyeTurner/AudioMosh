//! Registers the AppImage as the handler of the app's link scheme. Nothing installs an AppImage,
//! so each start from inside one writes a hidden desktop entry that runs it with the link, and
//! makes it the default for `x-scheme-handler/<scheme>`. Packages that install, and debug builds,
//! never get here.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The `Exec` argument for `path`: quoted and escaped by the Desktop Entry rules, or `None` for a
/// path those rules cannot carry. The string rules apply before the quoting rules, so a backslash
/// is written as four and `"`, `` ` `` and `$` as two backslashes and the character. A `%` is
/// doubled, so it is not a field code.
pub fn exec_arg(path: &str) -> Option<String> {
    if !path.starts_with('/') || path.chars().any(char::is_control) {
        return None;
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
            run(Command::new("xdg-mime").args(["default", &file, &kind]))?;
        }
    }
    if changed {
        // Optional: some desktops read the cache it refreshes. Missing is fine.
        let _ = run(Command::new("update-desktop-database").arg(&dir));
    }
    Ok(())
}

fn write(dir: &Path, path: &Path, body: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let tmp = path.with_extension("desktop.tmp");
    std::fs::write(&tmp, body)?;
    std::fs::rename(&tmp, path)
}

fn query(kind: &str) -> Option<String> {
    let out = Command::new("xdg-mime")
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
    fn a_plain_path_is_quoted() {
        assert_eq!(
            exec_arg("/home/friend/Apps/AudioMosh_0.3.0_amd64.AppImage").as_deref(),
            Some(r#""/home/friend/Apps/AudioMosh_0.3.0_amd64.AppImage""#)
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
