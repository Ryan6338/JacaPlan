# CLI reference

Use the CLI to review or convert a plan from the terminal. The CLI calculates the schedule with the same planning model as the desktop app. Build a CLI without desktop dependencies:

```sh
cargo build --locked --no-default-features --bin jacaplan-cli
```

## Check a plan

Run from the source root. Replace `target/debug/jacaplan-cli` with `.\target\debug\jacaplan-cli.exe` in PowerShell.

```sh
target/debug/jacaplan-cli --help
target/debug/jacaplan-cli inspect examples/parallel-tracks.jplan
target/debug/jacaplan-cli resources examples/parallel-tracks.jplan
```

The sample starts on 9 January 2026 and initially finishes at 17:00 on 15 January. An asterisk marks a critical task in `inspect`. Its indented explanation shows which link or calendar rule drives the task.

## Edit a disposable copy

```sh
mkdir -p ./release-output
cp examples/parallel-tracks.jplan ./release-output/demo.jplan
target/debug/jacaplan-cli duration ./release-output/demo.jplan 2 2d
target/debug/jacaplan-cli inspect ./release-output/demo.jplan
```

In PowerShell use `New-Item -ItemType Directory -Force release-output` and `Copy-Item` for the first two lines. The `duration` command writes the native plan. Reopen it in the desktop to see the result. Keep other editors closed while making a file edit. Check for a file conflict before retrying.

## Export and inspect again

Choose a separate output file for imports and exports. The CLI rejects an output path that points back to the input, including through a symbolic link. An existing export at a different path can be replaced.

```sh
target/debug/jacaplan-cli export ./release-output/demo.jplan ./release-output/demo.xml
target/debug/jacaplan-cli import ./release-output/demo.xml ./release-output/reopened.jplan
target/debug/jacaplan-cli inspect ./release-output/reopened.jplan
target/debug/jacaplan-cli html ./release-output/demo.jplan ./release-output/schedule.html
target/debug/jacaplan-cli csv ./release-output/demo.jplan ./release-output/tasks.csv tasks
target/debug/jacaplan-cli usage-xlsx ./release-output/demo.jplan ./release-output/usage.xlsx
```

The XML round trip should keep the sample's recalculated finish. It can omit information on other plans. Save a native copy and check [format fidelity](../manual/src/files.md) before converting.

Schedule XML [exports purchases as linked tasks](../manual/src/planning.md#export-purchases-to-microsoft-project) by default, including lead times, fixed costs and saved costs and dates in each baseline slot. Existing commands with `--procurement-as-tasks` still work.

Use `--no-procurement-as-tasks` to omit purchases, their automatic links and their share of project baselines for one export. JacaPlan recalculates the exported task dates without purchase links.

```sh
target/debug/jacaplan-cli export workshop.jplan workshop.xml --no-procurement-as-tasks
```

| Other commands | Purpose |
| --- | --- |
| `pdf`, `calendar-pdf` | Produce an overview over a date range. Pass dates as `YYYY-MM-DD`. |
| `timeline-pdf`, `network-pdf` | Export those views. Use `--help` for network page and path options. |
| `reports`, `report-pdf` | List a plan's own reports, then render one by its exact name. |
| `inspect` on a `.jmaster`, `master-network-pdf` | Check a saved master and produce a network for the requested child project. |
| `risk` | Run risk analysis on a native plan with risk inputs. Use `--seed` for repeatability and `--json` for data output. `--save` changes the source plan. |

Run `--help` from the exact binary you built to see feature-specific commands and required arguments. If an export fails, read the full diagnostic, confirm source and destination paths, and check that the work can be represented in the selected format. Keep earlier exports until their replacements have been verified.
