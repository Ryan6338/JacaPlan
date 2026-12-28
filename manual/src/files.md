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

<figure class="app-figure">
  <a href="images/files/export.png">
    <img src="images/files/export.png" width="599" height="348" alt="The File → Export submenu lists spreadsheet, timephased workbook, Print Gantt view, Schedule XML, Report and Project template.">
    <span>View full size</span>
  </a>
  <figcaption>
    <ul>
      <li><b>A</b><span><strong>File → Export</strong> Open the list of formats for the current plan.</span></li>
      <li><b>B</b><span><strong>Share or inspect</strong> Choose a spreadsheet, a timephased workbook or a print preview.</span></li>
      <li><b>C</b><span><strong>Exchange or reuse</strong> Choose Schedule XML, Report or Project template as needed.</span></li>
    </ul>
  </figcaption>
</figure>

## Edit a plan in the browser

Open the JacaPlan web editor or launch the standalone `JacaPlan.html` file in a desktop browser. The editor keeps your work in the current tab. Project files stay on your device.

1. Choose **Open…** or drop one `.jplan` file onto the editor. The file size limit is 64 MiB. To practise, choose **File → Open example plan**.
2. Edit the task grid or drag a Gantt bar. Try changing the duration of **Task A · Bench setup** to `2d` in the example. **Release to field** moves to 16 January.
3. Choose **Save a copy** or press **Ctrl+S** (**⌘S** on macOS) to download a new `.jplan`. Use **File → Save as…** to choose another name.
4. Check your browser downloads before closing the tab. Open the downloaded copy to continue in the browser or in JacaPlan on the desktop.

The original file stays unchanged. A browser may rename or cancel a download. This edition has no autosave or recovery journal. Use the desktop app for linked master projects, file conversion, printing, report exports and schedule risk simulations.

## Share a schedule in a browser

Choose **File → Export → Report…**, select **Interactive read-only view (HTML)** and choose **Export…**. Send the resulting file to people who need to review the schedule. They can open it in a browser without installing JacaPlan or connecting to the internet.

<figure class="app-figure">
  <a href="images/files/html-export.png">
    <img src="images/files/html-export.png" width="599" height="337" alt="JacaPlan’s Export report dialog with Interactive read-only view selected and the Export button visible.">
    <span>View full size</span>
  </a>
  <figcaption>
    <ul>
      <li><b>A</b><span><strong>Interactive read-only view (HTML)</strong> Choose the browser format in the Export report dialog.</span></li>
      <li><b>B</b><span><strong>Export…</strong> Save the single HTML file to share.</span></li>
    </ul>
  </figcaption>
</figure>

The exported view has a task table and a Gantt chart. Readers can search tasks and resources, switch to a critical-path view, expand or collapse groups, change the chart scale and select a task to see its details. Each export is a snapshot of the plan at the time it was saved. Review the exported data before sharing the file.

<figure class="app-figure">
  <a href="images/files/html-viewer.png">
    <img src="images/files/html-viewer.png" width="1109" height="396" alt="Field Kit Launch in the exported HTML viewer, showing the task table, Gantt chart and viewing controls.">
    <span>View full size</span>
  </a>
  <figcaption>
    <ul>
      <li><b>A</b><span><strong>Find tasks and resources</strong> Narrow the list by text or show the critical path.</span></li>
      <li><b>B</b><span><strong>Show or hide subtasks</strong> Use Expand all or Collapse all to change the amount of detail.</span></li>
      <li><b>C</b><span><strong>Chart scale</strong> Switch among days, weeks and months.</span></li>
    </ul>
  </figcaption>
</figure>

## Recover an unsaved plan

After an interruption, JacaPlan may offer a recovery copy when it opens. You can also find copies under **File → Recover unsaved plan…**. Check the file name and timestamp to choose a draft. **Recover** opens it as an unsaved plan. Review the recovered work and use **File → Save** to give it a new name.

<figure class="app-figure">
  <a href="images/files/recover-plan.png">
    <img src="images/files/recover-plan.png" width="711" height="282" alt="The Recover an unsaved plan dialog offers a Field Kit Draft with a timestamp and the Recover and Keep for later buttons.">
    <span>View full size</span>
  </a>
  <figcaption>
    <ul>
      <li><b>A</b><span><strong>Recover</strong> Open the draft as an unsaved copy.</span></li>
      <li><b>B</b><span><strong>Recovery details</strong> Use the file name and timestamp to identify the copy.</span></li>
      <li><b>C</b><span><strong>Keep for later</strong> Close the dialog and return to the recovery copy when ready.</span></li>
    </ul>
  </figcaption>
</figure>

Back up a master project together with its child plans.

## Review changes since your last visits

Each time you open a `.jplan` file, JacaPlan keeps a local copy of the project as it was when you opened it. It keeps your last three visits plus the current one for each file path.

Choose **File → Changes since my last visits…**. The newest period ends in **now** and includes any changes you made in this session. Open an earlier period to see what changed between its two visit timestamps.

Each period counts tasks and resources that were added, removed or changed. For a changed record, the fields list the previous value first and the current value after the arrow. In the example, doubling the duration of Bench setup moves the release milestone from 15 January to 16 January. The comparison includes task deadlines and date constraints.

<figure class="app-figure app-figure--side">
  <a href="images/files/visit-history.png">
    <img src="images/files/visit-history.png" width="660" height="619" alt="Expanded visit history showing a duration change for Bench setup and later dates for Validate kit and Release to field.">
    <span>View full size</span>
  </a>
  <figcaption>
    <ul>
      <li><b>A</b><span><strong>Latest visit</strong> The top entry counts changes through the current session.</span></li>
      <li><b>B</b><span><strong>What changed</strong> Bench setup grew from 480 to 960 working minutes.</span></li>
      <li><b>C</b><span><strong>Downstream dates</strong> The release milestone moved to 16 January.</span></li>
    </ul>
  </figcaption>
</figure>

If the files differ but none of the compared fields changed, the summary says “changes outside the compared fields”. **File → Compare saved projects…** uses the same comparison rules.

The command is unavailable the first time you open a project, because there is no earlier visit to compare with. Opening a project counts as a visit even when nothing changed. Copies are stored in the `visits` folder of the JacaPlan local data folder (`~/.local/state/JacaPlan` on Linux, `~/Library/Application Support/JacaPlan` on macOS, `%LOCALAPPDATA%\JacaPlan` on Windows). They remain on disk after signing out. Anyone with access to that folder can read the copies. Delete that folder to clear the history. Moving or renaming a file starts a new history for it.

## Read-only MPP import

Choose **File → Import → MPP (read-only)…**, review the converted schedule, and save it as a new JacaPlan plan. The original MPP stays intact. Check the important dates, links and fields in the imported copy.

MPP import requires Java. On Windows, JacaPlan downloads the import component on first use and keeps a copy for later imports. On macOS or Linux, use **File → Import → Schedule XML…** with an XML copy from Microsoft Project.
