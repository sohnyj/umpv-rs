use std::error;
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::io;
use std::path::{self, Path};
use std::str::FromStr;

use serde::{Serialize, Serializer};

enum Mode {
    Register,
    Unregister,
}

const LOADFILE_OPTION_PREFIX: &str = "--loadfile=";

#[derive(Clone, Copy, Default)]
pub(crate) enum LoadfileFlags {
    #[default]
    Replace,
    Append,
    AppendPlay,
    InsertNext,
    InsertNextPlay,
}

impl LoadfileFlags {
    const ALL: &[Self] = &[
        Self::Replace,
        Self::Append,
        Self::AppendPlay,
        Self::InsertNext,
        Self::InsertNextPlay,
    ];

    fn as_str(self) -> &'static str {
        match self {
            Self::Replace => "replace",
            Self::Append => "append",
            Self::AppendPlay => "append+play",
            Self::InsertNext => "insert-next",
            Self::InsertNextPlay => "insert-next+play",
        }
    }
}

impl fmt::Display for LoadfileFlags {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl FromStr for LoadfileFlags {
    type Err = Error;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .iter()
            .copied()
            .find(|flags| flags.as_str() == text)
            .ok_or_else(|| Error::UnsupportedLoadfileFlags(text.to_owned()))
    }
}

impl Serialize for LoadfileFlags {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

#[derive(Debug)]
pub(crate) enum Error {
    NonUnicodeArgument(OsString),
    UnknownOption(String),
    UnsupportedLoadfileFlags(String),
    UnsupportedUrl,
    AbsolutePathFailed(io::Error),
    NonUnicodePath(OsString),
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NonUnicodeArgument(argument) => {
                write!(
                    formatter,
                    "Argument is not valid Unicode: {}",
                    argument.display()
                )
            }
            Self::UnknownOption(option) => write!(formatter, "Unknown option: {option}"),
            Self::UnsupportedLoadfileFlags(loadfile_flags) => {
                write!(formatter, "Unsupported loadfile flags: {loadfile_flags}")
            }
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
        }
    }
}

impl error::Error for Error {}

fn has_url_scheme(argument: &str) -> bool {
    let Some((scheme, _)) = argument.split_once("://") else {
        return false;
    };
    scheme.starts_with(|character: char| character.is_ascii_alphabetic())
        && scheme.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '+' | '-' | '.')
        })
}

pub(crate) struct LocalFile(String);

impl AsRef<OsStr> for LocalFile {
    fn as_ref(&self) -> &OsStr {
        self.0.as_ref()
    }
}

impl Serialize for LocalFile {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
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

pub(crate) enum Command {
    Register {
        loadfile_flags: LoadfileFlags,
    },
    Unregister,
    Open {
        /// The shell passes one file per invocation; extra files are ignored.
        file: Option<LocalFile>,
        loadfile_flags: LoadfileFlags,
    },
}

impl Command {
    pub(crate) fn from_arguments(
        arguments: impl IntoIterator<Item = OsString>,
    ) -> Result<Self, Error> {
        let mut mode = None;
        let mut loadfile_flags = None;
        let mut file = None;
        let mut past_end_of_options = false;

        for argument in arguments {
            let argument = argument.into_string().map_err(Error::NonUnicodeArgument)?;
            if past_end_of_options || !argument.starts_with("--") {
                file = file.or(Some(argument));
                continue;
            }
            match argument.as_str() {
                "--" => past_end_of_options = true,
                "--register" => mode = mode.or(Some(Mode::Register)),
                "--unregister" => mode = mode.or(Some(Mode::Unregister)),
                option => match option.strip_prefix(LOADFILE_OPTION_PREFIX) {
                    Some(text) => loadfile_flags = loadfile_flags.or(Some(text.parse()?)),
                    None => return Err(Error::UnknownOption(argument)),
                },
            }
        }

        let loadfile_flags = loadfile_flags.unwrap_or_default();

        Ok(match mode {
            Some(Mode::Register) => Self::Register { loadfile_flags },
            Some(Mode::Unregister) => Self::Unregister,
            None => Self::Open {
                file: file.as_deref().map(LocalFile::try_from).transpose()?,
                loadfile_flags,
            },
        })
    }
}

pub(crate) struct ShellOpenCommand(String);

impl ShellOpenCommand {
    /// `%L` is the shell's placeholder for the selected file.
    pub(crate) fn new(umpv_path: &Path, loadfile_flags: LoadfileFlags) -> Self {
        Self(format!(
            "\"{}\" {LOADFILE_OPTION_PREFIX}{loadfile_flags} -- \"%L\"",
            umpv_path.display()
        ))
    }
}

impl AsRef<str> for ShellOpenCommand {
    fn as_ref(&self) -> &str {
        &self.0
    }
}
