<p align="center">
  <img src="assets/jacaplan.png" width="96" height="96" alt="JacaPlan" />
</p>

<h1 align="center">JacaPlan</h1>

<p align="center">
  <strong>Open-source project planning for Windows, macOS and Linux.</strong><br />
  Build a schedule, assign people and see how a delay changes your finish date.
</p>

<p align="center">
  <a href="https://jacaplan.com/">Website</a> ·
  <a href="https://jacaplan.com/guides/procurement-lead-times/">Rover scheduling guide</a> ·
  <a href="#download">Download</a> ·
  <a href="https://ryan6338.github.io/JacaPlan/#open-the-walkthrough">Walkthrough</a> ·
  <a href="https://ryan6338.github.io/JacaPlan/">Manual</a> ·
  <a href="docs/mcp.md">MCP</a> ·
  <a href="https://github.com/Ryan6338/JacaPlan/issues/new">Report an issue</a>
</p>

<p align="center">
  <a href="#for-developers"><img src="https://img.shields.io/badge/Rust-2024-99572e?logo=rust&amp;logoColor=white" alt="Rust 2024" /></a>
  <a href="examples/parallel-tracks.jplan"><img src="https://img.shields.io/badge/sample-Field%20Kit%20Launch-7943c9" alt="Sample project · Field Kit Launch" /></a>
  <a href="#licence"><img src="https://img.shields.io/badge/licence-MIT%20OR%20Apache--2.0-518516" alt="MIT OR Apache-2.0" /></a>
</p>

<p align="center">
  <a href="https://openmacapps.com/apps/jaca-plan/"><img src="https://openmacapps.com/badge-large.svg" width="192" height="52" alt="Listed on OpenMacApps" /></a>
</p>

![JacaPlan saves a baseline, extends Bench setup by one working day and traces the delayed release through the network diagram.](docs/screenshots/demo.gif)

**Try it yourself.** Choose **? → Walkthrough** in the title bar to build a schedule from a blank practice plan. Watch the cursor demonstrate each step, then try it yourself, from adding the first task to creating a delivery report. Your open project stays separate.

To follow the demo above, open [Field Kit Launch](examples/parallel-tracks.jplan) and choose **Baseline → Set baseline**.
Drag the right edge of **Task A · Bench setup** to 13 January. Validation now starts a day later, moving **Release to field** from 15 to 16 January.
The thin bars show the original dates. Use **Save as** to keep the sample intact.

> [!WARNING]
> JacaPlan is an **alpha release** and changes rapidly. We do not guarantee stability or continued support for older project files and workflows.

## Web editor

[Build JacaPlan for the browser](docs/web.md) to edit local `.jplan` files with the same Rust scheduling engine and Gantt chart. The build produces a static web app and an optional standalone HTML file. **Save a copy** downloads your changes and leaves the original file untouched.

## Download

Choose an installer from [JacaPlan downloads](https://jacaplan.com/#download) to add the app to your desktop’s applications list. Expand **Portable downloads** to run without installing. [GitHub Releases](https://github.com/Ryan6338/JacaPlan/releases) also lists each file by version.

| Platform | Installer filename ending | Portable filename ending |
| --- | --- | --- |
| Windows x86-64 | `windows-x86_64-setup.exe` | `windows-x86_64.exe` |
| macOS Apple silicon | `macos-aarch64.pkg` | `macos-aarch64` |
| macOS Intel | `macos-x86_64.pkg` | `macos-x86_64` |
| Linux x86-64 | `linux-x86_64.deb` | `linux-x86_64` |
| Linux ARM64 | `linux-aarch64.deb` | `linux-aarch64` |

The Linux installers are for compatible Debian and Ubuntu systems. Use a portable build on other distributions.

The `.sig` files are detached signatures. See the [installation and update guide](https://ryan6338.github.io/JacaPlan/updates.html) or [build from source](#for-developers).

## Features

- **[Scheduling](https://ryan6338.github.io/JacaPlan/planning.html)** — Drag Gantt bars, link tasks and set working calendars. Follow the critical path in Network or present milestones on a timeline.
- **[Resources](https://ryan6338.github.io/JacaPlan/resources.html)** — Assign people, reserve equipment and check demand against available hours.
- **[Progress and costs](https://ryan6338.github.io/JacaPlan/tracking.html)** — Save baselines, record actual work and compare dates, costs and earned value against the plan.
- **[Procurement and backlog](https://ryan6338.github.io/JacaPlan/index.html#review-a-project-in-progress)** — Delay the camera delivery in the [Orchard survey rover pilot](examples/orchard-pilot.jplan) and see how it affects the third software sprint and the handover date.
- **[Schedule risk](https://ryan6338.github.io/JacaPlan/risk-recovery.html)** — Simulate uncertain task durations and delivery times to estimate the chance of meeting a deadline.
- **[Linked projects](https://ryan6338.github.io/JacaPlan/linked-projects.html)** — Coordinate dependencies and shared resources across separate schedules in a `.jmaster` file.
- **[Files and reports](https://ryan6338.github.io/JacaPlan/files.html)** — Keep editable `.jplan` files locally, exchange schedules as XML and share [PDF reports](https://ryan6338.github.io/JacaPlan/reports.html), spreadsheets or an interactive HTML schedule.

## For developers

Install stable Rust, Git and the [build tools for your platform](docs/build.md). These commands launch the sample shown above.

```sh
git clone https://github.com/Ryan6338/JacaPlan.git
cd JacaPlan
cargo run --release --locked --bin jacaplan -- examples/parallel-tracks.jplan
```

- **Automation** — Inspect and convert plans with the [CLI](docs/cli.md). Connect an [MCP client](docs/mcp.md) to a saved plan or a desktop session you explicitly enable.
- **Contributing** — Read [CONTRIBUTING.md](CONTRIBUTING.md), run the [workspace checks](docs/build.md#contributor-checks) or follow the [macOS test plan](docs/macos-test-plan.md).
- **Publishing** — [Build the manual](docs/publishing.md) or [package and sign a desktop release](docs/desktop-releases.md).
- **Website** — [Preview or deploy the static landing page](docs/website.md) on Cloudflare Pages.

## Support

Use the [issue tracker](https://github.com/Ryan6338/JacaPlan/issues) for questions and bugs. In JacaPlan, choose **? → Report an issue** in the title bar to open a GitHub draft. Follow [SECURITY.md](SECURITY.md) to report a vulnerability privately.

## Disclaimer

JacaPlan is provided as is. To the extent permitted by applicable law, the copyright holders, maintainers, and contributors disclaim express and implied warranties and exclude liability for loss or damage arising from use of, inability to use, or reliance on JacaPlan or its outputs. Check schedules, calculations, and exports before relying on them.

The applicable software licence governs its warranty and liability terms. This notice preserves any rights, remedies, guarantees, or liabilities that applicable law protects from exclusion or limitation.

## Licence

JacaPlan’s original source, documentation and examples are available under your choice of the [MIT License](LICENSE-MIT) or the [Apache License 2.0](LICENSE-APACHE).

Third-party material retains its own terms. See [ATTRIBUTION.md](ATTRIBUTION.md) and [NOTICE](NOTICE). Select **? → About JacaPlan** in the title bar to check the installed version and read the project, dependency and font licences.
