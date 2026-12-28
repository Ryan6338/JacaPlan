# Planning views and calendars

| View | Use it to |
| --- | --- |
| [**Gantt**](gantt.md) | Edit tasks, links and assignments beside the chart, and compare current dates with saved baselines. |
| [**Network**](network.md) | Follow dependencies between task cards and trace the links that drive dates. |
| [**Backlog**](backlog.md) | Track work items and assign them to scheduled time blocks. |
| [**Timeline**](timeline.md) | Present selected tasks and milestones on a compact timeline. |
| [**Calendar**](calendar.md) | See scheduled work in a month or week and add or move tasks on dates. |
| [**Resources**](resources.md) | Edit capacity and assignments, review work by period and preview levelling. |
| [**Procurement**](procurement.md) | Track purchases and schedule tasks around the delivery of required parts. |
| [**Reports**](reports.md) | Build, preview and export report pages using data from the plan. |

Choose **? → Walkthrough** in the title bar to [practise with each planning tab](index.md#open-the-walkthrough) in a separate practice plan.

## Insert a row

Hover near the top or bottom edge of a cell. Click the **+** in the circle at the centre of that edge. Type the new name and press **Enter**. Press **Esc** to cancel an empty row without changing the plan.

In **Gantt**, you can also right-click a task row or bar and choose **Add task below**. Both methods use the indentation of the next visible task. At the end of the list, the new task uses the last task’s level. A recurring series stays together.

The same control works on editable rows in **Backlog**, **Procurement**, the **Resource sheet**, **Task Usage**, **Resource usage** and linked project task tables. In usage tables, the new task or resource goes between groups so existing assignments stay with their parent. Sorting and filters still apply after you save the row.

## Enter dates

Type **25 Jan**, **Jan 25** or **25-01** to leave the year out. To specify a year, type **25 Jan 2026** or **2026-01-25**. You can include a time, such as **25 Jan 14:30**.

In **Configure Project → Short date entry**, choose **DD-MM** or **MM-DD** independently of the display format. The default follows the project’s date format.

<figure class="app-figure">
  <a href="images/planning/date-entry.png">
    <img src="images/planning/date-entry.png" width="624" height="314" alt="Configure Project shows the Date format field and the open Short date entry picker, with day-month and month-day options.">
    <span>View full size</span>
  </a>
  <figcaption>
    <ul>
      <li><b>A</b><span><strong>Date format</strong> Choose how dates appear in the project.</span></li>
      <li><b>B</b><span><strong>Short date entry</strong> Set the order for typed dates that omit the year.</span></li>
    </ul>
  </figcaption>
</figure>

For a task, JacaPlan averages the start and finish dates of up to two eligible tasks above and two below it. It skips summaries and tasks without both dates. The day and month resolve to the date closest to that average. With no eligible neighbours, JacaPlan uses the project status date, or today if the status date is blank. For example, with a status date of 1 December 2026 and no nearby tasks, **1 Jan** means 1 January 2027.

## Set the project calendar

Open **Project menu → Configure Project**. Under **Working days**, select the weekdays the project can use. Under **Holidays**, add dated exceptions for site closures or other non-working days. Choose **Apply changes** and check the affected dates in Gantt. The Field Kit Launch sample shows the 12 January site holiday as a shaded band in the chart.

**Minutes per working day**, **Minutes per working week** and **Working days per month** govern the units used for durations such as `1d` and `1w`. Set the working weekdays and holidays in the calendar controls below those conversion fields.

<figure class="app-figure">
  <a href="images/planning/project-calendar.png">
    <img src="images/planning/project-calendar.png" width="619" height="299" alt="Configure Project showing the working weekdays, the Field Kit Site holiday on 12 January and Apply changes.">
    <span>View full size</span>
  </a>
  <figcaption>
    <ul>
      <li><b>A</b><span><strong>Working days</strong> The Field Kit example works Monday through Friday.</span></li>
      <li><b>B</b><span><strong>Holidays</strong> The 12 January site holiday takes a weekday out of the schedule.</span></li>
      <li><b>C</b><span><strong>Apply changes</strong> Apply the calendar and check when any affected tasks now fall.</span></li>
    </ul>
  </figcaption>
</figure>

## Set priority for a group of tasks

Edit **Priority** on a summary row in **Gantt** or open **Task Information → Scheduling**. Enter a number from 0 to 1000 to apply it to every task under the summary, including nested and collapsed tasks. Clear the field to restore the default of 500.

The summary shows the shared priority when all tasks agree and **Mixed** when they differ. You can still change individual tasks. Undoing a summary edit restores each task’s previous priority in one step.

## Read the network diagram

In **Network**, open **Card layout** and leave **Move cards manually** off for automatic placement. JacaPlan orders tasks within each group to reduce crossings. With **Link display → Right-angle lines**, it separates links entering and leaving the same card and adds room in busy gaps. The column and row spacing controls set the minimum gaps.

Turn on **Move cards manually** to place cards yourself. Any corners you set with **Edit link routes** take precedence over automatic routing.

## Edit backlog items

In **Backlog**, click **New backlog item** in the bottom row and type a title. Use **Tab** to fill in other cells before pressing **Enter** to add the row. A new item uses the selected active time block. In **All** or **Unplanned**, it starts unplanned.

Click a cell to edit its value. **Status**, **Owner** and **Time block** have dropdown lists. Enter effort as a duration such as `2h 30m`. Clear **Remaining** to leave it unestimated. Press **Enter** to save or **Escape** to cancel.

Right-click a row and choose **Add item below** to insert at that rank, or press **Insert** with a cell selected. Choose **Item information…** to see the full item and its carryover history. Unfinished items also have **Assign item…** and, when planned, **Carry over item…**.

### Break a backlog item into subtasks

Right-click an item, choose **Add subtask**, type a title and press **Enter**. **Escape** cancels a blank row.

To group existing work, drag across cells in several rows or tick the rows you want to move. Press **Alt+Right** to indent the selection under the preceding item at the same level. **Alt+Left** moves the selection out one level, after the remaining siblings. You can also right-click a selected row and choose **Indent** or **Outdent**. A parent moves with its whole branch, even if you also selected its subtasks. **Ctrl+Z** undoes the group move in one step.

Use the triangle to expand or collapse a group. Dragging a parent moves its whole branch. When you split an item that already has an estimate, progress or carryover history, JacaPlan keeps that work in the first subtask. You can rename it and divide the remaining effort between subtasks. **Ctrl+Z** undoes the split in one step.

| Parent field | How it works |
| --- | --- |
| **Remaining** and **Completed** | Enter hours on the lowest-level items. Each contributes once to the totals. Remaining effort excludes completed items and flags missing estimates. Completed effort includes carryover history. Editing a subtask’s completed effort changes only its current block. |
| **Status** | The parent is **Done** when all work is done and **Blocked** when every unfinished item is blocked. Otherwise it shows **In progress** once work starts or **Ready** before work starts. A separate count flags individual blockers. |
| **Owner** | The parent keeps its own owner. New subtasks start with that owner. Changing the parent leaves existing assignments alone unless you choose **Assign owner to all subtasks…** and confirm. |
| **Time block** | The parent shows a shared block, **Multiple**, **Partially planned** or **Unplanned**. Click the parent’s time block to review and move unfinished subtasks together. Completed items stay in place. Only unfinished items at the lowest level use capacity. |

Filter by time block to see the matching work under its parents. Totals follow the filter, with carried-over hours credited to the block where the work was done. Open **Item information…** on a parent for totals across all blocks.

## Rearrange columns

Drag a column heading left or right. Release it at the vertical line to place it there. Drag a divider between headings to resize a column where resizing is available. JacaPlan remembers the last arrangement for each table on this computer and restores it when you open a project. Copy and paste follow the displayed order.

In **Gantt** and **Procurement**, choose **Columns → Reset column order** to restore the standard order while keeping the same fields visible. To keep several arrangements, open **Columns → Presaved**.

- In **Gantt**, choose **Edit Presaved Columns**, name the new preset and choose **Save preset**. To update an existing preset, select it and choose **Use current columns and order**, then **Save preset**. Save the project to keep these presets with it.
- In **Procurement**, enter a preset name and choose **Save current columns**. Enter an existing name to replace that preset. Procurement presets stay on this computer.

## Select and copy cells

Drag from one cell to another to select a rectangle. You can also select a cell and hold **Shift** while clicking another cell or pressing the arrow keys. The border outlines the whole selection. **Ctrl+C** copies the visible columns in row order for pasting into a spreadsheet. When editing text, **Ctrl+C** copies the selected text instead.

In **Gantt**, **Backlog** and **Procurement**, select cells across sibling rows and press **Alt+Right** to indent them under the preceding sibling. Use **Alt+Left** to outdent them. Each parent moves with its components or subtasks. **Ctrl+Z** undoes the whole move.

Drag the handle on the left of a Gantt, Task Usage or Procurement row to move it. Drop on the lower half of a parent to make the selection its first children. Drop below a leaf to match its indentation, or above a row to place the selection at that row’s level. The dragged branches keep their descendants.

## Plan purchases

1. Open **Procurement** and click **+ Add item** in the empty row, or press **Insert**. Type the name and press **Tab** to enter the quantity and unit price. **Enter** saves the cell and moves down. **Esc** cancels an edit. Click a selected cell again to edit it, or type to replace its value. Right-click the empty row and choose **Add item with details…** for the full form.
2. Right-click an item and choose **Add component**. You can also right-click a row and choose **Indent** or **Outdent**. **Add item below** or **Insert** adds the first child of an expanded parent. For a collapsed parent, it adds a sibling after the whole branch. **Add component** appends a child even when the parent is collapsed. **Move up** and **Move down** move entire branches within the same assembly. The triangle beside an assembly hides or shows its components.
3. In the item editor, tick **Predecessor** for the task that releases the purchase, such as *Approve drawing*. Tick **Requires item** for a task that needs it, such as *Assemble drive*. Choose **Add item** or **Save item**. You can also open **Task information → General → Required items** and choose purchases there.
4. Check **Available** in Procurement and the resulting dates in Gantt. A task requiring an assembly waits for its last component. A predecessor on an assembly releases its components together. Manual dates stay fixed and may show a conflict.

In Gantt, type **BOM[1.1, 3]** in **Predecessors** to require items 1.1 and 3. To include task links, enter **3, 5; BOM[1.1, 3]**. The BOM list appears in grey after you finish editing. The numbers follow the current outline even when items move.

Editing or pasting replaces the whole cell. Remove the BOM list and its separator to keep only task links. Clear the cell to remove all predecessors and required purchases. You can also choose purchases in **Task information → General → Required items** or **Procurement**.

Procurement starts with **Entry** the first time you use it. When you reopen JacaPlan, it restores the last column set you used on this computer, including individual changes or **Show all columns**. Choose **Columns** or right-click a column header to show or hide fields. Drag header boundaries to resize. Enter comma-separated task IDs in **Predecessors** and **Required by**, or double-click an item to select tasks by name. Enter planned, ordered and received dates separately in the table or item editor.

To return to the default layout, choose **Columns → Presaved → Entry**. JacaPlan generates the BOM number. To paste from a spreadsheet, start in **Item** and follow it with **Qty**, **Price**, **Price risk class**, **Planned procurement date**, **Estimated Lead Time**, **Lead time risk class**, **Predecessors**, **Required by**, **Part number** and **Supplier**. Use **None** for either risk class when the estimate is fixed.

Other presets include **Scheduling**, **Purchasing**, **Cost tracking**, **Parts list**, **Risk inputs** and **Lead time risk**. The × beside a saved selection removes it. Check the visible column order before pasting multiple cells.

The grey **Total Price** row shows the cost of the whole bill of materials in the **Total** column. It includes each component once through its parent, even when the assembly is collapsed. You can copy this row, but it has no BOM number and cannot be edited.

**Price** is the unit price in the project currency. **Total** multiplies it by the row quantity. A bold assembly price adds the component totals for one assembly. For example, three parts at $4 each give an assembly price of $12. Two assemblies have a total of $24.

For an estimated **Price**, type a number followed by **?**, such as **1000?**. The amount counts in full. The item’s **Total**, every parent’s **Price** and **Total**, and the **Total Price** row show a trailing **?** while any contributing price is an estimate. Remove the **?** to confirm the amount. A **?** on its own is invalid. A blank price counts as zero.

When indenting creates a parent item, choose **Confirm indent** to continue or **Cancel** to leave the items unchanged. Select **Don’t show this again** before confirming to skip future warnings on this computer. Parent items appear in bold. Grey cells contain calculated or unavailable fields.

### Plan orders and deliveries

Use **Columns → Presaved → Scheduling**. Enter **5d?** for an estimated lead time of five working days or **5ed?** for five elapsed days. Remove the **?** to confirm the lead time. A question mark alone is invalid.

| Dates entered | How JacaPlan calculates Available | When the date shows ? |
| --- | --- | --- |
| No dates | Latest predecessor finish plus lead time, or project start plus lead time | Always |
| Planned procurement date | Planned date plus lead time | Always |
| Ordered date | Actual order date plus lead time, overriding the plan | Only for a lead time marked ? |
| Received date | Receipt date, even without an order date | Never |

Clearing a date restores the next applicable calculation. The latest component date drives an assembly. Its date carries a **?** if any component is uncertain, including collapsed and nested components. Price estimates are independent of delivery estimates.

**Estimated Lead Time** sets the planned wait. **Actual Lead Time** shows the calendar days from **Ordered date** to **Received date**, including weekends and holidays. A same-day receipt shows 0 days. This calculated column stays blank for assemblies and items missing either date.

Assembly rows show the latest component availability. The original price, lead time and dates are preserved and take effect again if all components move out of the assembly.

For example, if approval finishes on Friday at 17:00, a lead time of `1d` uses one working day. With a standard week and no holidays, the item is available on Monday at 17:00 and assembly can start on Tuesday morning. Use `1ed` for 24 elapsed hours, which would make the item available on Saturday at 17:00. You can also enter hours such as `4h`.

Changing the lead time updates linked tasks and preserves any task predecessors you entered separately. For a range of possible delivery dates, see [Schedule risk and recovery](risk-recovery.md).

### Set risk classes in the table

Choose **Columns → Presaved → Risk inputs**. Use the arrows in **Lead time risk class** and **Price risk class** to choose **Low**, **Medium**, **High** or **Very high** independently. You can also type a class, press **Tab** to accept a completion or paste a block of values. Choose **None** to remove the corresponding assumption. Clearing lead time risk also removes any custom limits for that item.

Only unreceived components have editable risk classes. You can assign a class before entering the lead time or price. Sampling starts when the corresponding value is positive. The **?** marker and the risk class are independent. See [Schedule risk and recovery](risk-recovery.md) for simulation results.

### Track purchase costs

Choose **Columns → Presaved → Cost tracking**. Each component contributes its quantity times its unit price to one stage. The first matching row below applies.

| Condition | Stage | Date used in the project cost chart |
| --- | --- | --- |
| Received | Actual | Received date |
| Ordered and awaiting receipt | Committed | Ordered date |
| Awaiting order | Scheduled | Planned procurement date, otherwise predecessor finish or project start |

The three amounts add to the forecast. Update the price if an invoice differs from the estimate. Receipt records project cost. Payment dates are separate from this workflow.

**Purchased %** divides committed plus actual cost by forecast cost. **Received %** divides actual cost by forecast cost. For a $1,000 assembly with $600 received, $250 on order and $150 still to order, the figures are 85% and 60%. A zero total shows a dash. Percentages use the value of each component, including quantities at every assembly level. A shared part counts once even when several tasks need it.

Select a **Baseline** slot and choose **Set baseline** before placing orders. Tasks, resources and procurement share one project baseline. The bill of materials shows both the project budget and the purchase subtotal for that slot. A shared component contributes its cost once, even when several tasks need it. **Cost variance** equals current total minus baseline cost. A positive variance means an overrun. Purchases added after capture start with a zero baseline cost. Removing an item leaves its saved cost in the original project budget. Incomparable currencies show a dash. Setting a baseline for selected tasks leaves purchase budgets unchanged. See [Reports and templates](reports.md) for chart options.

### Export purchases to Microsoft Project

Choose **File → Export → Schedule XML…**. For plans with purchases, **Export procurement items as tasks** starts checked each time. Choose **Continue export** to include purchases. Clear the checkbox to omit purchases, their baseline costs and their links for this export only. JacaPlan recalculates the exported schedule without the purchase links, so dependent tasks may move.

With the option on, open the XML in Microsoft Project and expand **Procurement**. For example, if *Approve drawing* releases a motor with a five-day lead time and *Assemble drive* requires it, the motor appears as a five-day task between those two tasks.

- **Links and quantities** follow the BOM hierarchy. Assemblies become summaries. Their release and requirement links apply to each component. A shared part appears once and links to every task that needs it.
- **Duration** uses the working or elapsed lead time. An order date overrides the planned date and sets the start. A received item shows the actual elapsed time from order to receipt, or a completed milestone if only the receipt date is known.
- **Fixed cost** includes the unit price, component quantity and all parent quantities. Two assemblies with three bearings each at $4 per bearing produce one $24 bearing task. Receipt marks the cost as actual.
- **Notes** include the BOM number and quantity, plus applicable supplier, part number, unit price, lead time and purchase dates. The export also uses available custom fields for **Supplier**, **Part number** and **Lead time**.

JacaPlan checks the original task dates, purchase availability and total project cost before writing the converted copy. The new purchase tasks can extend the project finish if an independent delivery arrives after the last scheduled task. Keep the `.jplan` file for the editable bill of materials. Importing the XML creates ordinary tasks.

#### Saved purchase budgets

**Export procurement items as tasks** automatically includes saved purchase costs and dates in the corresponding task baselines. This applies to the main baseline and Baseline 1 through Baseline 10.

Each purchase carries its saved fixed cost once, even when several tasks need the same part. Assembly, Procurement and project totals include that cost. For example, a $500 task budget plus a $120 purchase budget gives a $620 project baseline. Changing the current price to $150 leaves the baseline at $620.

New baselines record each purchase’s dates, duration and cost including parent quantities. Earlier baselines can supply saved costs and daily totals but lack individual delivery dates. The export leaves those dates blank. The review flags unmatched historical costs, which stay in the Procurement and project totals.

If you removed every purchase after saving a baseline, the checkbox reads **Export procurement history**. It starts checked and keeps the saved amounts in project totals without adding tasks.

The checkbox only affects the exported copy. JacaPlan always includes purchases in the project baseline.

## Make dates explainable

In **Predecessors**, `2` means task 2 must finish before this task starts. `2SS+2h` links the starts with two working hours of lag. `2FF` links finishes and `2SF` links a predecessor's start to a successor's finish. Separate links with commas.

Drag the middle of an automatic task bar to set **Start no earlier than**. The task can start later if a predecessor slips, a required purchase arrives late or the calendar has no working time at the chosen date. Drag again to change the earliest start, or clear the **Start** cell to remove it. If the task already has a different date constraint, clear it in **Task information** first. Dragging a manual task moves its dates together.

Use **Task information** to review links, scheduling rules and constraints together. When a task needs a fixed commitment, use the appropriate date constraint. Manual tasks may carry planning text or incomplete dates. Verify the bar and downstream dates before depending on a placeholder.

Use **Tracking Gantt** and the task inspector to see slack and task paths. A manual task is critical only when delaying it would push back the project finish, directly or through tasks it drives. A fixed manual date can still show zero slack or a missed deadline without being critical. Automatic tasks use the project’s critical slack limit. Calendar exceptions, constraints and resource levelling can change which path controls delivery.
