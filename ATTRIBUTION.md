# Attribution

- [Orchard survey rover pilot](examples/orchard-pilot.jplan) is a synthetic example of a project in progress. The manual includes the same plan in its [sample downloads](manual/src/samples/).

- Kestrel hardware is a synthetic test plan at `crates/formats/tests/fixtures/kestrel-hardware.jplan`. The generator in `crates/formats/examples/kestrel_hardware.rs` uses the model in `crates/formats/tests/support/kestrel_hardware.rs`. The Field Kit Launch example is the small planning demo in `examples/parallel-tracks.jplan` and its Schedule XML companion.
- The report font directory includes Ubuntu font files and their [licence and copyright notices](crates/formats/assets/report-fonts/LICENCE.txt). JacaPlan uses these faces in rendered reports and may embed font data in PDF exports.
- Gantt uses [Droid Sans Fallback](crates/formats/assets/gantt-fonts/DROID-NOTICE.txt) and [Noto Sans Arabic, Hebrew and Devanagari](crates/formats/assets/gantt-fonts/NOTO-LICENSE.txt). JacaPlan may embed these fonts in PDF exports.
- Default desktop fonts come from the locked `epaint_default_fonts` package. The accompanying [font notices](licenses/third-party/egui-default-fonts/) come from the locked package. See the [font sources and licence information](https://github.com/emilk/egui/tree/0.32.3/crates/epaint_default_fonts).
- The generated manual uses the assets that ship in mdBook 0.5.3. The tool's source and licence notices are part of the [mdBook release](https://github.com/rust-lang/mdBook/tree/v0.5.3).

## Desktop distribution

The [dependency inventory](licenses/desktop.json) contains the licence texts and notices for the planner's locked Windows, Linux, macOS and WebAssembly dependencies. Open **? → Licences** to read them by package. The [generator](scripts/desktop-licences.py) takes notices from Cargo packages and supplements missing files with the following sources.

- [AccessKit](https://github.com/AccessKit/accesskit/blob/daf5fafd63c42f62cc824a1f72e17aff1d102108/LICENSE-MIT), [egui](https://github.com/emilk/egui/blob/af96e0373c18477b77236e2bfc89735af007b1c2/LICENSE-MIT), [profiling](https://github.com/aclysma/profiling/blob/8271551172eb6fa4cba47369aedd93790c623df9/LICENSE-MIT) and [clipboard-win](https://github.com/DoumanAsh/clipboard-win/blob/a71229f8eab05000491982a0e6b4b3e66b3e0c6c/LICENSE) provide licence files at the workspace root.
- The Objective-C bindings use the [original MIT text](https://github.com/madsmtm/objc2/blob/4fc083f1c6d6784577e38b0ee8dbd344481e2fd2/LICENSE.txt) and [upstream licensing notes](https://github.com/madsmtm/objc2/blob/d7d2fa23ceaa5e6096c923b081040e5d81b3b9df/LICENSE.md). The MIT notice for Steven Sheldon's [dispatch](https://github.com/SSheldon/rust-dispatch/tree/82d6c7a5b75dc0c71c3f46f87bb6c16a476f7748) uses the same author's MIT text.
- The atspi-proxies crate uses its atspi workspace's licence. The Apache 2.0 text is also included with JacaPlan.
- The Rust standard library is copyright The Rust Project Developers. See [Rust contributors](https://thanks.rust-lang.org/).
- Mozilla root certificates come from webpki-roots under the Community Data License Agreement – Permissive 2.0. The inventory also includes the separate notices for ring, BoringSSL and bundled Wayland protocols.
