//! macOS and Windows: nothing yet. `docs/design/stage-handoff.md` says what each could use.

use super::{
    Can, ControlError, MediaAction, Muted, PauseResult, Paused, PlayResult, PressResult,
    ResumeResult, Support, Target,
};

pub fn support(_: &Target) -> Support {
    Support::default()
}

pub fn pause(_: &Target) -> Result<PauseResult, ControlError> {
    Err(ControlError::Unsupported)
}

pub fn play(_: &Target) -> Result<PlayResult, ControlError> {
    Err(ControlError::Unsupported)
}

pub fn resume(_: &Paused) -> Result<ResumeResult, ControlError> {
    Err(ControlError::Unsupported)
}

pub fn check_paused(_: &mut Paused) -> Result<bool, ControlError> {
    Err(ControlError::Unsupported)
}

pub fn mute(_: &Target, _: &mut dyn FnMut(&Muted) -> bool) -> Result<Muted, ControlError> {
    Err(ControlError::Unsupported)
}

pub fn check_muted(_: &mut Muted) -> Result<bool, ControlError> {
    Err(ControlError::Unsupported)
}

pub fn unmute(_: &Muted) -> Result<usize, ControlError> {
    Err(ControlError::Unsupported)
}

pub fn can(_: &Target) -> Result<Can, ControlError> {
    Err(ControlError::Unsupported)
}

pub fn press(_: &Target, _: MediaAction) -> Result<PressResult, ControlError> {
    Err(ControlError::Unsupported)
}
