use std::os::windows::io::{FromRawHandle, OwnedHandle};
use std::ptr;

use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
use windows_sys::Win32::Storage::FileSystem::PIPE_ACCESS_DUPLEX;
use windows_sys::Win32::System::Pipes::{PIPE_TYPE_MESSAGE, PIPE_WAIT};

use super::*;

fn test_pipe(name: &str) -> Pipe {
    Pipe(format!(r"\\.\pipe\umpv-test-{}-{name}", process::id()))
}

fn create_server(pipe: &Pipe) -> File {
    const INSTANCE_COUNT: u32 = 1;
    const BUFFER_SIZE: u32 = 4096;

    let path_wide = crate::encode_wide_with_nul(&pipe.0);
    // SAFETY: `path_wide` is NUL-terminated by `encode_wide_with_nul` and outlives call.
    // Null security attributes select defaults.
    let handle = unsafe {
        Pipes::CreateNamedPipeW(
            path_wide.as_ptr(),
            PIPE_ACCESS_DUPLEX,
            PIPE_TYPE_MESSAGE | PIPE_WAIT,
            INSTANCE_COUNT,
            BUFFER_SIZE,
            BUFFER_SIZE,
            0,
            ptr::null(),
        )
    };
    assert_ne!(handle, INVALID_HANDLE_VALUE);
    // SAFETY: `handle` is valid, fresh from `CreateNamedPipeW`, not owned elsewhere.
    // Pipe handle closes with `CloseHandle`.
    File::from(unsafe { OwnedHandle::from_raw_handle(handle) })
}

#[test]
fn loadfile_command_is_one_json_line() {
    let file = r"C:\영상\${filename}.mkv".parse().unwrap();
    let line = LoadfileCommand::new(&file, LoadfileFlags::InsertNextPlay).to_line();
    assert_eq!(
        String::from_utf8(line).unwrap(),
        concat!(
            r#"{"command":["loadfile","C:\\영상\\${filename}.mkv","insert-next+play"]}"#,
            "\n"
        )
    );
}

#[test]
fn missing_server_is_reported() {
    let pipe = test_pipe("missing");
    let file = r"C:\a.mkv".parse().unwrap();
    assert!(!pipe.server_exists());
    assert!(matches!(
        pipe.send_loadfile(&file, LoadfileFlags::Replace),
        Ok(SendOutcome::NoServer)
    ));
}

#[test]
fn server_receives_the_command() {
    let pipe = test_pipe("receive");
    let server = create_server(&pipe);
    let file = r"C:\a.mkv".parse().unwrap();
    assert!(matches!(
        pipe.send_loadfile(&file, LoadfileFlags::Append),
        Ok(SendOutcome::Sent { server_pid: Some(ProcessId(pid)) }) if pid == process::id()
    ));
    assert_eq!(
        io::read_to_string(server).unwrap().as_bytes(),
        LoadfileCommand::new(&file, LoadfileFlags::Append).to_line()
    );
}

#[test]
fn busy_server_exists() {
    let pipe = test_pipe("busy");
    let _server = create_server(&pipe);
    assert!(pipe.server_exists());
    let _client = pipe.open_stream().unwrap();
    assert_eq!(
        error_code(&pipe.open_stream().unwrap_err()),
        Some(ERROR_PIPE_BUSY)
    );
    assert!(pipe.server_exists());
}
