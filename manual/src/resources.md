# Resource work and capacity

The **Resources** tab includes **Resource sheet**, **Resource usage**, **Resource graph**, **Task Usage** and **Team Planner**. In **Resource sheet**, add resources and set their type, capacity, rates and calendars as applicable. Give each resource a distinct name. Right-click a resource row for **Edit details** or **Delete**. **Planning** provides custom fields, base calendars and project budget settings.

[![Resource sheet showing the five resource subviews and the editable Type, Max units and Standard rate columns.](images/resources/sheet.png)](images/resources/sheet.png)

## Read assignments by resource

**Resource usage** groups assignments under each resource. It shows dates, assignment units, remaining work and other measures. Choose **Hours**, **Days**, **Weeks** or **Months** to change the period detail. The measure buttons switch among work, overtime, cost and saved baseline values. Click a task link to find the assigned task.

In the Gantt **Resources** column, enter names or IDs. An entry such as `Installer [50%]` assigns half of that resource’s available unit to the task. For a zero-duration milestone, enter the person’s name without a percentage to record responsibility. It adds no hours, capacity demand or labour charges, and the person’s calendar does not move the milestone. Assigning a person to a recurring series updates occurrences that have yet to start. A positive-duration task marked as a milestone still uses normal assignments.

[![Resource usage showing the measures toolbar, an expanded Pilot lead resource and its assignment rows.](images/resources/usage.png)](images/resources/usage.png)

## Compare demand with capacity

**Resource graph** shows a selected resource or all resources over time. Switch the graph measure among peak units, work and cost. Choose the period size to look at a particular day or review longer trends. Compare demand with the available capacity in the work and units views, then investigate any overallocated periods in the usage tables. **Copy data** copies the data behind the chart.

[![Resource graph with callouts identifying the resource and measure selectors, the demand bars and the capacity line.](images/resources/graph.png)](images/resources/graph.png)

## Read work and cost by task

**Task Usage** starts with tasks and expands them to show their resource assignments. The grid shows work, actual work and remaining work alongside a timephased view. The measure dropdown and **Columns** expose other work and cost fields. Keep work, duration, units and elapsed time distinct. A four-hour assignment can occupy a longer task span.

To change **Project currency** or **Status date**, open **Project menu → Configure Project** and select **Apply changes**. Changing the currency code leaves the numeric amounts unchanged.

[![Task Usage showing expandable task rows, work totals, actual and remaining values, and day columns.](images/resources/task-usage.png)](images/resources/task-usage.png)

## Review bookings in Team Planner

**Team Planner** shows dated bookings in lanes for each resource and an **Unassigned** lane. Drag a booking to another person or date when the change is allowed. **Prevent overallocations** checks capacity when moving bookings. Use the date navigation and period size to see the surrounding schedule before making a change.

[![Team Planner showing resource lanes, task bookings and the Prevent overallocations option.](images/resources/team-planner.png)](images/resources/team-planner.png)

## Preview and apply resource levelling

Use **Leveling** to choose the resource or task scope, date range and conflict options. **Preview leveling** shows the proposed changes. After reviewing them, choose **Apply leveling** to update the schedule. **Clear leveling** removes applied levelling and works without a preview.

Splitting available work, delaying a flexible task or changing its assignment can resolve a collision. Check the recalculated finish and the tasks or resources affected before saving. In linked projects, check whether the resource pool and its project copies have been loaded together. To model delay after levelling, see [Schedule risk and recovery](risk-recovery.md#include-resource-levelling).

[![Resource leveling dialog showing the scope, available slack and split options, and the Preview leveling command.](images/resources/leveling.png)](images/resources/leveling.png)
