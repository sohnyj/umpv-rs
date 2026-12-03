#![windows_subsystem = "windows"]

use std::env;
use std::error;
use std::ffi::OsString;
use std::fmt;
use std::io;
use std::iter;
use std::path::{self, Path, PathBuf};
use std::process;
use std::ptr;

use windows_sys::Win32::UI::WindowsAndMessaging::{self, MB_OK};
use windows_sys::core::w;

use crate::command_line::{Command, LoadfileFlags};
use crate::pipe::{Pipe, SendOutcome};
use crate::registry::Unregistered;

mod command_line;
mod lock;
mod mpv;
mod pipe;
mod registry;

fn encode_wide(string: &str) -> Vec<u16> {
    string.encode_utf16().chain(iter::once(0)).collect()
}

fn show_message(text: &str) {
    let text_wide = encode_wide(text);
    // SAFETY: Null owner is allowed. `text_wide` is NUL-terminated by `encode_wide`
    // and outlives call. Caption is `w!` literal.
    unsafe {
        WindowsAndMessaging::MessageBoxW(ptr::null_mut(), text_wide.as_ptr(), w!("umpv"), MB_OK);
    }
}

fn exit_with_error(error: &dyn fmt::Display) -> ! {
    show_message(&error.to_string());
    process::exit(1);
}

#[derive(Debug)]
enum Error {
    UnsupportedUrl,
    AbsolutePathFailed(io::Error),
    NonUnicodePath(OsString),
    Registry(registry::Error),
    Lock(lock::Error),
    Pipe(pipe::Error),
    Mpv(mpv::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedUrl => {
                formatter.write_str("URLs are not supported.\nOnly local files can be opened.")
            }
            Self::AbsolutePathFailed(error) => {
                write!(formatter, "Failed to make the file path absolute: {error}")
            }
            Self::NonUnicodePath(path) => {
                write!(
                    formatter,
                    "File path is not valid Unicode: {}",
                    path.display()
                )
            }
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
            Self::UnsupportedUrl | Self::AbsolutePathFailed(_) | Self::NonUnicodePath(_) => None,
            Self::Registry(error) => error.source(),
            Self::Lock(error) => error.source(),
            Self::Pipe(error) => error.source(),
            Self::Mpv(error) => error.source(),
        }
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

fn has_url_scheme(argument: &str) -> bool {
    let Some((scheme, _)) = argument.split_once("://") else {
        return false;
    };
    scheme.starts_with(|character: char| character.is_ascii_alphabetic())
        && scheme.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '+' | '-' | '.')
        })
}

struct LocalFile(String);

impl LocalFile {
    fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<&str> for LocalFile {
    type Error = Error;

    fn try_from(argument: &str) -> Result<Self, Self::Error> {
        if has_url_scheme(argument) {
            return Err(Error::UnsupportedUrl);
        }
        path::absolute(argument)
            .map_err(Error::AbsolutePathFailed)?
            .into_os_string()
            .into_string()
            .map(Self)
            .map_err(Error::NonUnicodePath)
    }
}

fn umpv_path() -> PathBuf {
    env::current_exe().expect("running process should know its own executable path")
}

fn mpv_path() -> PathBuf {
    umpv_path().with_file_name("mpv.exe")
}

fn register(loadfile_flags: LoadfileFlags) -> Result<(), Error> {
    let shell_open_command = command_line::shell_open_command(&umpv_path(), loadfile_flags);
    let extension_count = registry::register(&shell_open_command)?;
    show_message(&format!(
        "Registered extensions: {extension_count}\nloadfile: {loadfile_flags}"
    ));
    Ok(())
}

fn unregister() -> Result<(), Error> {
    match registry::unregister()? {
        Unregistered::Nothing => show_message("Nothing to unregister."),
        Unregistered::ProgIdOnly => {
            show_message("Removed the umpv ProgID.\nNo file extensions were pointing at umpv.");
        }
        Unregistered::Extensions(extension_count) => {
            show_message(&format!("Unregistered extensions: {extension_count}"));
        }
    }
    Ok(())
}

/// `None` when nothing needs raising: a new mpv raises its own window, and an
/// unidentified instance cannot be found.
fn open_in_mpv(
    pipe: &Pipe,
    mpv_path: &Path,
    file: &LocalFile,
    loadfile_flags: LoadfileFlags,
) -> Result<Option<u32>, Error> {
    // Showing an error here would hold the lock until its message box is closed.
    let _lock_guard = lock::acquire()?;

    match pipe.send_loadfile(file.as_str(), loadfile_flags)? {
        SendOutcome::Sent { server_pid } => Ok(server_pid),
        SendOutcome::NoServer => {
            mpv::Process::launch(mpv_path, pipe, file.as_str())?.wait_for_ipc_server(pipe)?;
            Ok(None)
        }
    }
}

fn open(file: Option<&str>, loadfile_flags: LoadfileFlags) -> Result<(), Error> {
    let Some(file) = file else {
        return Ok(());
    };
    let file = LocalFile::try_from(file)?;

    let pipe = Pipe::for_current_session()?;

    if let Some(window) =
        open_in_mpv(&pipe, &mpv_path(), &file, loadfile_flags)?.and_then(mpv::Window::find)
    {
        window.activate();
    }
    Ok(())
}

fn run(command: Command) -> Result<(), Error> {
    match command {
        Command::Register { loadfile_flags } => register(loadfile_flags),
        Command::Unregister => unregister(),
        Command::Open {
            file,
            loadfile_flags,
        } => open(file.as_deref(), loadfile_flags),
    }
}

fn main() {
    let command = Command::from_arguments(env::args_os().skip(1))
        .unwrap_or_else(|error| exit_with_error(&error));
    if let Err(error) = run(command) {
        exit_with_error(&error);
    }
}
