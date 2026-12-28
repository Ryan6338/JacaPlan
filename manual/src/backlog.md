# Backlog

The **Backlog** tab tracks work items before and during scheduled delivery. Each row has a rank, a name, a status, an owner, an estimate and a time block. In the Orchard sample, several software work items share the same sprint in the **Time block** column.

<figure class="app-figure">
  <a href="images/backlog/overview.png">
    <img src="images/backlog/overview.png" width="1255" height="456" alt="Orchard backlog with callouts for rank, status, remaining effort and each item’s assigned time block.">
    <span>View full size</span>
  </a>
  <figcaption>
    <ul>
      <li><b>A</b><span><strong>Rank</strong> Move an item earlier or later in the list.</span></li>
      <li><b>B</b><span><strong>Status</strong> See which work is done or in progress.</span></li>
      <li><b>C</b><span><strong>Effort and time block</strong> Compare remaining work and the sprint that holds it.</span></li>
    </ul>
  </figcaption>
</figure>

## Edit and organize work items

Click **New backlog item** in the blank row to add work. Use **Status**, **Owner** and **Time block** to edit the corresponding fields. Enter remaining effort as a duration such as `2h 30m`. Use the rank controls or the row handle to move work up or down, and **Undo** to reverse a change.

In **Owner**, type part of a name to narrow the list. Press **Enter** for the highlighted name, use the up and down arrows to change the selection, or scroll and click a name.

Right-click a row for **Item information…**, **Add item below** and **Add subtask**. Parent items summarize the status and effort of their children. Use the row triangle to expand or collapse a group. See [subtask and progress behaviour](planning.md#break-a-backlog-item-into-subtasks).

<figure class="app-figure app-figure--side">
  <a href="images/backlog/items.png">
    <img src="images/backlog/items.png" width="597" height="550" alt="Edit backlog item dialog with the title, status, owner and effort fields visible.">
    <span>View full size</span>
  </a>
  <figcaption>
    <ul>
      <li><b>A</b><span><strong>Item title</strong> Use a short name that identifies the work.</span></li>
      <li><b>B</b><span><strong>Status and owner</strong> Record progress and who is responsible.</span></li>
      <li><b>C</b><span><strong>Effort</strong> Enter remaining effort and time completed in the block.</span></li>
    </ul>
  </figcaption>
</figure>

## Plan work in time blocks

A time block is a scheduled task that can hold backlog work. Choose **All**, **Unplanned** or a named block in the **Time block** filter. When a block is selected, **Show in Gantt** takes you to that scheduled task. Use the checkboxes and **Assign selected…** to move several work items to a block, or use the **Time block** cell for one row.

Use **Carry over item…** to move unfinished work to another block while preserving its carryover history. Compare remaining effort with the time available in the block when deciding what can fit. See [how to edit backlog items](planning.md#edit-backlog-items).

<figure class="app-figure">
  <a href="images/backlog/blocks.png">
    <img src="images/backlog/blocks.png" width="530" height="349" alt="Time block filter open over the backlog with Unplanned and named sprint options highlighted.">
    <span>View full size</span>
  </a>
  <figcaption>
    <ul>
      <li><b>A</b><span><strong>Time block filter</strong> Choose which items to display.</span></li>
      <li><b>B</b><span><strong>Unplanned or scheduled</strong> Review unplanned work or choose one of the named sprints.</span></li>
    </ul>
  </figcaption>
</figure>
