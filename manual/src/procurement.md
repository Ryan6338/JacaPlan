# Procurement

The **Procurement** tab is the project bill of materials. Use it to enter components, organize them under assemblies and see which purchases are scheduled, committed or received. The **BOM** column identifies items in the outline. **Total Price** rolls the bill up into one total.

<figure class="app-figure">
  <a href="images/procurement/overview.png">
    <img src="images/procurement/overview.png" width="849" height="468" alt="Orchard bill of materials with callouts for BOM numbers, parent assemblies and the Total Price row.">
    <span>View full size</span>
  </a>
  <figcaption>
    <ul>
      <li><b>A</b><span><strong>BOM numbers</strong> Indented numbers identify components within assemblies.</span></li>
      <li><b>B</b><span><strong>Assemblies</strong> The bold parent row groups its component costs.</span></li>
      <li><b>C</b><span><strong>Total Price</strong> The total rolls up the bill of materials.</span></li>
    </ul>
  </figcaption>
</figure>

## Edit the bill of materials

Add a component in **+ Add item**. Enter its quantity and unit price. Right-click the row for **Item information…** and outline commands. Use **Indent**, **Outdent** and the row handle to organize components into assemblies. A parent displays the totals from its components. A trailing `?` marks an estimated price or lead time.

**Columns → Presaved** includes views for entry, purchasing, scheduling, costs and risk. Use a preset or choose individual fields. See [assemblies, quantities and prices](planning.md#plan-purchases).

<figure class="app-figure">
  <a href="images/procurement/columns.png">
    <img src="images/procurement/columns.png" width="664" height="542" alt="Procurement Columns menu with the Presaved list of purchasing, scheduling, cost and risk layouts.">
    <span>View full size</span>
  </a>
  <figcaption>
    <ul>
      <li><b>A</b><span><strong>Presaved column sets</strong> Choose a preset for the work you need to review.</span></li>
      <li><b>B</b><span><strong>Purchasing layouts</strong> Scheduling, Purchasing and Cost tracking show different fields.</span></li>
      <li><b>C</b><span><strong>Risk layouts</strong> Show lead-time forecasts or risk inputs.</span></li>
    </ul>
  </figcaption>
</figure>

## Plan when purchases arrive

Use **Columns → Presaved → Scheduling** to expose lead times, dates and links. Add the tasks that release a purchase in **Predecessors** and the tasks that need it in **Required by**. The item’s **Available** date can then affect when dependent tasks start. Use **Item information…** to review all of an item’s dates and task links in one place.

An actual receipt establishes availability. Until receipt, the forecast uses the applicable order or planned date and the lead time, or the schedule’s release date. See the [procurement date rules](planning.md#plan-orders-and-deliveries).

<figure class="app-figure">
  <a href="images/procurement/schedule.png">
    <img src="images/procurement/schedule.png" width="1099" height="370" alt="Procurement Scheduling view with callouts for planned dates, actual order and receipt dates, and estimated lead time.">
    <span>View full size</span>
  </a>
  <figcaption>
    <ul>
      <li><b>A</b><span><strong>Planned date</strong> Use the planned procurement date before ordering.</span></li>
      <li><b>B</b><span><strong>Actual order and receipt</strong> Recorded dates update the purchasing stage and the delivery forecast.</span></li>
      <li><b>C</b><span><strong>Estimated lead time</strong> A trailing question mark identifies an estimate.</span></li>
    </ul>
  </figcaption>
</figure>

## Review budgets and uncertainty

Read **Scheduled**, **Committed** and **Actual** totals above the table. Use a project **Baseline** to compare purchases against a saved budget. For uncertain unreceived components, set a price or lead-time risk class. **Schedule risk** opens the simulation tools for reviewing uncertain availability and cost.

See [purchase stages and variance](planning.md#track-purchase-costs) and [procurement risk forecasts](risk-recovery.md#estimate-procurement-cost). For an interchange copy that contains purchase links, see [Schedule XML export](planning.md#export-purchases-to-microsoft-project).

<figure class="app-figure">
  <a href="images/procurement/cost-risk.png">
    <img src="images/procurement/cost-risk.png" width="1251" height="330" alt="Procurement cost summary with callouts for Scheduled, Committed and Actual totals, Baseline and Schedule risk.">
    <span>View full size</span>
  </a>
  <figcaption>
    <ul>
      <li><b>A</b><span><strong>Baseline</strong> Compare purchase costs with the saved budget.</span></li>
      <li><b>B</b><span><strong>Schedule risk</strong> Review uncertain delivery dates and costs.</span></li>
      <li><b>C</b><span><strong>Purchasing stages</strong> Scheduled, Committed and Actual show separate amounts.</span></li>
    </ul>
  </figcaption>
</figure>
