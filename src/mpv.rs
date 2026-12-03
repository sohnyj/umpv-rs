use std::error;
use std::fmt;
use std::io;
use std::path::Path;
use std::process::{Child, Command};
use std::ptr;
use std::thread;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{FALSE, HWND};
use windows_sys::Win32::UI::WindowsAndMessaging::{self, SW_RESTORE};
use windows_sys::core::w;

use crate::command_line::LocalFile;
use crate::pipe::Pipe;

#[derive(Debug)]
pub(crate) enum Error {
    SpawnFailed(io::Error),
    Exited,
    WaitFailed(io::Error),
    StartupTimedOut,
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SpawnFailed(error) => write!(formatter, "Failed to launch mpv.exe: {error}"),
            Self::Exited => formatter.write_str("mpv.exe exited before it opened the file."),
            Self::WaitFailed(error) => write!(formatter, "Failed to wait for mpv.exe: {error}"),
            Self::StartupTimedOut => formatter.write_str("Timed out waiting for mpv.exe to start."),
        }
    }
}

impl error::Error for Error {}

pub(crate) const STARTUP_TIMEOUT: Duration = Duration::from_secs(5);
const POLL_INTERVAL: Duration = Duration::from_millis(5);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct ProcessId(pub(crate) u32);

pub(crate) struct Process(Child);

impl Process {
    pub(crate) fn launch(mpv_path: &Path, pipe: &Pipe, file: &LocalFile) -> Result<Self, Error> {
        let child = Command::new(mpv_path)
            .arg(format!("--input-ipc-server={}", pipe.path()))
            .arg("--")
            .arg(file)
            .spawn()
            .map_err(Error::SpawnFailed)?;
        // SAFETY: No pointer arguments. Invalid process id only fails call.
        unsafe { WindowsAndMessaging::AllowSetForegroundWindow(child.id()) };
        Ok(Self(child))
    }

    pub(crate) fn wait_for_ipc_server(&mut self, pipe: &Pipe) -> Result<(), Error> {
        let timeout_at = Instant::now() + STARTUP_TIMEOUT;
        loop {
            if pipe.server_exists() {
                return Ok(());
            }
            if Instant::now() >= timeout_at {
                return Err(Error::StartupTimedOut);
            }
            match self.0.try_wait() {
                Ok(None) => thread::sleep(POLL_INTERVAL),
                Ok(Some(_)) => return Err(Error::Exited),
                Err(error) => return Err(Error::WaitFailed(error)),
            }
        }
    }
}

pub(crate) struct Window(HWND);

impl Window {
    pub(crate) fn find(pid: ProcessId) -> Option<Self> {
        let mut hwnd: HWND = ptr::null_mut();
        loop {
            // SAFETY: Null parent searches top-level windows. `hwnd` is null or previous
            // result. Class name is NUL-terminated `w!` literal. Null title matches any.
            hwnd = unsafe {
                WindowsAndMessaging::FindWindowExW(ptr::null_mut(), hwnd, w!("mpv"), ptr::null())
            };
            if hwnd.is_null() {
                return None;
            }
            let mut window_pid: u32 = 0;
            // SAFETY: `window_pid` is writable `u32`. Stale `hwnd` only fails call.
            unsafe { WindowsAndMessaging::GetWindowThreadProcessId(hwnd, &raw mut window_pid) };
            if ProcessId(window_pid) == pid {
                return Some(Self(hwnd));
            }
        }
    }

    pub(crate) fn activate(&self) {
        // SAFETY: `self.0` is not dereferenced. Stale handle only fails call.
        if unsafe { WindowsAndMessaging::IsIconic(self.0) } != FALSE {
            // SAFETY: `self.0` is not dereferenced. Stale handle only fails call.
            unsafe { WindowsAndMessaging::ShowWindow(self.0, SW_RESTORE) };
        }
        // SAFETY: `self.0` is not dereferenced. Stale handle only fails call.
        unsafe { WindowsAndMessaging::SetForegroundWindow(self.0) };
    }
}
