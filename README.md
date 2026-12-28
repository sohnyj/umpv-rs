# umpv-rs

A single-instance mpv launcher for Windows. Opens files in a running mpv window via named pipe IPC, or launches a new instance if none is running.

## Minimum Requirements

- **OS**: Windows 10 (x64)
- **CPU**: x86-64
- **mpv**: 0.42

## Usage

**Place `umpv.exe` next to `mpv.exe`.** umpv launches `mpv.exe` from its own directory, so PATH is not consulted.

### 1. Register extensions with mpv

Specify the extensions to register. Leave a category empty (`=`) to skip it. See [mpv's `--register`](https://mpv.io/manual/master/#options-register).

```bat
.\mpv.com --register --video-exts=mp4,mkv --audio-exts= --image-exts= --archive-exts= --playlist-exts=
```

### 2. Point those extensions at umpv

```bat
.\umpv.exe --register --loadfile=append+play
```

Only extensions registered in step 1 are processed. `--loadfile=` is optional and defaults to `replace`.

To make umpv the default for each extension, go to Windows Settings > Apps > Default apps > mpv, and select umpv.

> [!NOTE]
> Associations are registered per user under `HKEY_CURRENT_USER`. Administrator privileges are neither required nor supported.

### 3. Unregister

```bat
.\umpv.exe --unregister
```

Points the extensions back at mpv and removes all registry entries umpv created (`HKEY_CURRENT_USER\Software\Classes\io.mpv.umpv`). Defaults set by other applications are not restored.

## Loadfile modes

`--loadfile=<value>` controls how files are added to the mpv playlist. Set at registration time.

| Value | Description |
|-------|-------------|
| `replace` | Stop current playback and play the new file (default) |
| `append` | Append to the end of the playlist |
| `append+play` | Append, and start playback if nothing is playing |
| `insert-next` | Insert after the current item |
| `insert-next+play` | Insert after the current item, and start playback if nothing is playing |

`insert-at` and `insert-at+play` are not supported, as umpv alone cannot determine the playlist index. See the [mpv documentation](https://mpv.io/manual/master/#command-interface-[%3Coptions%3E]]]) for the full list.

## Building

umpv is built from Linux (including WSL) for the `x86_64-pc-windows-msvc` target.

```bash
sudo apt-get update
sudo apt-get install -y build-essential llvm

curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
source ~/.cargo/env
rustup target add x86_64-pc-windows-msvc

cargo install cargo-xwin

cargo xwin build --release
```

Output: `target/x86_64-pc-windows-msvc/release/umpv.exe`

## Acknowledgements

`umpv.ico` is a colorized version of the `video-clip` icon from Microsoft's [Fluent UI System Icons](https://github.com/microsoft/fluentui-system-icons) (MIT License).

## License

Licensed under the GNU General Public License v3.0 or later.
