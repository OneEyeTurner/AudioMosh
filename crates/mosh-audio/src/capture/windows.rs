//! Not implemented yet. Every entry point reports `Unsupported` so the crate builds in CI.

use super::{AppInfo, CaptureError, CaptureTarget};
use std::sync::{Arc, atomic::AtomicU64};

pub struct Handle;

impl Handle {
    pub fn is_running(&self) -> bool {
        false
    }
}

pub fn list_apps() -> Result<Vec<AppInfo>, CaptureError> {
    Err(CaptureError::Unsupported)
}

pub fn list_input_devices() -> Result<Vec<String>, CaptureError> {
    Err(CaptureError::Unsupported)
}

pub fn open(
    _target: CaptureTarget,
    _ring: rtrb::Producer<f32>,
    _dropped: Arc<AtomicU64>,
) -> Result<Handle, CaptureError> {
    Err(CaptureError::Unsupported)
}

pub fn discord_share_active() -> Result<bool, CaptureError> {
    Ok(false)
}
