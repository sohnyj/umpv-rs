use std::error;
use std::fmt;
use std::ptr;

use windows_registry::{CURRENT_USER, Key, Value};
use windows_result::WIN32_ERROR;
use windows_sys::Win32::Foundation::ERROR_FILE_NOT_FOUND;
use windows_sys::Win32::UI::Shell::{self, FTA_OpenIsSafe, SHCNE_ASSOCCHANGED, SHCNF_IDLIST};

use crate::command_line::ShellOpenCommand;

#[derive(Debug)]
pub(crate) enum Error {
    NoAssociations,
    AssociationsReadFailed(windows_result::Error),
    ProgIdWriteFailed(windows_result::Error),
    NoExtensionsRegistered,
    ProgIdRemoveFailed(windows_result::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoAssociations => formatter
                .write_str("No mpv file associations found.\nRun 'mpv.exe --register' first."),
            Self::AssociationsReadFailed(error) => {
                write!(
                    formatter,
                    "Failed to read the mpv file associations: {error}"
                )
            }
            Self::ProgIdWriteFailed(error) => {
                write!(
                    formatter,
                    "Failed to write umpv ProgID to registry: {error}"
                )
            }
            Self::NoExtensionsRegistered => {
                formatter.write_str("Failed to register any file associations.")
            }
            Self::ProgIdRemoveFailed(error) => {
                write!(
                    formatter,
                    "Failed to remove umpv ProgID from registry: {error}"
                )
            }
        }
    }
}

impl error::Error for Error {}

const FILE_ASSOCIATIONS_SUBKEY: &str = r"Software\Clients\Media\mpv\Capabilities\FileAssociations";
const CLASSES_SUBKEY: &str = r"Software\Classes";
const DEFAULT_VALUE_NAME: &str = "";

fn is_not_found(error: &windows_result::Error) -> bool {
    WIN32_ERROR::from_error(error) == Some(WIN32_ERROR(ERROR_FILE_NOT_FOUND))
}

fn notify_shell_change() {
    // SAFETY: `SHCNE_ASSOCCHANGED` requires both item pointers null.
    unsafe {
        Shell::SHChangeNotify(
            SHCNE_ASSOCCHANGED.cast_signed(),
            SHCNF_IDLIST,
            ptr::null(),
            ptr::null(),
        );
    }
}

enum RemoveOutcome {
    Removed,
    NotFound,
}

#[derive(Clone, Copy)]
struct ProgId(&'static str);

impl ProgId {
    const UMPV: Self = Self("io.mpv.umpv");
    const MPV: Self = Self("io.mpv.file");

    fn subkey(self) -> String {
        format!(r"{CLASSES_SUBKEY}\{}", self.0)
    }

    fn matches(self, value: Value) -> bool {
        String::try_from(value).is_ok_and(|value| value == self.0)
    }

    fn write(self, shell_open_command: &ShellOpenCommand) -> windows_registry::Result<()> {
        let prog_id_key = CURRENT_USER.create(self.subkey())?;
        // Empty so the shell shows the extension instead of this ProgID's name.
        prog_id_key.set_string(DEFAULT_VALUE_NAME, "")?;
        prog_id_key.set_u32("EditFlags", FTA_OpenIsSafe.cast_unsigned())?;
        prog_id_key
            .create(r"shell\open\command")?
            .set_string(DEFAULT_VALUE_NAME, shell_open_command)
    }

    fn remove(self) -> Result<RemoveOutcome, Error> {
        match CURRENT_USER.remove_tree(self.subkey()) {
            Ok(()) => Ok(RemoveOutcome::Removed),
            Err(error) if is_not_found(&error) => Ok(RemoveOutcome::NotFound),
            Err(error) => Err(Error::ProgIdRemoveFailed(error)),
        }
    }
}

struct Extension(String);

impl TryFrom<String> for Extension {
    type Error = String;

    fn try_from(name: String) -> Result<Self, Self::Error> {
        if name.starts_with('.') && name.len() > 1 {
            Ok(Self(name))
        } else {
            Err(name)
        }
    }
}

struct FileAssociations(Key);

impl FileAssociations {
    fn open() -> windows_registry::Result<Self> {
        CURRENT_USER
            .options()
            .read()
            .write()
            .open(FILE_ASSOCIATIONS_SUBKEY)
            .map(Self)
    }

    fn extensions(
        &self,
        accept_prog_id: impl Fn(Value) -> bool,
    ) -> windows_registry::Result<Vec<Extension>> {
        Ok(self
            .0
            .values()?
            .filter_map(|(name, prog_id)| {
                let extension = Extension::try_from(name).ok()?;
                accept_prog_id(prog_id).then_some(extension)
            })
            .collect())
    }

    fn associate(&self, extensions: &[Extension], prog_id: ProgId) -> usize {
        let mut count = 0;
        for extension in extensions {
            if self.0.set_string(&extension.0, prog_id.0).is_ok() {
                count += 1;
            }
        }
        count
    }
}

pub(crate) fn register(shell_open_command: &ShellOpenCommand) -> Result<usize, Error> {
    let associations = FileAssociations::open().map_err(|error| {
        if is_not_found(&error) {
            Error::NoAssociations
        } else {
            Error::AssociationsReadFailed(error)
        }
    })?;
    let extensions = associations
        .extensions(|_| true)
        .map_err(Error::AssociationsReadFailed)?;
    if extensions.is_empty() {
        return Err(Error::NoAssociations);
    }

    ProgId::UMPV
        .write(shell_open_command)
        .map_err(Error::ProgIdWriteFailed)?;

    let extension_count = associations.associate(&extensions, ProgId::UMPV);
    if extension_count == 0 {
        return Err(Error::NoExtensionsRegistered);
    }

    notify_shell_change();
    Ok(extension_count)
}

pub(crate) enum UnregisterOutcome {
    Nothing,
    ProgIdOnly,
    Extensions(usize),
}

pub(crate) fn unregister() -> Result<UnregisterOutcome, Error> {
    let extension_count = match FileAssociations::open() {
        Ok(associations) => {
            let extensions = associations
                .extensions(|prog_id| ProgId::UMPV.matches(prog_id))
                .map_err(Error::AssociationsReadFailed)?;
            associations.associate(&extensions, ProgId::MPV)
        }
        Err(error) if is_not_found(&error) => 0,
        Err(error) => return Err(Error::AssociationsReadFailed(error)),
    };
    let prog_id_removal = ProgId::UMPV.remove()?;

    let unregistered = match (extension_count, prog_id_removal) {
        (0, RemoveOutcome::NotFound) => UnregisterOutcome::Nothing,
        (0, RemoveOutcome::Removed) => UnregisterOutcome::ProgIdOnly,
        _ => UnregisterOutcome::Extensions(extension_count),
    };
    if !matches!(unregistered, UnregisterOutcome::Nothing) {
        notify_shell_change();
    }
    Ok(unregistered)
}

#[cfg(test)]
mod tests;
