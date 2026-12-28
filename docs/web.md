# JacaPlan web editor

The web build runs the Rust editor on a WebGL canvas using eframe and WebAssembly. The browser reads selected files into memory and downloads new copies. Scheduling, validation and editing use the desktop code. No project server, account or database is needed.

## Build

Install stable Rust and Python 3.11 or later. The wasm-bindgen CLI must match the version of the wasm-bindgen library in `Cargo.lock`. From the repository root, run these commands.

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --locked --version 0.2.130
python3 scripts/build_web.py --standalone
```

You can also point `WASM_BINDGEN` at a matching prebuilt executable. The script checks the version and prints the required installation command if it changes.

- Open `dist/JacaPlan.html` directly in a recent desktop browser to run the editor offline. This file contains the editor and the Field Kit Launch example.
- Serve `dist/web/` to use the static web app. The build script always creates this directory. Omit `--standalone` to skip the single-file edition.

```sh
python3 -m http.server 8077 --bind 127.0.0.1 --directory dist/web
```

Open [the local editor](http://127.0.0.1:8077/). The modular build requires HTTP or HTTPS. Both editions require JavaScript, WebAssembly, WebGL and the browser's gzip DecompressionStream support.

## Automatic deployment

The [Web app workflow](../.github/workflows/web-app.yml) builds the editor and checks local file editing in Chrome whenever a pull request or a push to `main` changes the editor, shared code, build inputs or workflow. It also verifies the standalone edition. Only successful builds on `main` can deploy. To rebuild manually, select **Actions → Web app → Run workflow** on `main`.

The deploy job takes only the tested `dist/web/` artifact and publishes it to the `jacaplan-app` Cloudflare Pages Direct Upload project. The deploy job uses the same [GitHub environment and Pages credentials](website.md#one-time-setup) as the homepage. The build and tests run without deployment credentials. Routine deployments require no DNS access.

The editor's custom domain is `app.jacaplan.com`. Keep it attached to `jacaplan-app` in Pages and point the proxied `app` CNAME to `jacaplan-app.pages.dev`. Use [the Pages address](https://jacaplan-app.pages.dev/) to check the editor independently of custom DNS. The [landing page](website.md) has its own project and workflow.

When updating wasm-bindgen, update the CLI version and release archive SHA-256 in the workflow to match `Cargo.lock`. The build script also checks the CLI version before compiling.

## Static hosting

For a manual deployment, publish only the contents of `dist/web/`. Deploy the files together so the JavaScript bindings match the compiled module.

The build script compresses the WebAssembly into `editor.bin` and checks the Pages 25 MiB asset limit. Serve the bytes as a normal binary file. The loader decompresses them before streaming the module to WebAssembly. Do not set a gzip content encoding on the file yourself. The included `_headers` configures Pages to allow WebAssembly and same-origin assets. Other static servers can use the same policy.

## Verification

Build both editions, build the CLI and run the browser checks with Node.js and Playwright available. Set `CHROME` to a local Chrome or Chromium executable to use an existing installation. Set `JACAPLAN_CLI` if the CLI is outside `target/debug`.

```sh
cargo build --locked --bin jacaplan-cli
cargo clippy --locked --target wasm32-unknown-unknown --bin jacaplan -- -D warnings
node scripts/test_web.cjs
```

The checks exercise the compiled editor in Chromium, serve the static assets with the Pages content security policy and reject unexpected network requests. They use local fixtures and validate the downloaded schedule with the native CLI. On failure, inspect `target/web-failure.png`.

See [editing local files in the browser](../manual/src/files.md#edit-a-plan-in-the-browser) for the file workflow and limitations.
