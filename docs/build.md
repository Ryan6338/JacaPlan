# Build JacaPlan from source

Install stable Rust with Cargo and a native linker. Use Git to check out the source.

| Platform | Prerequisites |
| --- | --- |
| Windows | MSVC Rust toolchain, native C++ compiler and Windows SDK. |
| macOS | Native Rust toolchain and Xcode Command Line Tools (`xcode-select --install`). |
| Linux | OpenGL, Wayland or X11, and an XDG FileChooser portal backend if your desktop has none. |

On Debian or Ubuntu, these packages provide development and runtime support for the desktop build. On other distributions, use the corresponding packages.

```sh
sudo apt install build-essential pkg-config libgl-dev libegl-dev libwayland-dev \
  libxkbcommon-dev libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev \
  libgl1-mesa-dri libxi6 libxcursor1 libxrandr2 libxinerama1 libxkbcommon-x11-0
```

From the directory containing `Cargo.toml`:

```sh
cargo build --workspace --locked
cargo run --locked --bin jacaplan
```

The first build downloads dependencies. You can then plan offline. If the application starts but the Linux file picker fails to open, install a FileChooser backend for your desktop, then sign out and back in.

## Desktop build options

Set `JACAPLAN_UPDATE_REPOSITORY` to a public GitHub repository’s `owner/name` before running Cargo to enable manual update checks in a source build. See the [release build configuration](desktop-releases.md) for signed updates.

Set `JACAPLAN_TITLEBAR=system` before starting JacaPlan to use the desktop’s separate title bar. Unset it and restart to return to the integrated layout. Administrators can set `JACAPLAN_MANAGED=1` to disable automatic update checks and in-app installation for managed copies.

On Linux, `SIGTERM` saves unsaved local project edits to recovery. On the next start, **Recover** opens the saved recovery copy. An invalid edit or recovery write failure keeps the application open for review.

## Contributor checks

```sh
cargo metadata --locked --format-version 1
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo clippy --workspace --all-targets --no-default-features --locked -- -D warnings
cargo test --workspace --locked
cargo build --workspace --locked
cargo build --locked --no-default-features --bin jacaplan-cli
```

To test standalone HTML exports, set `CHROME` to a local Chromium or Chrome executable and run `python scripts/test_html_viewer.py` with Python 3.11 or later. On Windows, install `playwright` in your Python environment with `python -m pip install playwright` so the test can set a different time zone for each browser context. The test uses your existing browser. Set `JACAPLAN_CLI` if the CLI is outside `target/debug`.

Build the manual using the version and commands in [Maintain and publish the manual](publishing.md).

## Set up MPP import

Install Java and put it on `PATH`. On Windows, the first import downloads and verifies [MPXJ 16.12.0](https://github.com/joniles/mpxj/releases/tag/v16.12.0) and caches it under `%LOCALAPPDATA%/JacaPlan/mpxj/16.12.0` for offline use. To use an existing copy or set up another platform, extract MPXJ and set `JACAPLAN_MPXJ_HOME` to the directory containing `mpxj.jar` and `lib/` before launching JacaPlan. See [read-only MPP import](../manual/src/files.md#read-only-mpp-import).

### Test MPP import

Set `JACAPLAN_SYNTHETIC_MPP` to the generated test fixture `junit/data/generated/task-textvalues/task-textvalues-project2019-mpp14.mpp` from the MPXJ 16.12.0 source checkout. Run `cargo test --locked -p jacaplan-formats --test mpxj_import -- --include-ignored` to verify conversion and check that the input bytes remain unchanged.
