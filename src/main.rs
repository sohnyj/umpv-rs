#![windows_subsystem = "windows"]

use std::env;
use std::error;
use std::ffi::OsString;
use std::fmt;
use std::iter;
use std::path::{Path, PathBuf};
use std::process;
use std::ptr;
use std::time::Duration;

use windows_sys::Win32::System::Threading::INFINITE;
use windows_sys::Win32::UI::WindowsAndMessaging::{self, MB_OK};
use windows_sys::core::w;

use crate::command_line::{Command, LoadfileFlags, LocalFile, ShellOpenCommand};
use crate::pipe::{Pipe, SendOutcome};
use crate::registry::UnregisterOutcome;

mod command_line;
mod lock;
mod mpv;
mod pipe;
mod registry;

fn encode_wide_with_nul(string: &str) -> Vec<u16> {
    string.encode_utf16().chain(iter::once(0)).collect()
}

/// `INFINITE` (`u32::MAX`) waits forever, so a duration that reaches it is rejected.
fn timeout_milliseconds(duration: Duration) -> u32 {
    u32::try_from(duration.as_millis())
        .ok()
        .filter(|&milliseconds| milliseconds != INFINITE)
        .expect("timeout should be finite")
}

fn show_message(text: &str) {
    let text_wide = encode_wide_with_nul(text);
    // SAFETY: Null owner is allowed. `text_wide` is NUL-terminated by `encode_wide_with_nul`
    // and outlives call. Caption is `w!` literal.
    unsafe {
        WindowsAndMessaging::MessageBoxW(ptr::null_mut(), text_wide.as_ptr(), w!("umpv"), MB_OK);
    }
}

fn exit_with_error(error: &Error) -> ! {
    show_message(&error.to_string());
    process::exit(1);
}

#[derive(Debug)]
enum Error {
    CommandLine(command_line::Error),
    Registry(registry::Error),
    Lock(lock::Error),
    Pipe(pipe::Error),
    Mpv(mpv::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::CommandLine(error) => fmt::Display::fmt(error, formatter),
            Self::Registry(error) => fmt::Display::fmt(error, formatter),
            Self::Lock(error) => fmt::Display::fmt(error, formatter),
            Self::Pipe(error) => fmt::Display::fmt(error, formatter),
            Self::Mpv(error) => fmt::Display::fmt(error, formatter),
        }
    }
}

/// Wrapped errors are already displayed, so only their source is forwarded.
impl error::Error for Error {
    fn source(&self) -> Option<&(dyn error::Error + 'static)> {
        match self {
            Self::CommandLine(error) => error.source(),
            Self::Registry(error) => error.source(),
            Self::Lock(error) => error.source(),
            Self::Pipe(error) => error.source(),
            Self::Mpv(error) => error.source(),
        }
    }
}

impl From<command_line::Error> for Error {
    fn from(error: command_line::Error) -> Self {
        Self::CommandLine(error)
    }
}

impl From<registry::Error> for Error {
    fn from(error: registry::Error) -> Self {
        Self::Registry(error)
    }
}

impl From<lock::Error> for Error {
    fn from(error: lock::Error) -> Self {
        Self::Lock(error)
    }
}

impl From<pipe::Error> for Error {
    fn from(error: pipe::Error) -> Self {
        Self::Pipe(error)
    }
}

impl From<mpv::Error> for Error {
    fn from(error: mpv::Error) -> Self {
        Self::Mpv(error)
    }
}

fn umpv_path() -> PathBuf {
    env::current_exe().expect("running process should know its own executable path")
}

fn mpv_path() -> PathBuf {
    umpv_path().with_file_name("mpv.exe")
}

fn register(loadfile_flags: LoadfileFlags) -> Result<(), Error> {
    let shell_open_command = ShellOpenCommand::new(&umpv_path(), loadfile_flags);
    let extension_count = registry::register(&shell_open_command)?;
    show_message(&format!(
        "Registered extensions: {extension_count}\nloadfile: {loadfile_flags}"
    ));
    Ok(())
}

fn unregister() -> Result<(), Error> {
    match registry::unregister()? {
        UnregisterOutcome::Nothing => show_message("Nothing to unregister."),
        UnregisterOutcome::ProgIdOnly => {
            show_message("Removed the umpv ProgID.\nNo file extensions were pointing at umpv.");
        }
        UnregisterOutcome::Extensions(extension_count) => {
            show_message(&format!("Unregistered extensions: {extension_count}"));
        }
    }
    Ok(())
}

fn open_in_mpv(
    pipe: &Pipe,
    mpv_path: &Path,
    file: &LocalFile,
    loadfile_flags: LoadfileFlags,
) -> Result<Option<mpv::ProcessId>, Error> {
    // Showing an error here would hold the lock until its message box is closed.
    let _lock_guard = lock::acquire()?;

    match pipe.send_loadfile(file, loadfile_flags)? {
        SendOutcome::Sent { server_pid } => Ok(server_pid),
        SendOutcome::NoServer => {
            mpv::Process::launch(mpv_path, pipe, file)?.wait_for_ipc_server(pipe)?;
            Ok(None)
        }
    }
}

fn open(file: Option<&LocalFile>, loadfile_flags: LoadfileFlags) -> Result<(), Error> {
    let Some(file) = file else {
        return Ok(());
    };

    let pipe = Pipe::for_current_session()?;

    if let Some(window) =
        open_in_mpv(&pipe, &mpv_path(), file, loadfile_flags)?.and_then(mpv::Window::find)
    {
        window.activate();
    }
    Ok(())
}

fn run(arguments: impl IntoIterator<Item = OsString>) -> Result<(), Error> {
    match Command::from_arguments(arguments)? {
        Command::Register { loadfile_flags } => register(loadfile_flags),
        Command::Unregister => unregister(),
        Command::Open {
            file,
            loadfile_flags,
        } => open(file.as_ref(), loadfile_flags),
    }
}

fn main() {
    if let Err(error) = run(env::args_os().skip(1)) {
        exit_with_error(&error);
    }
}
