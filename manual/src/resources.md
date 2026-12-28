# Resource work and capacity

The **Resources** tab includes **Resource sheet**, **Resource usage**, **Resource graph**, **Task Usage** and **Team Planner**. In **Resource sheet**, add resources and set their type, capacity, rates and calendars as applicable. Give each resource a distinct name. Right-click a resource row for **Edit details** or **Delete**. **Planning** provides custom fields, base calendars and project budget settings.

<figure class="app-figure">
  <a href="images/resources/sheet.png">
    <img src="images/resources/sheet.png" width="1255" height="610" alt="Resource sheet showing the five resource subviews and the editable Type, Max units and Standard rate columns.">
    <span>View full size</span>
  </a>
  <figcaption>
    <ul>
      <li><b>A</b><span><strong>Resource views</strong> Switch from the sheet to usage, graph, task or team views.</span></li>
      <li><b>B</b><span><strong>Resource list</strong> Edit names, types and groups.</span></li>
      <li><b>C</b><span><strong>Capacity and rates</strong> Set limits and rates for each resource.</span></li>
    </ul>
  </figcaption>
</figure>

## Set working hours and exceptions

Use **Resource sheet → Planning → Base calendars** to create a reusable set of working hours. Tick a weekday to override its inherited hours. Enter one or more intervals such as `08:00-12:00, 13:00-17:00`. An overridden day with an empty hours field is non-working. Use **+ Exception** for a date range that needs different hours.

