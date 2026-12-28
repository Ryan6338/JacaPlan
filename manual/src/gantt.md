# Gantt

The **Gantt** tab shows the task grid on the left and the schedule on the right. Each row lines up with its bar or milestone. Use the grid to enter task data and the chart to see when work happens, how tasks depend on one another and where dates have moved.

[![Gantt in the Field Kit Launch sample. Callouts identify the task grid, a summary bracket, a dependency arrow and the release milestone.](images/gantt/overview.png)](images/gantt/overview.png)

The images on this page use the [Field Kit Launch sample](samples/parallel-tracks.jplan).

## Read the chart

| Chart mark | Meaning |
| --- | --- |
| Task bar | The task’s scheduled start and finish. The legend identifies critical work and the colours for work in progress or complete. |
| Summary bracket | The date span of the tasks under a summary row. Use the triangle beside the row to expand or collapse its children. |
| Diamond | A milestone at its scheduled finish. A duration of `0d` creates a milestone. For a task with a duration, use **Mark as a milestone** in **Task information**. |
| Arrow | A scheduling link between two tasks. Use **Task path** to highlight links for the selected task. |
| Shaded periods | Non-working time on the chart. Holidays have their own colour in the legend. |
| Thin line below a bar | Saved dates when **Tracking Gantt** is on. A small dot marks a milestone’s saved date. |

The grid and chart scroll horizontally on separate tracks. Drag the divider between them to change how much room each gets. Use **−** and **+** to change the chart scale. **Collapse** lets you compress non-working **Days** or **Hours** on the chart. **Hours** also compresses non-working days. These controls change the view while keeping the scheduled dates.

[![Gantt chart close-up showing weekend shading, the January 12 site holiday, and the different bar colours for critical and non-critical tasks.](images/gantt/chart-time.png)](images/gantt/chart-time.png)

## Edit tasks and organize the outline

- **Add rows.** Click **New task name** in the last row or press **Insert**. To add a task between rows, use the **+** at a row edge or right-click a task and choose **Add task below**.
- **Edit cells.** Click a cell to select it, then click it again to edit. Typing into a selected editable cell replaces its value. Press **F** to open a selected **Duration** or **Predecessors** cell for editing. **Enter** saves and moves down, **Tab** saves and moves across, and **Esc** cancels the edit.
- **Work with ranges.** Drag across cells or extend the selection with **Shift**. Copy and paste follow the order of the visible columns. **Ctrl+D** or **Command+D** fills a selected range down from its first row.
- **Organize tasks.** Drag the left-hand row handle to move a task or a whole branch. Use **Organize → Indent** or **Outdent** on the task menu to change the outline. That menu also has commands for recurring tasks and inactivating or reactivating tasks. **Columns → WBS numbering…** manages work breakdown structure codes.
- **Open task details.** Double-click a task name or choose **Task information** from its right-click menu. This brings together dates, links, resources, tracking and other task settings. The task menu also offers comments, categories, **Format bar…** and **Add to timeline**. **Add time block…** creates scheduled work that can hold Backlog items.

