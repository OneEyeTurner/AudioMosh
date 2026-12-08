//! macOS: the AppleScript that pauses and plays Spotify and Music for the stage hand-off, and the
//! parsing of its answers. Pure, so every OS tests them. `control::macos` runs them through
//! `osascript`, as the song display does (`playing::osa`).
//!
//! Each script names a player by the bundle id from `osa::PLAYERS`, never by anything a peer sent,
//! and acts only if the player runs: `tell` would launch it.

use super::media::Status;

/// Asks the player how it plays. The answer is `playing`, `paused` or `stopped`, `other` for
/// Music's fast forward and rewind, or nothing when the player does not run.
pub fn status_script(bundle: &str) -> String {
    format!(
        r#"if application id "{bundle}" is running then
	tell application id "{bundle}"
		set s to player state
		if s is playing then return "playing"
		if s is paused then return "paused"
		if s is stopped then return "stopped"
	end tell
	return "other"
end if
return """#
    )
}

/// The state in a [`status_script`] answer. `None` when the player does not run or does something
/// else.
pub fn parse_status(out: &str) -> Option<Status> {
    match out.trim_end_matches(['\n', '\r']) {
        "playing" => Some(Status::Playing),
        "paused" => Some(Status::Paused),
        "stopped" => Some(Status::Stopped),
        _ => None,
    }
}

/// The AppleScript command for a player method, by its MPRIS name. Spotify and Music know each.
pub fn command(method: &str) -> Option<&'static str> {
    match method {
        "Pause" => Some("pause"),
        "Play" => Some("play"),
        "PlayPause" => Some("playpause"),
        "Next" => Some("next track"),
        "Previous" => Some("previous track"),
        _ => None,
    }
}

/// Whether the player has a property, by its MPRIS name. AppleScript cannot ask, so this is what
/// Spotify and Music always do: pause, play, and skip either way.
pub fn can(property: &str) -> bool {
    matches!(
        property,
        "CanPause" | "CanPlay" | "CanGoNext" | "CanGoPrevious"
    )
}

/// Sends `command`, one of [`command`]'s, to the player if it runs. The answer is `done`, or
/// nothing when the player does not run.
pub fn call_script(bundle: &str, command: &str) -> String {
    format!(
        r#"if application id "{bundle}" is running then
	tell application id "{bundle}" to {command}
	return "done"
end if
return """#
    )
}

/// Whether a [`call_script`] answer says the command was sent.
pub fn parse_call(out: &str) -> bool {
    out.trim_end_matches(['\n', '\r']) == "done"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_status_script_asks_only_a_running_player_by_bundle_id() {
        let s = status_script("com.spotify.client");
        assert!(s.starts_with(r#"if application id "com.spotify.client" is running then"#));
        assert!(s.contains(r#"tell application id "com.spotify.client""#));
        // Nothing but the guarded `tell` names the app, so the script cannot launch it.
        assert_eq!(s.matches("application id").count(), 2);
    }

    #[test]
    fn a_state_reads_from_osascript_output_with_its_newline() {
        assert_eq!(parse_status("playing\n"), Some(Status::Playing));
        assert_eq!(parse_status("paused\r\n"), Some(Status::Paused));
        assert_eq!(parse_status("stopped"), Some(Status::Stopped));
    }

    #[test]
    fn anything_but_the_three_states_is_unknown() {
        for out in [
            "",
            "\n",
            "other\n",
            "Playing",
            " playing",
            "«constant ****kPSP»",
        ] {
            assert_eq!(parse_status(out), None, "{out:?}");
        }
    }

    #[test]
    fn each_method_the_hand_off_and_room_controls_use_has_a_command_it_can_do() {
        for (method, property) in [
            ("Pause", "CanPause"),
            ("Play", "CanPlay"),
            ("PlayPause", "CanPause"),
            ("Next", "CanGoNext"),
            ("Previous", "CanGoPrevious"),
        ] {
            assert!(command(method).is_some(), "{method}");
            assert!(can(property), "{property}");
        }
        assert_eq!(command("Stop"), None);
        assert_eq!(command("pause"), None);
        assert!(!can("CanSeek"));
    }

    #[test]
    fn a_call_script_sends_the_command_only_to_a_running_player() {
        let s = call_script("com.apple.Music", "next track");
        assert!(s.starts_with(r#"if application id "com.apple.Music" is running then"#));
        assert!(s.contains(r#"tell application id "com.apple.Music" to next track"#));
        assert!(parse_call("done\n"));
        assert!(!parse_call(""));
        assert!(!parse_call("done done"));
    }
}
