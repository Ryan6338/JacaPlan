# Create your first schedule

## Practise in the Gantt table

Choose **? → Walkthrough** in the title bar. The walkthrough opens a separate practice plan, so you can try the Gantt table without changing your open project.

Enter a value in the outlined cell and press **Enter** or choose **Apply**. **Show me** fills in the example and shows how the schedule changes. Choose **Next** to continue or **Back** to repeat an earlier step.

In the last step, change **Prepare kit** to `2d`. Follow the arrows to see why **Kit ready** moves from Tuesday to Wednesday. Choose **Try again** and enter `4d` to see it move to Friday. **Finish**, **Close** or **Esc** discards the practice plan and returns you to your project.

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
