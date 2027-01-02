//! Deadlines around the calls that `cpal` makes into the OS's audio system. Only macOS needs them:
//! there each call can block for good (`silencing::deadline`). On every other OS the call just runs.

use cpal::Stream;

#[cfg(target_os = "macos")]
use crate::silencing::tap::{CALL, CORE_AUDIO, FIRST_START, LIST};
use crate::silencing::tap::{Request, Unanswered};

/// Runs `f`, which lists devices.
pub(crate) fn list<T: Send + 'static>(
    request: Request,
    f: impl FnOnce() -> T + Send + 'static,
) -> Result<T, Unanswered> {
    #[cfg(target_os = "macos")]
    return CORE_AUDIO.attempt(request, LIST, |_| f());
    #[cfg(not(target_os = "macos"))]
    {
        let _ = request;
        Ok(f())
    }
}

/// Runs `f`, which opens the output device.
pub(crate) fn open_output<T: Send + 'static>(
    f: impl FnOnce() -> T + Send + 'static,
) -> Result<T, Unanswered> {
    #[cfg(target_os = "macos")]
    return CORE_AUDIO.attempt(Request::OpenOutput, CALL, |_| f());
    #[cfg(not(target_os = "macos"))]
    Ok(f())
}

/// Runs `f`, which opens an input device. macOS may ask for the microphone first, and nobody says
/// when it gives up on that question, so a miss does not refuse rooms.
#[cfg(not(target_os = "linux"))]
pub(crate) fn open_input<T: Send + 'static>(
    f: impl FnOnce() -> T + Send + 'static,
) -> Result<T, Unanswered> {
    #[cfg(target_os = "macos")]
    return CORE_AUDIO.attempt(Request::OpenInput, FIRST_START, |_| f());
    #[cfg(not(target_os = "macos"))]
    Ok(f())
}

/// An open stream. On macOS its drop waits for Core Audio as the end of a share's tap does, and a miss
/// counts as much (`tap::stuck`).
pub(crate) struct OpenStream(Option<Stream>);

impl OpenStream {
    pub(crate) fn new(stream: Stream) -> OpenStream {
        OpenStream(Some(stream))
    }
}

impl Drop for OpenStream {
    fn drop(&mut self) {
        let stream = self.0.take();
        #[cfg(target_os = "macos")]
        CORE_AUDIO.let_go("closing an audio device", CALL, move || drop(stream));
        #[cfg(not(target_os = "macos"))]
        drop(stream);
    }
}
