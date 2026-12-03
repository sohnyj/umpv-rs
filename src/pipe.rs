use std::error;
use std::fmt;
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::process;
use std::time::{Duration, Instant};

use serde::Serialize;
use windows_sys::Win32::Foundation::{
    ERROR_FILE_NOT_FOUND, ERROR_PIPE_BUSY, ERROR_SEM_TIMEOUT, FALSE,
};
use windows_sys::Win32::Storage::FileSystem::SECURITY_IDENTIFICATION;
use windows_sys::Win32::System::Pipes::{self, NMPWAIT_NOWAIT};
use windows_sys::Win32::System::RemoteDesktop;

use crate::command_line::{LoadfileFlags, LocalFile};
use crate::mpv::ProcessId;

#[derive(Debug)]
pub(crate) enum Error {
    SessionIdUnavailable(io::Error),
    ConnectFailed(io::Error),
    ConnectTimedOut,
    WriteFailed(io::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SessionIdUnavailable(error) => {
                write!(formatter, "Failed to determine the session id: {error}")
            }
            Self::ConnectFailed(error) => write!(formatter, "Failed to connect to mpv: {error}"),
            Self::ConnectTimedOut => formatter
                .write_str("Timed out connecting to mpv.\nEvery pipe instance stayed busy."),
            Self::WriteFailed(error) => {
                write!(formatter, "Failed to send the file to mpv: {error}")
            }
        }
    }
}

impl error::Error for Error {}

pub(crate) enum SendOutcome {
    Sent {
        /// Absent when querying it failed.
        server_pid: Option<ProcessId>,
    },
    NoServer,
}

fn session_id() -> Result<u32, Error> {
    let mut session_id: u32 = 0;
    // SAFETY: `session_id` is writable `u32`.
    if unsafe { RemoteDesktop::ProcessIdToSessionId(process::id(), &raw mut session_id) } == FALSE {
        return Err(Error::SessionIdUnavailable(io::Error::last_os_error()));
    }
    Ok(session_id)
}

fn error_code(error: &io::Error) -> Option<u32> {
    error.raw_os_error().map(i32::cast_unsigned)
}

fn query_server_pid(stream: &File) -> Option<ProcessId> {
    let mut pid: u32 = 0;
    // SAFETY: `stream` owns an open pipe handle for duration of call.
    // `pid` is writable `u32`.
    if unsafe { Pipes::GetNamedPipeServerProcessId(stream.as_raw_handle(), &raw mut pid) } == FALSE
    {
        return None;
    }
    Some(ProcessId(pid))
}

#[derive(Serialize)]
#[serde(rename_all = "lowercase")]
enum CommandName {
    Loadfile,
}

/// Array commands do not expand properties, so the file name reaches mpv as is.
#[derive(Serialize)]
struct LoadfileCommand<'a> {
    command: (CommandName, &'a LocalFile, LoadfileFlags),
}

impl<'a> LoadfileCommand<'a> {
    fn new(file: &'a LocalFile, loadfile_flags: LoadfileFlags) -> Self {
        Self {
            command: (CommandName::Loadfile, file, loadfile_flags),
        }
    }

    /// mpv waits for the newline before running a command.
    fn to_line(&self) -> Vec<u8> {
        let mut line =
            serde_json::to_vec(self).expect("a loadfile command should serialize to JSON");
        line.push(b'\n');
        line
    }
}

pub(crate) const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const INSTANCE_WAIT: Duration = Duration::from_millis(5);

pub(crate) struct Pipe(String);

impl fmt::Display for Pipe {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl Pipe {
    pub(crate) fn for_current_session() -> Result<Self, Error> {
        Ok(Self(format!(r"\\.\pipe\umpv-{}", session_id()?)))
    }

    fn wait_for_instance(&self, timeout_milliseconds: u32) -> io::Result<()> {
        let path_wide = crate::encode_wide(&self.0);
        // SAFETY: `path_wide` is NUL-terminated by `encode_wide` and outlives call.
        if unsafe { Pipes::WaitNamedPipeW(path_wide.as_ptr(), timeout_milliseconds) } != FALSE {
            return Ok(());
        }
        // Freeing the encoded path can overwrite the last error, so it is read first.
        Err(io::Error::last_os_error())
    }

    pub(crate) fn server_exists(&self) -> bool {
        match self.wait_for_instance(NMPWAIT_NOWAIT) {
            Ok(()) => true,
            Err(error) => error_code(&error) == Some(ERROR_SEM_TIMEOUT),
        }
    }

    fn open_stream(&self) -> io::Result<File> {
        OpenOptions::new()
            .write(true)
            .security_qos_flags(SECURITY_IDENTIFICATION)
            .open(&self.0)
    }

    /// `Ok(None)` when no server is listening.
    fn connect(&self) -> Result<Option<File>, Error> {
        let timeout_at = Instant::now() + CONNECT_TIMEOUT;

        loop {
            match self.open_stream() {
                Ok(stream) => return Ok(Some(stream)),
                Err(error) => match error_code(&error) {
                    Some(ERROR_FILE_NOT_FOUND) => return Ok(None),
                    Some(ERROR_PIPE_BUSY) => {}
                    _ => return Err(Error::ConnectFailed(error)),
                },
            }
            if Instant::now() >= timeout_at {
                return Err(Error::ConnectTimedOut);
            }
            let _ = self.wait_for_instance(crate::timeout_milliseconds(INSTANCE_WAIT));
        }
    }

    pub(crate) fn send_loadfile(
        &self,
        file: &LocalFile,
        loadfile_flags: LoadfileFlags,
    ) -> Result<SendOutcome, Error> {
        let Some(mut stream) = self.connect()? else {
            return Ok(SendOutcome::NoServer);
        };
        let server_pid = query_server_pid(&stream);
        stream
            .write_all(&LoadfileCommand::new(file, loadfile_flags).to_line())
            .map_err(Error::WriteFailed)?;
        Ok(SendOutcome::Sent { server_pid })
    }
}
