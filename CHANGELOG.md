# JacaPlan release notes

## v0.4.4

- Start typing a resource name or #ID to see matches. Press Enter to accept the top suggestion, use the arrow keys to select another, or scroll and click a name.
- Search for resources in **Gantt**, **Task Usage**, **Task information**, **Team Planner** and the assignment dialogs. You can also search for owners in **Backlog**. Picking a suggestion keeps other assignments and amounts such as `[50%]` intact.
- Walkthrough explanations stay open until you click **Continue** or press **Enter**.
- The **Update to** button in the title bar has regular-weight text, a smaller icon and less padding. Its click target stays the same height.

## v0.4.3

- JacaPlan offers the walkthrough on first launch. Updates won’t repeat the invitation. You can start it anytime from ? → Walkthrough.
- Floating instructions sit beside the highlighted control. The demo cursor pauses for a second at each target. Use the controls in the instructions or toolbar, or click the demo to start practising.
- Finished demos shrink into a corner and repeat in close-up at normal size. Choose **Hide demo** to clear the corner or **Replay** to watch at full size.
- After each exercise, click **Continue**, press **Enter** or wait for the guide to advance. When the next lesson uses another tab, the guide highlights it and waits for you to click.
- Gantt lessons show how to edit cells with clicks. The report lesson highlights **Export PDF…** after you choose **Preview** and keeps both buttons visible.

## v0.4.2

- When a walkthrough demo ends, the guide immediately highlights the first action and outlines the matching control. You can start without an extra click.
- After adding two tasks in Gantt, practise switching to **Columns → Presaved → Entry**. The next demo keeps those columns visible while showing how to link the tasks.
- The manual has clearer screenshots and illustrated instructions for recovering an unsaved plan.

## v0.4.1

- See the running version and any available update separately in the title bar. The Updates window shows download and installation progress, offers a restart when ready, and provides a browser download for manual installation.
- In the Gantt walkthrough, click the highlighted Duration or Predecessors cell or press **F** to edit it. The demos show both options.
- The desktop manual now covers all eight planner tabs with annotated screenshots. Start at jacaplan.com for installation and follow the Help menu screenshot to open the in-app walkthrough.

## v0.4.0

- Choose ? → Walkthrough to practise in a blank project while your current plan stays open. The 31 exercises cover linking tasks, tracking a delay, assigning people, scheduling purchases and building a report.
- Watch the cursor use each control and type an example, then try it yourself. The guide highlights the current instruction and the matching control, suggests **Replay** if you get stuck and explains the result when you succeed.
- Pause a demonstration with **Space**, skip it with **Esc** or jump to any tab. **Set up** adds missing examples. Finish with a short recall check, then return to your original project with its unsaved changes intact.

## v0.3.1

- Install signed updates from the Updates window on Windows, macOS and Debian. JacaPlan shows when it is downloading and installing, then offers to restart into the new version.
- macOS and Debian use their system installers and may request administrator approval. Install v0.3.1 once using the installer when upgrading an older macOS or Debian package. Future updates can be installed from the app.

## v0.3.0

- Saved schedule risk forecasts become stale when you accept changed dates from an external predecessor.
- On Linux, JacaPlan now includes unapplied report properties in the recovery copy when it receives a termination signal. It stays open if an advanced report editor needs attention.
- Start explanations identify the purchase or external predecessor driving a task's start. Start explanations and task CSVs display dependency lag using the project's work time units.
- Gantt charts and exported PDFs display task names in Japanese, Chinese, Arabic, Hindi and Hebrew.
- Chart titles that fit in the PDF also stay visible in the desktop report preview.
- Standalone HTML exports draw dependency arrows from the correct start or finish points. Summary toggles keep keyboard focus when you collapse or expand a section.

## v0.2.0

- Install JacaPlan using Windows Setup (x86-64), a macOS package (Apple silicon or Intel), or a Debian package (AMD64 or ARM64). Portable builds remain available for all five targets.
- Open `.jplan` files from your file manager. On macOS and Debian, use a new installer to update a packaged copy.
- Export purchases to Microsoft Project as linked tasks with dependencies, lead times, fixed costs and saved baseline dates and costs. Schedule XML includes purchases by default. Clear **Export procurement items as tasks** to leave them out of a single export.
- Save tasks, resources and purchases together in each project baseline. Updating selected tasks preserves the saved purchase budget and dates.
- Track current and baseline purchase costs in usage workbooks. A shared part counts once, and the project earns its budgeted value when you receive it.
- Edit report sections in a separate properties window. Apply several changes in one undo step, or cancel to discard them.
- Snap the planner into narrower windows and move it while a dialog is open.

## v0.1.0

- JacaPlan files use format version 1.
- Schedule dependent tasks in a Gantt chart and track progress, costs and resource capacity against your plan.
- Save editable projects locally and share schedules and reports as PDF, standalone HTML or spreadsheets.
- Find Save in the File menu and project settings in the three-line menu.
- The project title stays centred as the save status changes.
- Task information opens in a separate window.
- On Linux, JacaPlan saves a recovery copy of local edits on SIGTERM.
- Click the version number to read release notes in a separate window, even when offline.
- Open **?** for build details, credits and offline licences. **Report an issue** opens the JacaPlan issue form from the title bar or its dropdown.
- Signed portable builds check public GitHub Releases at startup and daily. The version button highlights when a newer stable release is available.
- Choose Update now to verify and install a signed update. Save your work before restarting.
- Choose Remind me later to hide the notification for three days, or skip a version.