See [row insertion, date entry and cell selection](planning.md#insert-a-row) for behaviour shared with other planning tables.

[![Gantt grid with callouts pointing to the row reorder handle, an open Duration editor, and New task name in the blank bottom row.](images/gantt/edit-outline.png)](images/gantt/edit-outline.png)

## Set durations, dates and dependencies

**Duration** accepts working time such as `2d` or `4h` and elapsed time such as `1ed` for 24 continuous hours. In automatic scheduling, dependencies, constraints, calendars and other scheduling inputs determine dates. Dragging an automatic bar sets a **Start no earlier than** constraint when the task supports the move. Dragging a manual bar moves its entered dates together. Use the handles on an editable bar to adjust its edges. For a pause in the work, right-click the bar and use **Split on chart** or **Edit splits…**.

Use **Task Mode**, **Constraint Type**, **Constraint Date** and **Deadline** from **Columns → Scheduling**, or review the rules in **Task information**. A deadline flags a late finish. A date constraint can govern where the task is scheduled. Manual tasks can carry tentative text or incomplete dates while you plan.

Enter task IDs in **Predecessors**. Separate multiple links with commas. Use a suffix for the link type and add a lag (`+`) or a lead (`-`) when the dates need an offset.

[![Task ID 2 on Bench setup, the matching entry in Validate kit’s Predecessors cell, and the resulting dependency line on the chart.](images/gantt/dependency-entry.png)](images/gantt/dependency-entry.png)

| Entry | What the link connects |
| --- | --- |
| `2` or `2FS` | Task 2’s finish to this task’s start. |
| `2SS+2h` | Task 2’s start to this task’s start, with two working hours of lag. |
| `2FF` | Task 2’s finish to this task’s finish. |
| `2SF` | Task 2’s start to this task’s finish. |

The **Successors** column gives the other side of the links. For a task that also depends on purchases, **Predecessors** accepts an entry such as `2; BOM[1.1, 3]`. The bill of materials numbers refer to items in [Procurement](planning.md#plan-purchases).

### Find what drives a date

Select a task and use **Task path → Driving predecessors** to trace the links that determine its dates. In **Task information**, check **Start driver** to see why the selected task starts when it does. Use **Columns → Presaved → Schedule** to expose slack, early and late dates, and other scheduling fields.

[![Task path highlights Bench setup in purple as a driving predecessor of the selected Validate kit task.](images/gantt/driving-predecessor.png)](images/gantt/driving-predecessor.png)

## Find tasks and configure the grid

[![JacaPlan’s Gantt toolbar with callouts for Details, search, the All tasks quick filter, Filter, sort and group, Columns, Task path, and Saved views.](images/gantt/toolbar.png)](images/gantt/toolbar.png)

| Control | What it changes |
| --- | --- |
| **Details** | Opens a pane below the chart for the selected task. **Task Usage** shows assignments and work by time period. **Resource Usage** shows the resources assigned to the task and its children. |
| **Find tasks or field values** | Searches task names and custom field values as you type. Enter an exact ID such as `#42` to find that task. |
| **All tasks** | Chooses a quick filter. **Overdue** shows unfinished scheduled tasks past their deadline or, if they have no deadline, past their finish date. It uses the status date or today. **Critical** shows tasks flagged as critical. **Unassigned** shows tasks without resource assignments. |
| **Filter, sort and group** | Applies field conditions, sorts by multiple fields or groups rows by values such as phase or resource group. You can prompt for a start, finish or due date range. Once rules are set, the button reads **Edit sheet rules**. |
| **Columns** | Shows individual fields or loads a column preset under **Presaved**. Built-in presets include **Entry**, **WBS**, **Schedule**, **Work**, **Tracking**, **Cost** and **Schedule risk inputs**. Drag headers to reorder them and their edges to resize. **Edit Presaved Columns** saves a column set for reuse. |
| **Task path** | Highlights the selected task’s upstream **Predecessors** and downstream **Successors**. **Driving predecessors** and **Driven successors** focus on links that determine dates. |
| **Saved views** | **Save current view** stores the column layout, search, filters, sort and grouping rules, and task path settings in the project. **Default view** restores the standard view. |

Search, the quick filter and sheet rules apply together. Choosing **All tasks** resets the quick filter and keeps active search text and sheet rules. Save the project to keep named presets and views.

### Show or hide columns from a header

Right-click a heading in the Gantt task grid, such as **Task name**, to open the column list. Check a field such as **Resources** to show its column, or clear its check to hide it. Scroll the list for more field groups.

[![JacaPlan’s Gantt header menu open beside Task name, with callouts pointing to the header and the Resources checkbox in the column list.](images/gantt/header-column-list.png)](images/gantt/header-column-list.png)

## Review assignments, progress and variance

**Resources** gives each task its assignments. For example, `Installer [50%]` assigns half of that resource’s available unit. Open **Details** for a closer look at the selected task’s work or resources. See [Resource work and capacity](resources.md) for units, calendars and levelling.

**Tracking** groups the reporting tools. Set the **Status date…**, record progress in tracking columns or **Task information**, or use **Update project progress…** to preview a bulk change. The same menu provides **Earned value…**, **Move project…**, **Replace resource on selected tasks…** and **Schedule risk**. The risk preset in **Columns** shows class inputs and saved finish forecasts. See [Schedule risk and recovery](risk-recovery.md) for how to interpret them.

**Baseline** captures dates, duration, work and cost for later comparison. **Tracking Gantt** shows the selected baseline below the current schedule. **Compare baselines…** can display several saved slots. **Interim plans…** stores date pairs for date-only comparisons. See [Progress, baselines and cost](tracking.md) for capture and variance details.

[![Tracking Gantt labels the current Validate kit bar on 14–16 January and its thinner baseline underneath on 13–15 January. The release diamond moved to 16 January and its baseline dot remains on 15 January.](images/gantt/baseline-comparison.png)](images/gantt/baseline-comparison.png)

## Print or share the current view

Choose **File → Export → Print Gantt view…** to preview the visible columns and filtered rows over a date range. Set the paper, range and **Pages across**, and choose whether to include the header, footer or legend. **Export Gantt PDF…** saves the chart to a file. **Print Gantt…** sends it through the print dialog. Keep the `.jplan` file for editing or use [file export](files.md) to exchange schedule data.

[![Print Gantt view with callouts for page and date options, the page preview, and the Export Gantt PDF and Print Gantt buttons.](images/gantt/print-options.png)](images/gantt/print-options.png)
