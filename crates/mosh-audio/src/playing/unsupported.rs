//! Systems with no way to read what plays.

use super::{Found, PlayingError, Target};

pub fn read(_target: &Target) -> Result<Option<Found>, PlayingError> {
    Err(PlayingError::Unsupported)
}

pub fn script_art(_bundle: &str) -> Result<Vec<u8>, PlayingError> {
    Err(PlayingError::Unsupported)
}
