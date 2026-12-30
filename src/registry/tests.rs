use std::path::Path;
use std::process;
use std::sync::{Mutex, MutexGuard, PoisonError};

use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Registry::{HKEY, HKEY_CURRENT_USER, RegOverridePredefKey};

use super::*;
use crate::command_line::LoadfileFlags;

fn override_current_user(key: HKEY) -> u32 {
    // SAFETY: `key` is an open key, or null to restore the default.
    unsafe { RegOverridePredefKey(HKEY_CURRENT_USER, key) }
}

/// Redirects `CURRENT_USER` to a temporary key, so tests never touch real associations.
struct Sandbox {
    subkey: String,
    key: Key,
    // The redirection affects the whole process, so only one test may hold it.
    _lock_guard: MutexGuard<'static, ()>,
}

impl Sandbox {
    fn new() -> Self {
        static LOCK: Mutex<()> = Mutex::new(());

        let lock_guard = LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        let subkey = format!(r"Software\umpv-test-{}", process::id());
        let key = CURRENT_USER.create(&subkey).unwrap();
        assert_eq!(override_current_user(key.as_raw()), ERROR_SUCCESS);
        Self {
            subkey,
            key,
            _lock_guard: lock_guard,
        }
    }

    fn create_associations(&self, associations: &[(&str, &str)]) -> Key {
        let key = self.key.create(FILE_ASSOCIATIONS_SUBKEY).unwrap();
        for (name, prog_id) in associations {
            key.set_string(name, prog_id).unwrap();
        }
        key
    }

    fn prog_id_exists(&self) -> bool {
        self.key.open(ProgId::UMPV.subkey()).is_ok()
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        // Removing the key while still redirected would look for it inside itself.
        if override_current_user(ptr::null_mut()) == ERROR_SUCCESS {
            let _ = CURRENT_USER.remove_tree(&self.subkey);
        }
    }
}

fn shell_open_command() -> ShellOpenCommand {
    ShellOpenCommand::new(Path::new(r"C:\mpv\umpv.exe"), LoadfileFlags::Append)
}

#[test]
fn extensions_start_with_a_dot() {
    assert!(Extension::try_from(".mkv".to_owned()).is_ok());
    for name in ["", ".", "mkv"] {
        assert!(Extension::try_from(name.to_owned()).is_err(), "{name:?}");
    }
}

#[test]
fn register_requires_associations() {
    let sandbox = Sandbox::new();
    assert!(matches!(
        register(&shell_open_command()),
        Err(Error::NoAssociations)
    ));

    sandbox.create_associations(&[("mkv", "io.mpv.file")]);
    assert!(matches!(
        register(&shell_open_command()),
        Err(Error::NoAssociations)
    ));
    assert!(!sandbox.prog_id_exists());
}

#[test]
fn register_points_extensions_at_umpv() {
    let sandbox = Sandbox::new();
    let associations = sandbox.create_associations(&[
        (".mkv", "io.mpv.file"),
        (".mp4", "io.mpv.file"),
        ("mkv", "io.mpv.file"),
    ]);

    assert_eq!(register(&shell_open_command()).unwrap(), 2);

    assert_eq!(associations.get_string(".mkv").unwrap(), "io.mpv.umpv");
    assert_eq!(associations.get_string(".mp4").unwrap(), "io.mpv.umpv");
    assert_eq!(associations.get_string("mkv").unwrap(), "io.mpv.file");

    let prog_id_key = sandbox.key.open(r"Software\Classes\io.mpv.umpv").unwrap();
    assert_eq!(prog_id_key.get_string("").unwrap(), "");
    assert_eq!(prog_id_key.get_u32("EditFlags").unwrap(), 0x0001_0000);
    assert_eq!(
        prog_id_key
            .open(r"shell\open\command")
            .unwrap()
            .get_string("")
            .unwrap(),
        shell_open_command().as_ref()
    );
}

#[test]
fn unregister_restores_only_umpv_extensions() {
    let sandbox = Sandbox::new();
    let associations =
        sandbox.create_associations(&[(".mkv", "io.mpv.file"), (".mp4", "io.mpv.file")]);
    register(&shell_open_command()).unwrap();
    associations.set_string(".mp4", "other.player").unwrap();

    assert!(matches!(unregister(), Ok(UnregisterOutcome::Extensions(1))));

    assert_eq!(associations.get_string(".mkv").unwrap(), "io.mpv.file");
    assert_eq!(associations.get_string(".mp4").unwrap(), "other.player");
    assert!(!sandbox.prog_id_exists());
}

#[test]
fn unregister_reports_a_lone_prog_id() {
    let sandbox = Sandbox::new();
    ProgId::UMPV.write(&shell_open_command()).unwrap();

    assert!(matches!(unregister(), Ok(UnregisterOutcome::ProgIdOnly)));
    assert!(!sandbox.prog_id_exists());
}

#[test]
fn unregister_without_registration_does_nothing() {
    let sandbox = Sandbox::new();
    assert!(matches!(unregister(), Ok(UnregisterOutcome::Nothing)));

    let associations = sandbox.create_associations(&[(".mkv", "io.mpv.file")]);
    assert!(matches!(unregister(), Ok(UnregisterOutcome::Nothing)));
    assert_eq!(associations.get_string(".mkv").unwrap(), "io.mpv.file");
}
