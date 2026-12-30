use std::env;
use std::os::windows::ffi::OsStringExt;

use super::*;

fn parse(arguments: &[&str]) -> Result<Command, Error> {
    Command::from_arguments(arguments.iter().map(OsString::from))
}

fn parse_open(arguments: &[&str]) -> (Option<String>, &'static str) {
    match parse(arguments).unwrap() {
        Command::Open {
            file,
            loadfile_flags,
        } => (file.map(|file| file.0), loadfile_flags.as_str()),
        _ => panic!("{arguments:?} should open a file"),
    }
}

#[test]
fn loadfile_flags_use_mpv_spellings() {
    for text in [
        "replace",
        "append",
        "append+play",
        "insert-next",
        "insert-next+play",
    ] {
        assert_eq!(text.parse::<LoadfileFlags>().unwrap().to_string(), text);
    }
}

#[test]
fn unsupported_loadfile_flags_are_rejected() {
    for text in ["", "Replace", "append-play", "insert-at"] {
        assert!(
            matches!(
                parse(&[&format!("--loadfile={text}")]),
                Err(Error::UnsupportedLoadfileFlags(flags)) if flags == text
            ),
            "{text:?}"
        );
    }
}

#[test]
fn no_arguments_open_nothing() {
    assert_eq!(parse_open(&[]), (None, "replace"));
}

#[test]
fn options_apply_on_either_side_of_the_file() {
    let expected = (Some(r"C:\a.mkv".to_owned()), "append");
    assert_eq!(parse_open(&["--loadfile=append", r"C:\a.mkv"]), expected);
    assert_eq!(parse_open(&[r"C:\a.mkv", "--loadfile=append"]), expected);
}

#[test]
fn arguments_after_the_end_of_options_are_files() {
    let (file, _) = parse_open(&["--", "--register"]);
    assert!(file.unwrap().ends_with(r"\--register"));
}

#[test]
fn first_occurrence_wins() {
    assert_eq!(
        parse_open(&[
            "--loadfile=append",
            "--loadfile=insert-next",
            r"C:\a.mkv",
            r"C:\b.mkv",
        ]),
        (Some(r"C:\a.mkv".to_owned()), "append")
    );
    assert!(matches!(
        parse(&["--register", "--unregister"]),
        Ok(Command::Register { .. })
    ));
    assert!(matches!(
        parse(&["--unregister", "--register"]),
        Ok(Command::Unregister)
    ));
}

#[test]
fn register_keeps_the_loadfile_flags() {
    assert!(matches!(
        parse(&["--register", "--loadfile=append+play"]),
        Ok(Command::Register {
            loadfile_flags: LoadfileFlags::AppendPlay
        })
    ));
}

#[test]
fn unknown_options_are_rejected() {
    for option in ["--help", "--loadfile", "--Register"] {
        assert!(
            matches!(parse(&[option]), Err(Error::UnknownOption(unknown)) if unknown == option),
            "{option}"
        );
    }
}

#[test]
fn non_unicode_arguments_are_rejected() {
    let unpaired_surrogate = OsString::from_wide(&[0xD800]);
    assert!(matches!(
        Command::from_arguments([unpaired_surrogate.clone()]),
        Err(Error::NonUnicodeArgument(argument)) if argument == unpaired_surrogate
    ));
}

#[test]
fn relative_paths_become_absolute() {
    let expected = env::current_dir().unwrap().join("a.mkv");
    assert_eq!(
        Path::new(&"a.mkv".parse::<LocalFile>().unwrap().0),
        expected
    );
}

#[test]
fn drive_and_network_paths_are_kept() {
    for path in [r"C:\videos\a.mkv", r"\\server\share\a.mkv"] {
        assert_eq!(path.parse::<LocalFile>().unwrap().0, path);
    }
}

#[test]
fn urls_are_rejected() {
    for url in [
        "https://example.com/a.mkv",
        "HTTP://example.com/a.mkv",
        "ytdl://a",
    ] {
        assert!(
            matches!(url.parse::<LocalFile>(), Err(Error::UnsupportedUrl)),
            "{url}"
        );
    }
}

#[test]
fn shell_open_command_quotes_both_paths() {
    assert_eq!(
        ShellOpenCommand::new(
            Path::new(r"C:\Program Files\mpv\umpv.exe"),
            LoadfileFlags::AppendPlay
        )
        .as_ref(),
        r#""C:\Program Files\mpv\umpv.exe" --loadfile=append+play -- "%L""#
    );
}
