# Procurement

The **Procurement** tab is the project bill of materials. Use it to enter components, organize them under assemblies and see which purchases are scheduled, committed or received. The **BOM** column identifies items in the outline. **Total Price** rolls the bill up into one total.

[![Orchard bill of materials with callouts for BOM numbers, parent assemblies and the Total Price row.](images/procurement/overview.png)](images/procurement/overview.png)

## Edit the bill of materials

Add a component in **+ Add item**. Enter its quantity and unit price. Right-click the row for **Item information…** and outline commands. Use **Indent**, **Outdent** and the row handle to organize components into assemblies. A parent displays the totals from its components. A trailing `?` marks an estimated price or lead time.

**Columns → Presaved** includes views for entry, purchasing, scheduling, costs and risk. Use a preset or choose individual fields. See [assemblies, quantities and prices](planning.md#plan-purchases).

[![Procurement Columns menu with the Presaved list of purchasing, scheduling, cost and risk layouts.](images/procurement/columns.png)](images/procurement/columns.png)

## Plan when purchases arrive

Use **Columns → Presaved → Scheduling** to expose lead times, dates and links. Add the tasks that release a purchase in **Predecessors** and the tasks that need it in **Required by**. The item’s **Available** date can then affect when dependent tasks start. Use **Item information…** to review all of an item’s dates and task links in one place.

An actual receipt establishes availability. Until receipt, the forecast uses the applicable order or planned date and the lead time, or the schedule’s release date. See the [procurement date rules](planning.md#plan-orders-and-deliveries).

[![Procurement Scheduling view with callouts for planned dates, actual order and receipt dates, and estimated lead time.](images/procurement/schedule.png)](images/procurement/schedule.png)

## Review budgets and uncertainty

Read **Scheduled**, **Committed** and **Actual** totals above the table. Use a project **Baseline** to compare purchases against a saved budget. For uncertain unreceived components, set a price or lead-time risk class. **Schedule risk** opens the simulation tools for reviewing uncertain availability and cost.

See [purchase stages and variance](planning.md#track-purchase-costs) and [procurement risk forecasts](risk-recovery.md#estimate-procurement-cost). For an interchange copy that contains purchase links, see [Schedule XML export](planning.md#export-purchases-to-microsoft-project).

[![Procurement cost summary with callouts for Scheduled, Committed and Actual totals, Baseline and Schedule risk.](images/procurement/cost-risk.png)](images/procurement/cost-risk.png)
