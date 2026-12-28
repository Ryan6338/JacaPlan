# Files, export and recovery

| Format | Intended use |
| --- | --- |
| `.jplan` | Native editable project with its supported schedule and project data. |
| `.jmaster` | Master project and references to child plans or pools. |
| `.jtemplate` | Reusable project template. |
| `.pcreport` | Editable report layout. |
| `.jmap` | Saved spreadsheet column mapping. |
| Schedule XML (`.xml`) | Schedule interchange with supported fields. Read the import or export review. |
| PDF | A fixed report, a schedule printout or a chart for others to read. |
| Standalone HTML | An interactive schedule view for a browser. The exported file itself contains schedule data. |
| Workbook (`.xlsx`) and CSV | Inspect or exchange table data. Spreadsheet mapping imports chosen columns into a plan. |

JacaPlan’s native files use format version 1. If the app reports a missing or incompatible version, keep the original and use a compatible copy of JacaPlan to open it. Schedule XML, MPP and spreadsheets use their own formats.

Keep `.jplan` as the editable source. Rich comments and images, recovery records, specialised engineering fields, risk results, and some linked data do not round-trip through XML. Some unsupported fields block conversion and other omissions require confirmation in the desktop review. Check the reopened copy, dependencies, working calendars and baselines after any exchange.

Schedule XML includes purchases as linked tasks by default, with lead times, fixed costs and saved purchase costs and dates in each matching baseline slot. Clear **Export procurement items as tasks** in the review to omit purchases from that export. See [Export purchases to Microsoft Project](planning.md#export-purchases-to-microsoft-project) for how assemblies, receipts and cost totals transfer.

For a schedule in an unsupported binary format, create a Schedule XML copy in its authoring tool before importing.

The [Field Kit Launch Schedule XML](samples/parallel-tracks.xml) is a small interchange sample. Import a copy, then use **File → Export** to try another format. Check HTML and PDF contents before sending them to others.

If the app offers to restore a recovery copy after an interruption, read it and save it under a new name before replacing your last deliberate save. A recovery copy can include work more recent than the saved file. Save explicit backups of masters with their children.

### Review changes since your last visits

Each time you open a `.jplan` file, JacaPlan keeps a local copy of the project as it was when you opened it. It keeps your last three visits plus the current one for each file path.

Choose **File → Changes since my last visits…** to see a timeline with one period per visit:

- **visit 3 → now**: everything that changed since you last opened the project, including edits made in this session. This period is listed first and is expanded.
- **visit 2 → visit 3** and **visit 1 → visit 2**: what changed between your earlier visits.

Each period header counts the task and resource records that were added, removed or changed. Expand a period to see each record and, for changed records, each field with its old and new value. The comparison includes task deadlines and date constraints. If the files differ but none of the compared fields changed, the summary says “changes outside the compared fields”. The comparison uses the same rules as **File → Compare saved projects…**.

The command is unavailable the first time you open a project, because there is no earlier visit to compare with. Opening a project counts as a visit even when nothing changed. Copies are stored in the `visits` folder of the JacaPlan local data folder (`~/.local/state/JacaPlan` on Linux, `~/Library/Application Support/JacaPlan` on macOS, `%LOCALAPPDATA%\JacaPlan` on Windows). They remain on disk after signing out. Anyone with access to that folder can read the copies. Delete that folder to clear the history. Moving or renaming a file starts a new history for it.

### Read-only MPP import

Choose **File → Import → MPP (read-only)…**, review the converted schedule, and save it as a new JacaPlan plan. The original MPP stays intact. Check the important dates, links and fields in the imported copy.

MPP import requires Java. On Windows, JacaPlan downloads the import component on first use and keeps a copy for later imports. On macOS or Linux, use **File → Import → Schedule XML…** with an XML copy from Microsoft Project, or follow the [MPP import setup](https://github.com/Ryan6338/JacaPlan/blob/main/docs/build.md#set-up-mpp-import).
