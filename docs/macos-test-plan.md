# JacaPlan macOS test plan

[Set up a disposable run](#set-up-a-disposable-run), then follow the [10-minute smoke test](#10-minute-smoke-test). It exercises a Mac keyboard without Insert, the window controls, the pasteboard, open and save panels, Preview and unsaved work. For a release candidate, also test quitting from the macOS application menu, moving between displays, overwriting tagged files, recovering after Force Quit and submitting both kinds of print job.

This plan targets the macOS desktop build and the examples bundled with the revision under test. The native-window and printer checks below need a Mac. General schedule calculations, server business rules and file-format coverage belong in their own suites.

| Time available | What to run |
| --- | --- |
| 10 minutes after setup | S01–S08 in order. No server, printer or external display required. |
| 1–2 hours | Smoke, then the 24 P0 cases. Prepare the disposable files before testing quit and recovery. Cover the two printer states across available test Macs. |
| Release candidate | Run the [automated checks](#automated-checks), smoke and all P0 and P1 rows. Add each applicable P2 integration. Allow a half day per primary configuration plus printer and hardware setup. |

**P0** protects access to the app and the user's work. **P1** checks Mac integration. **P2** needs an additional product, service, storage device or distribution artifact. These are proposed priorities and time estimates. Mark missing equipment **Blocked** when it is part of the intended release. [Record results](#record-results) separately for each configuration.

**Jump to a test group**

- [Mac configurations](#configuration-matrix) · [Windows and displays](#windows-and-displays) · [Close, quit and child windows](#close-quit-and-native-child-windows)
- [Keyboard and trackpad](#keyboard-trackpad-and-pasteboard) · [Cross-app paste](#cross-app-paste-check) · [File panels and APFS](#file-panels-finder-and-apfs)
- [Recovery and crash reporting](#application-support-recovery-and-crash-reporting) · [Printing and Preview](#printing-with-macos-and-preview) · [VoiceOver and appearance](#appearance-accessibility-and-responsiveness)
- [Other integrations](#other-mac-integration-paths) · [Automated checks](#automated-checks) · [Run checklist](#record-results) · [Release decision](#release-decision-and-cleanup)

## Set up a disposable run

Use a standard macOS account. Start in the repository root in Terminal with zsh. With an existing build of the revision under test, skip the build command. For a source build, install native stable Rust and the Xcode Command Line Tools as described in the [build guide](../manual/src/build.md).

```sh
sw_vers
uname -m
git rev-parse --short HEAD
xcode-select -p
rustc -Vv
cargo build --locked --bin jacaplan
file target/debug/jacaplan
```

For a release build, add `--release` and change `BIN` below to `"$PWD/target/release"`. Record the executable path and architecture. On Apple silicon, check for `arm64` and a Rust host of `aarch64-apple-darwin`. If running a translated build, record it separately.

```sh
BIN="$PWD/target/debug"
APP="$BIN/jacaplan"
LAB="$(mktemp -d "$TMPDIR/JacaPlan-Mac.XXXXXX")"
QA_HOME="$LAB/Home"
DATA="$QA_HOME/Library/Application Support/JacaPlan"
PLANS="$LAB/Plans – Café"
mkdir -p "$QA_HOME" "$PLANS"
cp examples/parallel-tracks.jplan "$PLANS/Kit.jplan"
cp examples/parallel-tracks.xml "$PLANS/Kit.xml"
cp examples/orchard-pilot.jplan "$PLANS/Orchard.jplan"
printf 'Test folder  %s\nPlans  %s\nApp data  %s\n' "$LAB" "$PLANS" "$DATA"

jacaplan_mac_test() {
  env -u JACAPLAN_TITLEBAR HOME="$QA_HOME" "$APP" "$@" &
  QA_PID=$!
  printf 'Planner PID  %s\n' "$QA_PID"
}
jacaplan_mac_test "$PLANS/Kit.jplan"
```

- Keep this Terminal tab open. Verify the variables point inside the newly created test folder before changing permissions or files. In Finder or a file panel, press **⇧⌘G** and paste the printed **Plans** path. Use the actual path there, since Finder cannot expand shell variables.
- The helper changes `HOME` for the launched process and its children. This redirects [JacaPlan's own files](../src/local_data.rs) from `~/Library/Application Support/JacaPlan` to `$DATA`. macOS privacy grants, the pasteboard, displays, browser and printers still belong to your login. Use a disposable macOS account for system-setting and privacy tests.
- Use synthetic data throughout. Keep the original examples untouched. Between independent cases close the previous window, resolve its prompts and start from a fresh copy. For example, run `cp examples/parallel-tracks.jplan "$PLANS/Q01.jplan"` then `jacaplan_mac_test "$PLANS/Q01.jplan"`. Running the helper again starts another process.
- In this plan **File** and **Project menu** (three lines beside File) are inside JacaPlan. **Application menu** means the macOS menu beside the Apple logo. **⌘** is Command, **⌥** is Option, **⌃** is Control and **⇧** is Shift. Use **fn** or **Globe** with a function key if the top row controls the Mac.

## 10-minute smoke test

Use the Kit window launched during [setup](#set-up-a-disposable-run). Each row depends on the previous row. Stop at the first loss of work and keep the test folder.

| ID | Action | Pass when |
| --- | --- | --- |
| S01 | Inspect the top left, drag the project name, then open File and the Project menu. | The three Mac window controls are accessible on the left. Only the caption area drags the window. The project is **Field Kit Launch** with seven tasks and **Saved locally** in the title bar. |
| S02 | In Gantt, click the name of task 2 once. Press **⌘Return**, accept the default name with Return, then press **⌘Z**, **⇧⌘Z** and **⌘Z**. | One **New task** row appears. Task counts go 7 → 8 → 7 → 8 → 7. No Insert key is needed. |
| S03 | Select task 2 again. Press **F3**, type `2d` and press Return. Look at **Release to field** and the title bar. | The milestone moves from 15 to **16 January 2026 at 17:00**. The title bar reads **Unsaved changes**. |
| S04 | Copy `Café – Mac 42` from TextEdit. Select task 2, press **⌥Return**, paste once into the comment, then click the planner behind the task window. Choose **Save changes**, then **Close** in the task window. | A separate task window appears, the text appears once and the background click cannot change the selection. The task window can save and close. |
| S05 | Press **⇧⌘S**. Save as `Kit – Café` in the Plans folder, without typing a suffix. Press **⌘O**, cancel, then reopen the saved copy with **⌘O**. Reopen task 2 to check its comment and click **Close**. | Finder shows one `.jplan` suffix. The active copy has the comment, the two-day duration and the new finish. The original `Kit.jplan` still matches the example. |
| S06 | Two-finger scroll over the chart. Open **Network**, secondary-click a card and dismiss its menu. Minimise with yellow and restore from the Dock. | The chart responds when there is room to scroll. The card menu opens at the pointer. The same plan and view return and accept input. |
| S07 | Return to Gantt. Use **File → Export → Print Gantt view… → Export Gantt PDF…**. Open the PDF in macOS Preview and compare it with JacaPlan's preview. Close the print setup. | The PDF opens, shows the expected tasks in the chosen date window and matches the preview's orientation and page count. No job goes to a printer. |
| S08 | Rename task 2 to `Keep me`. Press Return, click the red window button and choose **Cancel**. Close again, choose **Save**, then run `jacaplan_mac_test "$PLANS/Kit – Café.jplan"`. | Cancel keeps the edited plan open. Save closes it and **Keep me** survives relaunch. No unexpected-exit warning or recovery offer appears. |

Check the original in Terminal with `cmp examples/parallel-tracks.jplan "$PLANS/Kit.jplan" && echo "Original unchanged"`. See the [reference schedule](../manual/src/first-schedule.md#check-a-known-result) for S03. If a step fails, record the last successful step and the active filename before restarting.

## Configuration matrix

Use this as a sampling plan. The release workflow builds an installer for each Mac architecture. The repository does not declare a minimum macOS version. Record the actual OS build with `sw_vers` on every host.

| Configuration | Coverage |
| --- | --- |
| Primary Mac | Native Apple silicon, built-in Retina display, laptop keyboard and trackpad, local APFS. Run the full local plan in the intended release profile. A reproducible starting point is macOS 15.6.1 (24G90), arm64. |
| Second OS or CPU | Run smoke and P0 on each additional macOS major version targeted for distribution, including the oldest intended version. Include a native Intel Mac if distributing x86_64. A Rosetta run only covers translation. |
| Desktop setup | External keyboard, mouse and a second display with different scaling. Repeat W01–W06, K02–K08, D01–D04 and A01. Repeat at least one full-screen transition on the built-in display. |
| Account and environment | Fresh app data, then the same profile after restart. Test Light and Dark, an alternate input source, and a different region or time zone in a test account. Record function-key mode, secondary-click setting and any OS shortcut conflicts. |
| Output and storage | Local APFS first. Exercise both no accepting queues and an approved CUPS test queue. Add a second queue, a synced folder or a mounted volume where the deployment uses them. |

## Windows and displays

Run W01–W05 with the integrated title bar. For W06, quit and start a new process with the following command. Restart with `jacaplan_mac_test` to restore the default.

```sh
env HOME="$QA_HOME" JACAPLAN_TITLEBAR=system "$APP" "$PLANS/Kit.jplan" &
```

| ID | Priority | Action | Pass when |
| --- | --- | --- | --- |
| W01 | P0 | Use **Project menu → Configure Project** to give a scratch plan a long name. Shrink the window to its minimum (640 × 560 logical points), tile it on each half of the screen, then expand it. Open both menus at each size. | The window fits each tile. The caption truncates within its space. Traffic lights, File and the Project menu remain separate clickable targets. The tabs stay below them. No second set of controls appears on the right. |
| W02 | P1 | Drag the caption and the blank gap beside it. Double-click the gap twice. Try starting a drag on File, a tab and a disabled control. Resize at all four corners. | Caption drags move the window. The two double-clicks maximise and restore it. Controls do not move the window. Native edge resizing works without activating the toolbar. |
| W03 | P0 | Use green to enter full screen. Reveal the macOS menu bar, open File, switch Spaces, then exit full screen and open the Project menu again. | No overlay permanently blocks the first controls. There is no stranded window or blank canvas. The left inset returns and the same task remains selected. |
| W04 | P1 | Move the planner and a Task information window between Retina and lower-density displays. Resize on each, then click a narrow cell, a column divider and a menu item. | Text redraws at the new scale. The pointer acts on the visible target. Grid rows, bars and connectors align. The child window remains interactive. |
| W05 | P1 | Put the child window on the external display. Disconnect that display, use Mission Control, then click the planner. Repeat while a save panel is open. | The active child or panel is visible or recoverable on the remaining display. No invisible modal blocks the planner. Cancel returns to the same project. |
| W06 | P1 | With `JACAPLAN_TITLEBAR=system`, repeat W01 and S04. Rename the project, switch applications and return. Relaunch with the default helper. | The fallback uses a separate standard title bar and one project caption. The window title follows the project name. Dialogs keep native frames in both modes and the default relaunch restores integration. |
| W07 | P1 | With an accepted unsaved edit, use **⌘H**, **⌘Tab**, the Dock, screen lock and unlock, then sleep and wake the Mac. Save after waking. | The same process, selection and draft return. No duplicate window, lost edit, stale modifiers or persistent blank surface. Reopening shows the edit. |

## Close, quit and native child windows

Test the red close button and application-level Quit independently. The planner handles window close requests. macOS may route **⌘Q** differently. The acceptance criterion for every normal exit is that the user can protect unsaved work. A crash recovery offer after a routine Quit is a failure.

| ID | Priority | Action | Pass when |
| --- | --- | --- | --- |
| Q01 | P0 | In a fresh copy, rename a task and accept it. Click red and choose **Discard**. Repeat with **Save** and then with **Cancel**, using a distinct name each time. | One **Save changes to this plan?** prompt appears per attempt. Discard leaves the disk copy unchanged, Save persists only the accepted change, Cancel retains the dirty window. Verify each outcome by reopening or inspecting the file. |
| Q02 | P0 | Start with an accepted unsaved edit for each route. Test **⌘Q**, application menu **Quit** and Dock **Quit** separately. Try Cancel first, then Save on a second attempt. | Each exit route protects the edit. Cancel prevents exit. Save persists the change before termination. A silent exit, crash reporter or loss of the latest edit blocks release. Record the exact route. |
| Q03 | P0 | Create an untitled plan with **⌘N**, add a task, click red, select Save and cancel the native save panel. Return to the plan and save to a new name. | Cancelling the panel leaves the task available. Only a successful save or an explicit discard can finish closing. The saved file reopens. |
| Q04 | P0 | On task 2, type `bad-unit` into Duration. Try **⌘S** and then red → Save. Correct it to `2d`. Repeat the close with the valid edit still in the cell. | Invalid input cannot overwrite the file or close the planner as saved. The user can correct it. The final saved copy contains the valid value exactly once. |
| Q05 | P1 | Try **⌘W** on the planner and then a clean child window. Record whether the system offers a Close command and which window receives it. | Where Close is supported it targets the front window and follows its unsaved-work checks. An unbound key is a usability observation. It must never silently discard an edit. |
| D01 | P0 | Open Task information with a double-click. Change the comment. Click the child window's red button, choose **Keep editing**, then close it again and choose **Discard changes**. | **Discard the task changes?** appears. Keep editing preserves the exact draft. Discard closes only the child and leaves the prior task intact. |
| D02 | P0 | Minimise a dirty task window. Try the planner's File menu, **⌘N**, **⌘S**, red close, a scroll and a Finder file drop onto the parent, one at a time. | The child returns to the front when the parent receives input. No parent action, plan switch, save, scroll or drop occurs behind it. The draft remains editable. |
| D03 | P1 | Open **Task information** and paste a short sample into the task name with ⌘V. Undo, then try secondary-click → **Paste**. Cancel the edit. | Each paste inserts one copy. Closing the separate window leaves the original task name unchanged and the planner responsive. |
| D04 | P1 | Open and close Task information ten times. Switch apps during opening and after typing. Try typing immediately after returning and close the child each time. | Exactly one intended window receives text. No first character is lost, no orphan child stays in Mission Control and focus returns to the planner after closing. |
| D05 | P0 | Edit a comment in Task information. Invoke **⌘Q**, application menu **Quit** and Dock **Quit** while the task draft is open. Test **Keep editing**, then **Save task changes** followed by the project-level **Save**. On a fresh draft, test **Discard changes** and reopen the plan. | Keep editing returns to the intact draft. Saving the task brings up the project save prompt, and reopening after Save shows the exact comment. Explicitly discarding a new draft leaves the previously saved comment intact. |

## Keyboard, trackpad and pasteboard

Use a scratch plan. Keep a cell selected with no text caret for grid commands. For text commands, first enter the editor and verify a caret is visible. Note which keys macOS intercepted, especially Spotlight, Mission Control and accessibility zoom. Keep the standard OS shortcuts enabled for the first pass.

| ID | Priority | Action | Pass when |
| --- | --- | --- | --- |
| K01 | P0 | Compare the shortcut hints in File with **⌘N**, **⌘O**, **⌘S** and **⇧⌘S**. Try **⌃S** with grid focus. On a dirty plan cancel New and Open at the unsaved prompt. | Hints use Mac Command equivalents. Each Command combination invokes exactly one matching action. Control alone does not save. Cancel preserves the active file and edit. |
| K02 | P1 | With a leaf task selected, use **F2** on its Task name cell, **F3** for Duration and **F4** for Predecessors. Repeat using **fn** as needed. Compare a slow second click in a cell with a double-click on a row. | Each delivered key edits its intended field. Esc cancels just that edit. The second click positions the caret. A fast double-click opens Task information. All fields are reachable without an Insert key. |
| K03 | P1 | Create two sibling tasks. With the second selected use **⌥→**, **⌥←**, **⌥↑**, **⌥↓**. Enter a name editor and press **⌥←** again. | Grid commands indent, outdent and reorder the intended task. The in-editor key never restructures the plan. Undo restores each accepted move. |
| K04 | P0 | Rename a task, select a few characters and press the Mac **Delete** key. Exit editing, select a disposable leaf and use **fn-Delete** (forward Delete). Cancel, then repeat and confirm. Undo. | Editing deletes text only. Forward Delete on a selected row requests confirmation. Cancel changes nothing, confirmation removes only the intended task, and **⌘Z** restores it. |
| K05 | P1 | Enable **Network → Card layout → Move cards manually**. Select a leaf, **⌘click** another, then use **⌘→**. Check the movement hint under Card layout. Close the menu, try **⌘Space** and return from Spotlight if it opens. | Both selected cards move together. The hint says **Command**. Spotlight interception is recorded separately. **⌘click** remains available and switching back cannot leave Command stuck. |
| K06 | P1 | On Orchard, use two-finger vertical, horizontal and diagonal scrolling over the Gantt grid, chart and Network. Lift fingers during inertia. Repeat with a mouse wheel and with a menu open. | Vertical row and bar alignment holds. Horizontal motion moves the intended pane where it has overflow. Inertia ends without a drag, edit or background action through a menu. |
| K07 | P1 | Pinch over the Gantt chart, then Network, then the text grid. Try Control-wheel where the OS permits. Compare with the visible zoom controls. | Delivered zoom input affects the canvas under the pointer. Zoom cannot edit dates or change another view's scale. Over the grid it does not zoom the Gantt chart. Record OS magnification separately. |
| K08 | P1 | Secondary-click a Gantt row using the trackpad, a mouse and Control-click. Choose **Add task below** on a leaf. Drag a column divider, release it, then click another cell. | The supported secondary-click paths show one context menu for the correct row. The new row is below the leaf. Only the chosen divider changes and the drag ends on release. Record any Control-click discrepancy. |
| K09 | P1 | Type `Café – 50%` with an accented dead key, then compose a word using a second input source in a comment. Commit a candidate, switch tabs, save, close and reopen. | Composition produces one committed string. Candidate confirmation does not prematurely submit the dialog. Copy back to TextEdit to distinguish missing glyphs from corrupted text. |
| K10 | P1 | In an active name editor select part of a string and use **⌘C**, **⌘X**, **⌘V**, **⌘A** and **⌘Z**. Cancel editing. Repeat **⌘C** with a rectangular grid selection. | Text shortcuts affect only editor text. The grid copy contains the selected visible cells in display order. Neither action unexpectedly undoes an earlier project edit. |

### Cross-app paste check

Use an empty plan with adjacent **Task name** and **Duration** columns, in that order. In Terminal, seed the system pasteboard with the first command. Use the second only for K12. These commands replace the clipboard contents.

```sh
printf 'Cut\t2h\r\nFit\t1d\r\n' | pbcopy
```

```sh
printf 'Change\t1h\nAlso change\tbad-unit' | pbcopy
```

| ID | Priority | Action | Pass when |
| --- | --- | --- | --- |
| K11 | P0 | With the first sample, click the first empty Task name cell, press **⌘V**, then select the resulting two-by-two block and press **⌘C**. Inspect with `pbpaste` or paste into Numbers. | Exactly two tasks appear, Cut at 2h and Fit at 1d. The trailing newline creates no blank task. The copied cells retain both row boundaries and both durations. |
| K12 | P0 | On the first populated Task name cell, paste the second sample with the grid focused. Dismiss the error. | The invalid duration is reported. Both original rows remain intact, including the first row whose replacement was valid. |
| K13 | P1 | Select both rows and both columns from K11. Press **⌘D**, undo, then press **⇧⌘Return** and undo again. | Fill Down copies both first-row values to row two. Insert adds two rows. Each Command-Z reverses the last operation as a unit. |

## File panels, Finder and APFS

Use local APFS for F01–F10. Inspect files with **Finder → Get Info** or the commands below. Save to a new path for failed-save recovery. A successful **Save as…** switches the active document to the new path.

| ID | Priority | Action | Pass when |
| --- | --- | --- | --- |
| F01 | P0 | Launch `jacaplan_mac_test` without arguments. Use **⌘O** and **⇧⌘G** to navigate to Plans. Cancel once with Esc, reopen and select Kit. Try **File → Import → Schedule XML…** on Kit.xml, then cancel its review. | The empty planner remains usable after cancellation. The Open panel offers native plans and masters. XML has its own filter and review. Cancel leaves Kit active and unchanged. |
| F02 | P0 | In a save panel enter `Review – Café 01`, then try a new name ending in `.jplan`. Try an existing disposable filename and cancel Replace. Inspect Finder with extensions visible. | The first two names each get one correct suffix. The cancelled overwrite leaves the destination bytes intact. Later **⌘S** still targets the last successful save. |
| F03 | P1 | In a new scratch folder save a name containing spaces, an apostrophe, `&` and accented text. Try a case-only change and composed versus decomposed accents. Reopen each actual Finder entry. | A path containing punctuation reopens intact. If the volume treats names as identical, replacement requires consent. If distinct, edits go only to the selected file. Record the volume's case sensitivity. |
| F04 | P1 | Open a save panel, switch to Finder and back, resize the panel, navigate to another folder, then cancel. Repeat with **Network → Print setup → Export Network PDF**. | Both the planner's parented panel and the separately opened PDF panel remain reachable. Each cancellation leaves no file and restores a usable owner window. |
| F05 | P0 | Prepare the tagged file below. Change task 2, press **⌘S** twice with a different accepted edit each time, and compare metadata after each save. | Each edit survives reopen. The content digest changes, birth time and permission bits stay stable, and the Finder tag and custom attribute survive both replacements. |
| F06 | P0 | Prepare the read-only folder below. Rename a task, try **⌘S**, dismiss the error, then **⇧⌘S** to a writable folder. Restore the folder permissions. | A failed write gives an actionable error. The original digest is unchanged. The unsaved edit remains available and the alternate copy reopens with it. |
| F07 | P0 | Start two planner processes on one fresh file using the helper twice. Accept `Window A` on task 2 in the first and `Window B` in the second. Save A, then save B to the same path. Save B under a new name. | B reports that the project changed on disk. The original contains A only. B retains its edit and the new file contains B only. No last-writer overwrite occurs. |
| F08 | P0 | While a file is open, rename it in Finder. Accept an edit and press **⌘S**. Repeat with another file moved to a different folder. | The missing original path triggers a conflict. JacaPlan cannot recreate the old file silently. The moved file is intact and the unsaved plan can be saved elsewhere. |
| F09 | P1 | Make a relative symbolic link using the command below. Open through the link **using the helper**, edit and save. Inspect both paths and compare the target's metadata. | The link remains a link, its intended target contains the edit and the target metadata survives. A Finder alias is a separate mechanism. |
| F10 | P1 | In a disposable account, try opening and saving a sample in a macOS-protected folder such as Documents. If prompted, deny on the first run and allow in a separate authorised run. | Denial causes a visible refusal or a cancelled panel. No original is damaged and the edit is recoverable. Allowed access succeeds. Record which app macOS names in the dialog. If no prompt occurs, record the existing grant and leave denial unverified. |
| F11 | P2 | On an approved iCloud Drive or network test folder, wait for a copy to download. Open, edit and save. Let a second test client change the same path, wait until the local bytes change, then retry Save with a stale edit. | Successful saves reopen after sync. A visible newer local revision triggers conflict protection. Record any provider-created conflict copy separately. Never infer cross-device locking from the local save lock. |
| F12 | P2 | Use a disposable disk image or test share. Try an overwrite with insufficient space on that volume, or after that share becomes unavailable. Reconnect and inspect the original and a local Save As copy. | Before replacement the old file remains complete. If the app says the file was saved but folder sync failed, verify the actual contents before retrying. No partial document, false success or unrecoverable hang. |

### File evidence for F05, F06 and F09

For F05, prepare a fresh file and add a coloured tag in Finder after running this block.

```sh
TAGGED="$PLANS/Tagged.jplan"
cp examples/parallel-tracks.jplan "$TAGGED"
chmod 640 "$TAGGED"
xattr -w org.jacaplan.qa retained "$TAGGED"
```

Take the first reading, then launch the planner. The delay makes a reset of the creation time visible at one-second precision.

```sh
jacaplan_mac_metadata() {
  stat -f 'birth=%B modified=%m mode=%Sp' "$1"
  xattr -p org.jacaplan.qa "$1"
  ls -le@ "$1"
  shasum -a 256 "$1"
}
jacaplan_mac_metadata "$TAGGED"
sleep 2
jacaplan_mac_test "$TAGGED"
```

After each save, run `jacaplan_mac_metadata "$TAGGED"` again. Refresh Finder's Get Info window to check the tag.

For F06 make only the new directory read-only. Making just the file read-only can still allow a rename in its writable parent. Run the restore command even after a failure.

```sh
mkdir "$PLANS/Locked"
cp examples/parallel-tracks.jplan "$PLANS/Locked/Read.jplan"
chmod 500 "$PLANS/Locked"
jacaplan_mac_test "$PLANS/Locked/Read.jplan"
```

```sh
cmp examples/parallel-tracks.jplan "$PLANS/Locked/Read.jplan" && echo "Original unchanged"
chmod 700 "$PLANS/Locked"
```

For F09, close the direct editor from F05 first.

```sh
ln -s Tagged.jplan "$PLANS/Link.jplan"
jacaplan_mac_test "$PLANS/Link.jplan"
```

After saving through the link, run both checks.

```sh
readlink "$PLANS/Link.jplan"
jacaplan_mac_metadata "$TAGGED"
```

After ordinary saves and handled errors, inspect `find "$PLANS" -name '.jacaplan-*.tmp' -print`. Expect no abandoned staging files. Hidden `.*.jacaplan.lock` files can remain after a normal save. Their presence alone does not indicate a held lock. The [save implementation](../crates/formats/src/atomic.rs) preserves permission bits and copies supported extended attributes on macOS. Check effective access separately on managed volumes with ACLs. Treat any widened access to private content as a defect.

## Application Support, recovery and crash reporting

Use the launch helper throughout. With normal launches, the equivalent location is **Finder → Go → Go to Folder… → `~/Library/Application Support/JacaPlan`**. Never empty that directory to reset a test. Inspect only the synthetic profile. The [visit history](../manual/src/files.md) and recovery copies contain project data.

| ID | Priority | Action | Pass when |
| --- | --- | --- | --- |
| R01 | P1 | Choose **Project menu → Theme → Harbour**. Reorder a Gantt column and change a Procurement column selection. Quit normally and reopen a different copy. Inspect `$DATA`. | The selected theme and local table preferences return. Look for `theme`, `table-columns.json`, `gantt-layout.json` or `procurement-columns.json` as applicable. A settings change alone leaves the saved project bytes unchanged. |
| R02 | P1 | Open a fresh path five times, closing between visits. After each open rename task 2 to a unique value, e.g. `Visit 1` through `Visit 5`, and save. Check **File → Changes since my last visits…** before closing each time. | The command is disabled on the first visit. By the fifth it shows three periods, newest first, with the latest comparison ending at the current edit. The history directory for that path holds four opening snapshots. A Finder copy at a new path starts fresh. |
| R03 | P0 | On a fresh named copy, accept `RECOVER-42` as a task name and leave it unsaved. Verify the checkpoint as described below. Open a second process with no plan and check **File → Recover unsaved plan…**. Close the second process normally. | Only the first process owns the live checkpoint. The second cannot adopt or delete it. The original file still matches the example. |
| R04 | P0 | Perform the controlled Force Quit below. Dismiss the crash report after inspecting it, relaunch, choose **Keep for later**, then **File → Recover unsaved plan… → Recover**. Save as `Recovered.jplan`. | Recovery opens an unsaved copy with **RECOVER-42** and asks for a destination. The recovered file reopens with the edit. The last deliberate save is unchanged. A normal relaunch does not offer the saved recovery again. |
| R05 | P1 | Repeat the interruption with a new untitled plan and a unique committed name. Choose Delete on its recovery, Cancel, then confirm **Delete recovery copy** for that test copy only. | The untitled plan is recoverable. Cancel retains it. Confirmation removes just that checkpoint. Existing saved plans and other recovery copies survive. |
| R06 | P1 | In the separate reporter after R04 or R05, switch applications, return, choose **Copy log** and inspect in TextEdit. Try **Remind me next time**, relaunch, then **Discard crash log**. | The reporter becomes reachable and relinquishes its topmost position after activation. The log identifies macOS, architecture and session time. A forced exit need not have a Rust backtrace. Keeping and discarding the log do not remove the recovery copy. No report is sent automatically. |
| R07 | P0 | On separate copies, verify a committed edit has produced a checkpoint, then use normal Save on one and red → Discard on the other. Relaunch after each. | Neither resolved session reappears as a recoverable plan. Save retains the new value on disk. Discard retains the old one. No crash reporter appears. |
| R08 | P1 | In the test profile inspect `theme`, any new `visits` snapshots, `recovery` and `crashes` with `ls -le@` and `stat`. Repeat the launch with another fresh test home. | New theme and visit files grant no group or other permission bits. Record the actual permissions and effective accessibility of recovery and crash data separately. No project history, preferences or private contents cross into the other home. |
| R09 | P1 | In a fresh test profile create an empty `$DATA/recovery` directory and set its mode to `500`. Launch the planner, accept an edit and check the status. Restore the directory to `700` and leave the app active for at least five seconds. | A failure to update crash recovery is visible. The app stays editable. A later retry writes the current checkpoint and a deliberate save still works. |

### Controlled Force Quit for R03–R06

1. Run `cp examples/parallel-tracks.jplan "$PLANS/R03.jplan"`, then `jacaplan_mac_test "$PLANS/R03.jplan"`. Save the process ID with `RECOVERY_PID=$QA_PID` **before** starting any second window. Enter and commit the marker from R03.
2. Wait at least three seconds after the last accepted edit. The [recovery code](../src/recovery.rs) spaces checkpoints by two seconds. Verify the marker on disk with the commands below. A live text caret or unsubmitted Task information draft is outside this guarantee. The immediate shutdown checkpoint in the source is Linux-only.
3. In Activity Monitor, match the saved PID and the scratch filename to the process shown below. Force Quit **only that test planner**, leaving the separate `--watch-crash` process alone. If the identity or checkpoint is unclear, stop this case. Never terminate every process named JacaPlan.
4. Check R06 while the reporter is available. Use `jacaplan_mac_test` without arguments for recovery. Compare the source using `cmp examples/parallel-tracks.jplan "$PLANS/R03.jplan"`. A zero exit status means the original survived byte for byte.

```sh
ps -p "$RECOVERY_PID" -o pid=,command=
find "$DATA/recovery" -name checkpoint.json -exec grep -l -F 'RECOVER-42' {} +
find "$DATA/visits" -name '*.jplan' -exec stat -f '%Sp %N' {} +
```

## Printing with macOS and Preview

JacaPlan presents its own [printer dialog](../src/system_print/macos.rs). It lists accepting CUPS queues with `lpstat` and hands a temporary PDF to `lp`. Expect the app's printer picker. Use the export buttons for PDF files. **Only submit jobs to an approved test queue.** A success message confirms submission. Use the queue record or captured output to verify the job itself.

- In **Gantt**, open **File → Export → Print Gantt view…**. With the seven-row Kit sample, set **From** to `2026-01-09`, **Through** to `2026-01-16`, **Pages across** to 4, A4 landscape, Footer on and Page range empty. Verify four pages before testing subsets. **Print Gantt…** opens the second dialog.
- In **Network**, open **Print setup**, choose Letter portrait, **Show page guides** and **Separate page** for the legend. Use **Export Network PDF** for the comparison, then **Print Network…**. Compare the job against the exported PDF, including the extra legend page.
- In Terminal use `LC_ALL=C /usr/bin/lpstat -a -d` to compare accepting queues and the default. Look at Print Center or use `/usr/bin/lpstat -W not-completed -o` for pending jobs. Keep only the synthetic job details. A fast job may have finished before the second check.

| ID | Priority | Action | Pass when |
| --- | --- | --- | --- |
| P01 | P1 | Export both prepared PDFs, open in Preview, check thumbnails and paper size, enter **200%** in Preview’s **Scale** field and inspect page boundaries. If the field is hidden, use **View → Customise Toolbar…** to add it. | Gantt has four ordered pages with matching headers and footers. Network labels, links and the separate legend are legible. Page size and orientation follow the selected setup. No duplicate, clipped or blank page. |
| P02 | P0 | On a Mac with no accepting queue, invoke both Print commands. Dismiss each error and retry PDF export. | There is a clear printer-availability or discovery error, no print success message and no crash. Both PDF exports still work. If this host has queues, perform this case on a separate clean host. |
| P03 | P1 | Compare each dialog with `lpstat` on a machine with multiple queues. Include a non-accepting queue and, where possible, an unavailable default. | Only accepting queues appear, sorted without duplicates. The accepting default is preselected, otherwise the first accepting queue. The picker has focus. Headings distinguish **Print Gantt** from **Print Network diagram**. |
| P04 | P0 | With an accepting queue, open each dialog. Change copies and, if available, the printer, then Cancel. Reopen and press Esc. Check Print Center before and after. | No job is submitted until explicit confirmation. Dismissal returns to the appropriate setup or diagram without printing, changing the plan or leaving the planner blocked. |
| P05 | P1 | In Gantt setup try `4-2`, `0`, `5` and a reversed date range. Restore valid values. In the printer dialog try 0 and 100 copies, out-of-bounds page numbers and From 3 through 2. Cancel without printing. | Invalid setup disables output with a useful error. Printer copies stay within 1–99 and page values within the document. A reversed range shows an error and prevents Print. |
| P06 | P1 | In Gantt setup choose pages `2-3`. Export and check the two-page PDF. Open Print Gantt, select page 2 through 2 of that document, choose one copy and submit once. | The second dialog has **two** pages. One job titled **Field Kit Launch · Gantt** contains only original page **3 of 4**. The A4 landscape output matches the second exported sheet. |
| P07 | P1 | Submit a Network diagram to the test queue with two copies, Letter portrait and All pages. Compare the captured pages with the Network PDF. | One job titled **Field Kit Launch · Network diagram** requests two copies. All pages, including the separate legend, appear in order for each copy. Check that the driver has not rotated or doubled the layout. |
| P08 | P1 | On a capture queue repeat with A4 portrait and Letter landscape. Inspect the captured job options, including a contiguous range. | Media is A4 or Letter as selected. Portrait uses orientation 3, landscape 4. Each job requests fit-to-page, one page per sheet and only the selected range. |
| P09 | P1 | With a test queue that can reject jobs, have it reject a submission after discovery. Try from each view, then cancel. Check the queue before any retry. | Rejection leaves a useful error and a way to cancel or retry. No success message or duplicate job. Record a Gantt error labelled “Network diagram” as incorrect context. An accepted but paused job is a different condition. |
| P10 | P1 | Before and after successful and rejected submissions, inspect `find "$TMPDIR" -maxdepth 1 -name 'jacaplan-*.pdf' -print`. Check that the user's exported comparison PDFs remain. | The app's transient PDF is gone after the command returns. Explicitly exported files are intact. Treat files that predated this run separately. |

## Appearance, accessibility and responsiveness

| ID | Priority | Action | Pass when |
| --- | --- | --- | --- |
| A01 | P1 | Select **Project menu → Theme → Match system**. Toggle Light and Dark in System Settings while the planner is open. Inspect the planner, Task information, menus, text selections and disabled controls. Repeat with **Jacaranda Light** pinned. | Match system follows the Mac without reopening the plan. The explicit choice stays fixed across appearance changes and restart. Text, focus outlines and the left window controls remain visible. |
| A02 | P1 | Select **High contrast (accessibility)**. At the smallest planner size use Tab and Shift-Tab to reach the Project menu, Space to open it and Esc to close. Use the keyboard to open and cancel a file panel. | Focus is visible, follows a repeatable order and returns to a reachable control. Larger text does not hide essential actions or trap focus. |
| A03 | P1 | Enable VoiceOver before launch, then repeat by enabling it after launch. Navigate File, the Project menu, a selected task and Task information. Start and cancel a cell edit quickly three times. | VoiceOver identifies the Project menu as a button, conveys its expanded state and follows the active editor. Focus never points at a vanished editor. Record any unlabeled or unreachable action and the exact speech. |
| A04 | P1 | With VoiceOver running, enter an invalid duration, dismiss the error, open Task information and return. With a queue available, navigate the printer, copies and page controls, then cancel. | The error and interactive fields can be found by name. Focus stays with the frontmost window or modal. Opening and closing controls causes no accessibility crash or permanent silence. |
| A05 | P1 | On two Mac region settings, open the same Kit file. In Configure Project choose day/month/year and 12-hour time. Compare task 3 and the milestone. Repeat after changing the account time zone and relaunching. | The project settings govern schedule display. The unchanged Kit shows task 3 starting **13/01/2026 at 8:00 AM** and release **15/01/2026 at 5:00 PM**. Visit times can follow local time. No schedule date shifts by a day. |
| A06 | P1 | In Activity Monitor record planner memory and idle CPU after opening Orchard. Perform 20 cycles of switching views, opening and closing Task information, and opening and cancelling the PDF panel. Minimise for a minute, restore and compare after another idle minute. | No persistent beachball, runaway idle CPU, accumulating helper processes or steadily rising memory across repeated batches. Record before/after readings and time to first usable frame against the same Mac's previous build. |
| A07 | P1 | Close normally after A06. Inspect Activity Monitor for the planner PID and its `--watch-crash` helper. Launch again from Terminal with the Mac offline. | The editor and its watcher exit without leaving an unexpected reporter. The already-built local planner opens, edits and saves the scratch file without a network connection. |

## Other Mac integration paths

Run X01 and X02 as part of local desktop coverage. X03–X05 require the named dependencies. Keep session descriptors and credentials out of evidence.

| ID | Priority | Action | Pass when |
| --- | --- | --- | --- |
| X01 | P1 | In **File → Master project…** rename the master, use **Link project…** to select a disposable child under Plans and try the red close button. Use **Save master** to save a `.jmaster`. Reopen, narrow the window and try **⌘S** after another name change. | The title bar still clears the traffic lights. Closing with master edits requires saving or reverting. The narrow Master menu and Save master stay accessible. The native panel produces a master that reopens with the correct child. |
| X02 | P1 | Set the planner theme to Harbour. Close the planner and reopen it with the same profile. | The planner opens in Harbour and keeps the standard Mac window controls. |
| X03 | P2 | With a synthetic MPP, launch once without `JACAPLAN_MPXJ_HOME`, then with it set to an extracted MPXJ directory containing `mpxj.jar` and `lib/` and with Java on PATH. Use a path with spaces. Follow the [MPP fixture instructions](../manual/src/files.md#read-only-mpp-import). | The unconfigured Mac explains the missing setting. With Java and MPXJ the reviewed copy opens and can be saved as a separate native file. Compare the source SHA-256 before and after. No automatic Windows installer is expected. |
| X04 | P2 | Follow the [desktop MCP setup](../manual/src/mcp.md#work-in-a-desktop-window) with `--mcp-gui-session`, a private unused absolute session path and a Kit copy. With Gantt focused, use `queue_live_inputs` and the sample below. Undo, then try the same key with `control` replacing `command`. | The title includes **MCP enabled**. Command-Return opens one new task editor. Control-Return cannot add a task by that shortcut. Physical Esc interrupts a pending queue. Normal close removes the session descriptor. |
| X05 | P2 | Only with an actual distribution build, use a clean Mac account to download the authorised artifact through the normal channel, install and launch from Finder, then Dock. Double-click a scratch `.jplan` with the app closed. Make an unsaved edit, then double-click a second plan. | Gatekeeper permits the intended distribution without bypasses. The installed app shows its intended identity and opens the intended document without losing unsaved work. Record any signing or trust error verbatim. Mark N/A for a Cargo-only build. |

For X04, submit this single command, check the visible result and finish the name editor before Undo. For the interruption check queue several harmless arrow keys at a slow playback speed, press physical Esc and compare the delivered count before and after stopping.

```json
{"commands":[{"type":"key","key":"Enter","modifiers":{"command":true}}]}
```

## Automated checks

Run these from the repository root with the native toolchain. Each command must run matching tests and finish successfully. Investigate a zero count in case a filter has gone stale. Preserve the output with the run record.

```sh
cargo test --locked -p jacaplan --bin jacaplan -- \
  mac_command_return titlebar_ project_menu_keeps popup::tests \
  main_window_click_raises task_information_uses_a_separate_viewport \
  system_print::macos::tests accessibility::tests recovery::tests \
  access_history::tests crash_report::tests desktop_save_preserves_edits \
  desktop_follows_system_theme file_menu_keeps_local_planning_without_server_controls \
  gantt_print_setup control_wheel_zooms network_ctrl_click_group_drag \
  physical_escape_interrupts
cargo test --locked -p jacaplan-formats --lib -- atomic::tests
```

| Source | What the focused tests cover | What still requires a Mac session |
| --- | --- | --- |
| [Title bar](../src/titlebar.rs), [desktop tests](../src/tests/desktop.rs), [popups](../src/popup.rs) | Toolbar layout, simulated focus routing and window descriptions | Actual traffic lights, activation order, fullscreen Spaces, Dock Quit and accessory displays |
| [Keyboard tests](../src/tests/gantt.rs), [Network](../src/network.rs), [live input](../src/live_desktop.rs) | Mac-style Return shortcut, selection, zoom and playback cancellation | Physical key mapping, OS interception, input methods and gesture delivery |
| [Atomic replacement](../crates/formats/src/atomic.rs), [visits](../src/access_history.rs), [reporter](../src/crash_report.rs) | Interrupted staged writes, symlinks, snapshots, checkpoint timing and reporter logic | APFS birth dates and tags, privacy prompts, real process termination and file-provider failures |
| [Mac printing](../src/system_print/macos.rs), [Gantt](../src/gantt_print.rs), [Network setup](../src/network/print.rs) | Simulated queue discovery, job options, cancellation and preview setup | System queues, actual submitted pages, printer rejection and temporary-file cleanup |
| [Accessibility](../src/accessibility.rs) | Accessibility tree consistency and keyboard menu access | VoiceOver speech, native focus and macOS appearance changes |

For release builds also run the [workspace contributor checks](../manual/src/build.md#contributor-checks) on macOS. Capture ignored tests separately. Hardware or service coverage cannot be inferred from a green unit-test run.

## Record results

Create a blank Markdown checklist from this plan for **each** Mac and build. Run this in the same Terminal tab as setup. It writes a unique file in the disposable folder. Move completed records and redacted evidence to the team's approved location before removing the folder.

```sh
RUN_LOG="$(mktemp "$LAB/run.XXXXXX")"
awk -F ' *[|] *' '
  BEGIN {
    print "# JacaPlan macOS run record\n"
    print "- Tester and date"
    print "- Mac, macOS build and displays"
    print "- Revision, profile and architecture"
    print "- Automated checks"
    print "- Release decision and open issues"
    print "\nUse Pass, Fail, Blocked or N/A. Explain any gaps."
  }
  /^## / { section = $0 }
  $2 ~ /^[A-Z][0-9][0-9]$/ {
    if (section != last) {
      print "\n" section "\n"
      print "| Case | Priority | Pass when | Result | Evidence or issue |"
      print "| --- | --- | --- | --- | --- |"
      last = section
    }
    priority = ($2 ~ /^S/ ? "Smoke" : $3)
    expected = ($2 ~ /^S/ ? $4 : $5)
    print "| " $2 " | " priority " | " expected " | Not run | |"
  }
' docs/macos-test-plan.md > "$RUN_LOG"
mv "$RUN_LOG" "$RUN_LOG.md"
printf 'Checklist  %s.md\n' "$RUN_LOG"
```

Add the following details to the checklist. For cases with multiple exit routes, display types or printer states, record one result per variant.

```text
Tester / date / time zone
Commit / local changes / build profile / binary architecture / Rust version
Mac model / chip / macOS version and build / native or translated
Displays and scaling / keyboard and input source / pointing device
Title bar mode / theme / VoiceOver state / region
Test volume type / privacy grant / accepting test queues
Case ID and variant / starting file / exact keys or gestures
Expected result / observed result / reproduction count / severity
Evidence or issue link / fixed build / retest outcome
```

**Pass** requires the stated result. **Fail** needs the actual behaviour and reproduction steps. **Blocked** identifies a missing prerequisite. **N/A** needs a reason specific to the distribution. Keep unattempted cases as **Not run**.

### Release decision and cleanup

- **Stop and preserve evidence** for silent data loss, corruption, access to another user's private data, unintended printing, or an inescapable modal. Use a screenshot or recording, the exact quit or save route, and before/after hashes. For a hang take an Activity Monitor process sample if available. Follow [contribution guidance](../CONTRIBUTING.md) and the [private security reporting process](../SECURITY.md).
- **Proposed release criteria** require passing automated checks, smoke and every P0 case on the target configurations, with both printer states covered across the test Macs. Resolve any loss of work, security issue, reproducible crash or blocked essential workflow. Record a decision, owner and workaround for each remaining P1 failure or gap. Require applicable P2 checks for any advertised integration. A blocked required check stays open.
- **Retest** a fix on the failing Mac with the original fixture and exact input sequence. Repeat smoke and the related group, including the other title bar mode for window bugs or both views for printing bugs. Record the new revision and outcome.
- **Clean up** by closing only the test processes, confirming no unexpected print jobs remain, restoring changed macOS settings and folder permissions, and archiving sanitised results. Remove only this run's printed test folder and any separately created test copies. Keep real Application Support data and printer configurations intact.
