# Network

The **Network** tab shows tasks as cards and dependencies as arrows. Follow the arrows to see which tasks must happen before others. Cards can show IDs, names, dates, progress and slack. The diagram uses the same tasks and links as [Gantt](gantt.md).

<figure class="app-figure">
  <a href="images/network/overview.png">
    <img src="images/network/overview.png" width="1181" height="514" alt="Network diagram in the Field Kit Launch sample with callouts for a task card, its outgoing dependency and the handover milestone.">
    <span>View full size</span>
  </a>
  <figcaption>
    <ul>
      <li><b>A</b><span><strong>Predecessor card</strong> Bench setup must finish before Validate kit.</span></li>
      <li><b>B</b><span><strong>Dependency arrow</strong> Read the link from the predecessor towards its successor.</span></li>
      <li><b>C</b><span><strong>Milestone card</strong> Release to field is the handover milestone.</span></li>
    </ul>
  </figcaption>
</figure>

## Arrange cards and groups

Open **Card layout** to arrange cards by dependency order, start date or criticality. The spacing and alignment controls change how the diagram is laid out. Use **Group by** to collect cards by task status, criticality or category. **Show summary cards** displays summaries alongside their subtasks. **Card templates** controls which fields the cards display.

Turn on **Move cards manually** to drag cards to positions of your choice. For a dense diagram, reduce the zoom, enable **Task IDs only**, or hide summary cards. These options change the presentation of the diagram.

<figure class="app-figure app-figure--side">
  <a href="images/network/layout.png">
    <img src="images/network/layout.png" width="551" height="711" alt="The Card layout menu is open over a Network diagram.">
    <span>View full size</span>
  </a>
  <figcaption>
    <ul>
      <li><b>A</b><span><strong>Placement order</strong> Arrange cards by dependencies, dates or critical work.</span></li>
      <li><b>B</b><span><strong>Card spacing</strong> Change the space between columns and rows.</span></li>
      <li><b>C</b><span><strong>Grouping and manual layout</strong> Group related cards or turn on Move cards manually.</span></li>
    </ul>
  </figcaption>
</figure>

## Create and trace dependencies

Enable **Link display → Link tasks**, then click the predecessor card followed by the successor card. An ordinary new link starts as finish-to-start. Select a task and use **Edit dependencies for selected task** to review a link’s type and offset. Use **Task path** in the same menu to highlight predecessors, successors and the links that drive dates.

**Dependency labels** show link types such as `FS`. Choose straight lines or right-angle lines, turn arrowheads on or off, or use **Edit link routes** to place individual corners. See [dependency types and offsets](gantt.md#set-durations-dates-and-dependencies).

<figure class="app-figure app-figure--side">
  <a href="images/network/links.png">
    <img src="images/network/links.png" width="444" height="566" alt="The Link display menu is open over a Network diagram.">
    <span>View full size</span>
  </a>
  <figcaption>
    <ul>
      <li><b>A</b><span><strong>Link tasks</strong> Connect a predecessor card to a successor.</span></li>
      <li><b>B</b><span><strong>Read the links</strong> Show arrowheads, dependency labels and the selected task path.</span></li>
      <li><b>C</b><span><strong>Edit link routes</strong> Adjust the corners on individual links.</span></li>
    </ul>
  </figcaption>
</figure>

## Print or share the diagram

**Print setup** controls paper, the legend and page guides. Use **Keep cards together across pages** when you want a paginated copy to avoid splitting cards at page boundaries. Choose **Export Network PDF** for the paginated diagram or **Export single-sheet PDF** for one sheet. **Print Network…** opens the print dialog.

<figure class="app-figure app-figure--side">
  <a href="images/network/print.png">
    <img src="images/network/print.png" width="447" height="713" alt="The Network Print setup menu lists paper, legend and PDF options.">
    <span>View full size</span>
  </a>
  <figcaption>
    <ul>
      <li><b>A</b><span><strong>Paper size</strong> Choose portrait or landscape paper.</span></li>
      <li><b>B</b><span><strong>Legend placement</strong> Set where the legend appears or choose No legend.</span></li>
      <li><b>C</b><span><strong>Print and PDF options</strong> Print the diagram or export a paginated or single-sheet PDF.</span></li>
    </ul>
  </figcaption>
</figure>
