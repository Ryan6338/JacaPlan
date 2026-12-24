# Build and start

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

## Planner title bar

Drag the centred project name or the empty space around it to move the window. Double-click there to maximise or restore it. The planning tabs stay below the title bar.

Choose **File → Save** to save the plan. The coloured dot and text at the top right show the current save status, followed by the JacaPlan version. Open the three-line **Project menu** beside **File** for **Configure Project**, **Theme** and **Task categories**.

Click the version number for offline release notes. Builds configured with a public GitHub repository also offer [update checks](updates.md). To enable manual checks in a source build, set `JACAPLAN_UPDATE_REPOSITORY` to the public repository’s `owner/name` before running Cargo. Leave it unset to build without an update source.

Windows and Linux show window controls on the right. macOS keeps its standard controls on the left. To use your desktop’s separate title bar, set the environment variable `JACAPLAN_TITLEBAR=system` before starting JacaPlan. Unset it and restart to return to the integrated layout.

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
