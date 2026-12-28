# Progress, baselines and cost

Set a status date for the reporting period, then record actual dates, work or completion through **Task information**, tracking columns or **Task Usage**. Verify that remaining duration and work match the estimate to finish. Use **Tracking Gantt** to compare actual and forecast dates with an agreed plan.

## Capture a baseline

Open **Baseline**, select a slot and choose **Set baseline** before making the changes you want to compare. An occupied slot shows when it was saved and offers **Replace baseline**. A baseline stores dates, durations, work and cost. In **Tracking Gantt**, select that slot and check start, finish, work and cost variance. Use **Compare baselines…** to compare more than one slot. Interim plans capture date pairs when you need dates without the rest of the baseline measures.

Each slot has one project budget. It includes task fixed costs, resource assignments and purchases, with assembly quantities applied once. **Task Usage → Baseline cost** shows the project total and the procurement subtotal. Replacing the whole baseline refreshes both. Updating selected tasks keeps the saved purchase prices and dates, including when you roll the changes up to the project.

<figure class="app-figure app-figure--side">
  <a href="images/tracking/baseline-slots.png">
    <img src="images/tracking/baseline-slots.png" width="365" height="749" alt="Baseline menu showing the saved date and budget for the default slot, the Tracking Gantt checkbox and the capture commands.">
    <span>View full size</span>
  </a>
  <figcaption>
    <ul>
      <li><b>A</b><span><strong>Baseline slots</strong> Pick the saved plan you want to examine.</span></li>
      <li><b>B</b><span><strong>Saved budget and dates</strong> Review the selected budget and use Tracking Gantt to show saved bars.</span></li>
      <li><b>C</b><span><strong>Capture controls</strong> Replace the whole baseline or set it for selected tasks.</span></li>
    </ul>
  </figcaption>
</figure>

## Check costs and earned value

Configure resource rates for assignment-driven costs and enter fixed cost on the relevant task. Review work, actual cost and remaining cost in the usage views. Open **Earned value…** from the tracking controls, choose a saved baseline and use the same reporting date as the rest of the status review. Planned value comes from the baseline, earned value reflects progress and actual cost comes from the recorded work and costs. A purchase contributes planned value on its saved cost date. On receipt it earns its original budgeted value once and contributes the current purchase cost to actuals. For example, a $100 part received at $110 adds $100 earned and $110 actual to project totals. Each task that uses the part keeps its own work and costs.

<figure class="app-figure">
  <a href="images/tracking/earned-value.png">
    <img src="images/tracking/earned-value.png" width="1232" height="474" alt="Earned value dialog for the Orchard sample with a reporting cutoff, baseline selector, and PV, EV, AC, SV, CV and SPI columns.">
    <span>View full size</span>
  </a>
  <figcaption>
    <ul>
      <li><b>A</b><span><strong>Reporting date and baseline</strong> Use the same cutoff and baseline as the rest of your status review.</span></li>
      <li><b>B</b><span><strong>Planned, earned and actual</strong> Compare PV, EV and AC for the project and its tasks.</span></li>
      <li><b>C</b><span><strong>Variance and performance</strong> Review schedule variance, cost variance and schedule performance.</span></li>
    </ul>
  </figcaption>
</figure>