Choose a named **Project calendar** in the library to use it project-wide. To assign a calendar to one person, open **Edit details** on their resource row and choose **Shifts and dated capacity → Base calendar**. See [Set the project calendar](planning.md#set-the-project-calendar) for the project’s working weekdays and holidays.

<figure class="app-figure app-figure--side">
  <a href="images/resources/base-calendars.png">
    <img src="images/resources/base-calendars.png" width="793" height="679" alt="Base calendars editor showing the Project calendar picker, an overridden Friday and the Add Exception button.">
    <span>View full size</span>
  </a>
  <figcaption>
    <ul>
      <li><b>A</b><span><strong>Project calendar</strong> Choose a saved calendar for the project or use its working week.</span></li>
      <li><b>B</b><span><strong>Working hours override</strong> The Workshop weekdays calendar overrides Friday hours.</span></li>
      <li><b>C</b><span><strong>Dated exceptions</strong> Add a one-off or repeating change to the regular working hours.</span></li>
    </ul>
  </figcaption>
</figure>

## Read assignments by resource

**Resource usage** groups assignments under each resource. It shows dates, assignment units, remaining work and other measures. Choose **Hours**, **Days**, **Weeks** or **Months** to change the period detail. The measure buttons switch among work, overtime, cost and saved baseline values. Click a task link to find the assigned task.

In the Gantt **Resources** column, **Task Usage → Assign Resource** or **Task information → Assignments**, start typing a name or `#ID`. Press **Enter** to accept the highlighted match. To choose another match, use the up and down arrows or scroll and click a name. You can also search the **Assign resources** menu.

Separate assignments with commas or semicolons. An entry such as `Installer [50%]` assigns half of that resource’s available unit to the task. Choosing a suggestion replaces only the name you’re editing and keeps the amount in brackets.

For a zero-duration milestone, enter the person’s name without a percentage to record responsibility. It adds no hours, capacity demand or labour charges, and the person’s calendar does not move the milestone. Assigning a person to a recurring series updates occurrences that have yet to start. A positive-duration task marked as a milestone still uses normal assignments.

<figure class="app-figure">
  <a href="images/resources/usage.png">
    <img src="images/resources/usage.png" width="1253" height="662" alt="Resource usage showing the measures toolbar, an expanded Pilot lead resource and its assignment rows.">
    <span>View full size</span>
  </a>
  <figcaption>
    <ul>
      <li><b>A</b><span><strong>Period and measure</strong> Choose the dates and the work or cost measure.</span></li>
      <li><b>B</b><span><strong>Assignments by resource</strong> Expand a resource to see its task assignments.</span></li>
      <li><b>C</b><span><strong>Work and units</strong> Review assignment units and remaining work.</span></li>
    </ul>
  </figcaption>
</figure>

## Compare demand with capacity

**Resource graph** shows a selected resource or all resources over time. Switch the graph measure among peak units, work and cost. Choose the period size to look at a particular day or review longer trends. Compare demand with the available capacity in the work and units views, then investigate any overallocated periods in the usage tables. **Copy data** copies the data behind the chart.

<figure class="app-figure">
  <a href="images/resources/graph.png">
    <img src="images/resources/graph.png" width="1255" height="584" alt="Resource Graph with a dashed capacity line at 400 percent and purple demand bars below it.">
    <span>View full size</span>
  </a>
  <figcaption>
    <ul>
      <li><b>A</b><span><strong>Resource and measure</strong> Choose who to chart, what to measure and the period size.</span></li>
      <li><b>B</b><span><strong>Capacity line</strong> Compare the bars with the available units.</span></li>
      <li><b>C</b><span><strong>Demand bars</strong> The bar height shows the peak units in each period.</span></li>
    </ul>
  </figcaption>
</figure>

## Read work and cost by task

**Task Usage** starts with tasks and expands them to show their resource assignments. The grid shows work, actual work and remaining work alongside a timephased view. The measure dropdown and **Columns** expose other work and cost fields. Keep work, duration, units and elapsed time distinct. A four-hour assignment can occupy a longer task span.

To change **Project currency** or **Status date**, open **Project menu → Configure Project** and select **Apply changes**. Changing the currency code leaves the numeric amounts unchanged.

<figure class="app-figure">
  <a href="images/resources/task-usage.png">
    <img src="images/resources/task-usage.png" width="1258" height="507" alt="Task Usage showing expandable task rows, work totals, actual and remaining values, and day columns.">
    <span>View full size</span>
  </a>
  <figcaption>
    <ul>
      <li><b>A</b><span><strong>Tasks and assignments</strong> The expanded task shows the assigned Survey specialist.</span></li>
      <li><b>B</b><span><strong>Work totals</strong> Compare total, actual and remaining work.</span></li>
      <li><b>C</b><span><strong>Actual work by day</strong> The assignment recorded one day of work on each of two days.</span></li>
    </ul>
  </figcaption>
</figure>

## Review bookings in Team Planner

**Team Planner** shows dated bookings in lanes for each resource and an **Unassigned** lane. Drag a booking to another person or date when the change is allowed. **Prevent overallocations** checks capacity when moving bookings. Use the date navigation and period size to see the surrounding schedule before making a change.

<figure class="app-figure">
  <a href="images/resources/team-planner.png">
    <img src="images/resources/team-planner.png" width="1248" height="417" alt="Team Planner showing resource lanes, task bookings and the Prevent overallocations option.">
    <span>View full size</span>
  </a>
  <figcaption>
    <ul>
      <li><b>A</b><span><strong>Resource lanes</strong> Bookings are grouped by person. Unassigned has its own lane.</span></li>
      <li><b>B</b><span><strong>Dated bookings</strong> Each card shows the task in the week it is booked.</span></li>
      <li><b>C</b><span><strong>Capacity protection</strong> Use Prevent overallocations when moving bookings.</span></li>
    </ul>
  </figcaption>
</figure>

## Preview and apply resource levelling

Use **Leveling** to choose the resource or task scope, date range and conflict options. **Preview leveling** shows the proposed changes. After reviewing them, choose **Apply leveling** to update the schedule. **Clear leveling** removes applied levelling and works without a preview.

Splitting available work, delaying a flexible task or changing its assignment can resolve a collision. Check the recalculated finish and the tasks or resources affected before saving. In linked projects, check whether the resource pool and its project copies have been loaded together. To model delay after levelling, see [Schedule risk and recovery](risk-recovery.md#include-resource-levelling).

<figure class="app-figure">
  <a href="images/resources/leveling.png">
    <img src="images/resources/leveling.png" width="809" height="481" alt="Resource leveling dialog showing the scope, available slack and split options, and the Preview leveling command.">
    <span>View full size</span>
  </a>
  <figcaption>
    <ul>
      <li><b>A</b><span><strong>Choose the scope</strong> Review all resources or choose specific resources or tasks.</span></li>
      <li><b>B</b><span><strong>Conflict options</strong> Set slack, splitting and other levelling rules.</span></li>
      <li><b>C</b><span><strong>Preview, then apply</strong> Review proposed changes before applying them.</span></li>
    </ul>
  </figcaption>
</figure>
