# Create your first schedule

## Practise in the planner

Choose **? → Walkthrough** in the title bar. A blank practice plan opens with instructions above the planning tabs. Your current project, including unsaved work, stays open in the background.

Each new exercise starts with a short demonstration. Follow the cursor as it highlights controls, types into fields and shows the result. When a step has several actions, the guide highlights the matching words as each action happens, both during the demo and when you try it yourself. When the demo ends, your practice plan returns to its previous state.

**Your turn** pulses until you click anywhere. You can click straight into the field to start. A pulsing outline then follows each field, button or menu item as you complete the actions. A key beside the outline shows when to press **Tab**, **Enter** or a shortcut. If you get stuck, the guide highlights **Replay**. When the guide marks the exercise **Done**, **Next step** pulses until you advance or undo the exercise.

Start in **Gantt**. Click **New task name**, type `Prepare kit` and press **Enter**. Choose **Next step** to add a second task and link it to the first. As you work, the guide checks the plan and explains the result. After setting a baseline, change the first duration to `2d` and compare the handover date with the original.

- **Pause** and **Resume** let you study a field or menu at your own pace. You can also press **Space**. The demo waits while you switch windows.
- **Skip demo** or **Esc** lets you start immediately. **Replay** shows the action again. Watching a demo keeps your undo and redo history intact.
- Use **Undo** or **Ctrl+Z** (**Command+Z** on macOS) to reverse your own plan edits. During a cell edit, **Esc** cancels the edit.
- **Next step** and **Back** move through the instructions and keep your practice edits. You can skip a step or select a tab directly. If an exercise needs earlier examples, **Set up** supplies them in the practice plan.
- **Hide guide** gives the planner more room. **Show guide** brings back the instructions. On the final step, try recalling the three planning actions before choosing **Show answer**.
- **Finish** or **Exit walkthrough** discards the practice plan and returns to your project. Start the walkthrough again for a fresh plan. To keep a schedule, follow the steps below in your own project.

| Tab | What you’ll practise |
| --- | --- |
| Gantt | Add tasks, link a milestone, set a baseline and see how a delay changes the finish. |
| Network | Follow arrows, label dependencies and arrange task cards. |
| Backlog | Capture an idea, estimate the remaining effort and update its status. |
| Timeline | Present milestones and add the tasks that lead to delivery. |
| Calendar | Find the project week and show durations on task bars. |
| Resources | Add a person in Resource sheet, assign work in Task Usage and compare bookings in Resource usage, Resource graph and Team Planner. |
| Procurement | Enter a quantity and unit price, then link delivery of the purchase to a task. |
| Reports | Create a project overview, edit a section and preview the report. |

## Build a small plan

1. Start JacaPlan and choose **File → New plan**. In the Gantt grid, press **Insert**, type `Prepare kit` and press **Enter**. A new task starts at one working day.
2. Press **Insert**, type `Check kit` and press **Enter**. Read the task IDs in the first column.
3. Select **Check kit**, press **F4**, enter the ID of **Prepare kit** and press **Enter**. A plain ID creates a finish-to-start link. Press **Insert**, type `Kit ready` and press **Enter**. Select that row, press **F3**, enter `0d` and press **Enter** to make it a milestone. On that row, press **F4**, enter the ID of **Check kit** and press **Enter**. The Gantt chart draws an arrow for each link.
4. Note the finish of **Kit ready**. Select **Prepare kit**, press **F3**, enter `2d` and press **Enter**. **Check kit** starts one working day later because it must wait for **Prepare kit**. The milestone moves to the new finish of **Check kit**. A weekend or holiday can make that shift span more than one calendar day.
5. Choose **File → Save as…** and save `kit-demo.jplan` in a folder you can write to. Reopen it with **File → Open plan…** and check the durations and links.
6. Choose **File → Export → Schedule XML…** and save an exchange copy as `kit-demo.xml`. Read the compatibility review if it appears. Keep the native plan for future edits. [Files, export and recovery](files.md) explains what other people can open.

Press **Esc** to cancel an edit in progress. Use **Ctrl+Z** or **Command+Z** to undo an accepted edit.

## Check a known result

Open a copy of [Field Kit Launch](samples/parallel-tracks.jplan). The plan finishes at 17:00 on Thursday 15 January 2026. Change **Task A · Bench setup** (ID `2`) to `2d`. Its new finish is Tuesday 13 January at 17:00. **Task B · Validate kit** starts Wednesday 14 January at 08:00 and the **Release to field** milestone moves to Friday 16 January at 17:00. Saturday, Sunday and the Monday site holiday explain the gap. Select **Validate kit** to see the start driver that applies the link and calendar.

Edit the comment on any Task Information tab. Drag the handle below the box to make it taller. Existing pictures stay attached. Drag a row handle to reorder rows, or drag a selected row to move the selection together.

Press **Ctrl+S** in **Task information** or choose **Save changes** to apply all tabs to the open plan and keep editing. The status dot in the window shows whether the task has unsaved changes. The main window tracks whether the project file has been saved separately.

If you close Task information or press **Escape** with pending edits, **Save Changes?** offers three choices. **Save** applies the changes and closes the window. **Discard changes** closes it without applying the edits. **Keep editing** or **Escape** returns to the draft.
