# JacaPlan release notes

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
