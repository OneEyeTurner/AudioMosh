//! COM and WinRT on Windows: an apartment guard and a wait with a timeout.

use std::marker::PhantomData;
use std::time::{Duration, Instant};

use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
use windows_future::{AsyncStatus, IAsyncOperation};

/// Pairs `CoInitializeEx` with `CoUninitialize` on one thread. Declared before any COM or WinRT
/// object, so they are released first.
pub(crate) struct Mta(PhantomData<*const ()>);

impl Mta {
    pub(crate) fn init() -> windows::core::Result<Mta> {
        // SAFETY: no pointers are passed. `Drop` pairs the call on this thread, because `Mta` is
        // not `Send`.
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok()?;
        Ok(Mta(PhantomData))
    }
}

impl Drop for Mta {
    fn drop(&mut self) {
        // SAFETY: `init` succeeded on this thread.
        unsafe { CoUninitialize() }
    }
}

/// The operation's result, or `None` once `timeout` passes. An operation given up on is
/// cancelled, but may still have acted. It polls, which an STA thread survives, where `.join()`
/// could hang it, and which a call that never ends cannot hold.
pub(crate) fn wait<T: windows::core::RuntimeType + 'static>(
    op: IAsyncOperation<T>,
    timeout: Duration,
) -> windows::core::Result<Option<T>> {
    let deadline = Instant::now() + timeout;
    while op.Status()? == AsyncStatus::Started {
        if Instant::now() >= deadline {
            let _ = op.Cancel();
            return Ok(None);
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    op.GetResults().map(Some)
}
