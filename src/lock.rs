use std::error;
use std::fmt;
use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr;
use std::time::Duration;

use windows_sys::Win32::Foundation::{FALSE, WAIT_ABANDONED, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows_sys::Win32::System::Threading;
use windows_sys::core::w;

use crate::{mpv, pipe};

#[derive(Debug)]
pub(crate) enum Error {
    CreateFailed(io::Error),
    WaitFailed(io::Error),
    TimedOut,
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::CreateFailed(error) => write!(formatter, "Failed to create umpv lock: {error}"),
            Self::WaitFailed(error) => write!(formatter, "Failed to wait for umpv lock: {error}"),
            Self::TimedOut => formatter.write_str(
                "Timed out waiting for umpv lock.\nAnother umpv instance is holding it.",
            ),
        }
    }
}

impl error::Error for Error {}

pub(crate) struct Guard(OwnedHandle);

impl Drop for Guard {
    fn drop(&mut self) {
        // SAFETY: `self.0` owns an open mutex handle, closed only after this call.
        unsafe { Threading::ReleaseMutex(self.0.as_raw_handle()) };
    }
}

// Must cover every wait that open_in_mpv makes while holding the lock.
const ACQUIRE_TIMEOUT: Duration = pipe::CONNECT_TIMEOUT.saturating_add(mpv::STARTUP_TIMEOUT);

pub(crate) fn acquire() -> Result<Guard, Error> {
    // SAFETY: Null security attributes select defaults.
    // Name is NUL-terminated `w!` literal.
    let handle = unsafe { Threading::CreateMutexW(ptr::null(), FALSE, w!(r"Local\umpv_lock")) };
    if handle.is_null() {
        return Err(Error::CreateFailed(io::Error::last_os_error()));
    }
    // SAFETY: `handle` is non-null, fresh from `CreateMutexW`, not owned elsewhere.
    // Mutex handle closes with `CloseHandle`.
    let mutex = unsafe { OwnedHandle::from_raw_handle(handle) };

    // SAFETY: `mutex` owns an open handle for duration of call.
    match unsafe {
        Threading::WaitForSingleObject(
            mutex.as_raw_handle(),
            crate::timeout_milliseconds(ACQUIRE_TIMEOUT),
        )
    } {
        WAIT_OBJECT_0 | WAIT_ABANDONED => Ok(Guard(mutex)),
        WAIT_TIMEOUT => Err(Error::TimedOut),
        _ => Err(Error::WaitFailed(io::Error::last_os_error())),
    }
}
