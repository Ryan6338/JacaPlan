# Schedule risk and recovery

Open **Tracking → Schedule risk** in Gantt or **Schedule risk** in Procurement. Set ranges for uncertain task durations, purchase lead times or prices, then run the simulation. Compare finish percentiles and the tasks most associated with late outcomes. The forecasts depend on your estimates and calendars. Use the same seed and iteration count to compare runs.

## Read task finish forecasts

In Gantt, choose **Columns → Presaved → Schedule risk inputs**. Choose a **Risk class** for each uncertain task. For example, **Low (-10%/+20%)** means a most likely remaining duration of 10 days has limits of 9 and 12 days. The labels follow the percentages saved under **Schedule risk → Class ranges**. To override the limits for one task, open **Task Information → Risk** and enter an uncertainty range.

**None** clears the selected task duration, lead time or price risk profile, including any custom limits. The estimate itself stays in place. A task with no duration uncertainty can still finish later if a predecessor or required purchase is delayed.

Choose **Schedule risk → Forecast → Run simulation**, then **Save simulation result**. **P50**, **P80** and **P90** show the dates and times by which the task finished in at least 50%, 80% and 90% of its scheduled runs. Each parent uses its finish in each run. Rerun and save after changing inputs or when a saved run lacks task forecasts.

The milestone forecast includes active, scheduled tasks explicitly marked as milestones, even when their duration is longer than zero. It uses their finish dates and retains their work and costs. If a plan has explicitly marked milestones, rerun older saved simulations to include them.

**Risk criticality** is the percentage of a task’s scheduled runs in which its slack met the project’s critical threshold. For example, 70% means the task was critical in 70 out of 100 scheduled runs. It measures how often the task was critical, regardless of whether the project was late.

<figure class="app-figure">
  <a href="images/risk/forecast.png">
    <img src="images/risk/forecast.png" width="786" height="592" alt="The Forecast tab shows simulation settings, finish percentiles, the deterministic finish and the baseline finish.">
    <span>View full size</span>
  </a>
  <figcaption>
    <ul>
      <li><b>A</b><span><strong>Simulation settings</strong> Reuse the iterations and seed when comparing similar scenarios.</span></li>
      <li><b>B</b><span><strong>Finish percentiles</strong> P80 is the finish met in at least 80% of the successful samples.</span></li>
      <li><b>C</b><span><strong>Compare reference dates</strong> Compare the simulated finish with the deterministic schedule and the saved baseline.</span></li>
    </ul>
  </figcaption>
</figure>


## Refresh a stale forecast

A saved run describes the inputs used when it was calculated. Changes to scheduling or risk inputs can make it stale. **Forecast** shows **Stale result** and keeps earlier outcomes visible for reference. Current cost forecasts and lead-time columns can be blank until there is a current saved run.

<figure class="app-figure">
  <a href="images/risk/stale-result.png">
    <img src="images/risk/stale-result.png" width="776" height="360" alt="The Forecast tab shows Stale result after a risk class range was changed.">
    <span>View full size</span>
  </a>
  <figcaption>
    <ul>
      <li><b>A</b><span><strong>Stale result</strong> These outcomes came from an earlier set of schedule or risk inputs.</span></li>
      <li><b>B</b><span><strong>Run simulation</strong> Run again with the current inputs and save the new result.</span></li>
    </ul>
  </figcaption>
</figure>

Use **Run simulation**, review the results and scroll to **Save simulation result**. Save the project to keep the run when you reopen it. Reports and risk columns that use a current simulation can then show the new values.

<figure class="app-figure">
  <a href="images/risk/save-result.png">
    <img src="images/risk/save-result.png" width="788" height="458" alt="The lower part of the Forecast tab shows the probability curve and the Save simulation result button.">
    <span>View full size</span>
  </a>
  <figcaption>
    <ul>
      <li><b>A</b><span><strong>Cumulative finish probability</strong> The line shows the share of samples finished by each date.</span></li>
      <li><b>B</b><span><strong>Save simulation result</strong> Keep this run in the plan for risk columns and reports.</span></li>
    </ul>
  </figcaption>
</figure>

## Include resource levelling

On **Resource sheet**, choose **Leveling → Preview leveling → Apply leveling** before running the simulation. JacaPlan uses the project’s levelling settings each time it recalculates a sampled schedule. Two tasks without a dependency can still delay each other if they compete for one person. Preview alone leaves the plan unchanged. To compare forecasts, run again with the same seed and iteration count after choosing **Leveling → Clear leveling**.

## Estimate procurement cost

In **Procurement → Columns → Presaved → Risk inputs**, select a **Price risk class** for each uncertain unit price. Open **Schedule risk → Forecast** and choose **Run simulation**. Under **Procurement cost forecast**, P50, P80 and P90 show total BOM costs. For example, P80 is the amount at or below which 80% of successful samples fell.

For each unreceived component with a positive price and a class, JacaPlan draws a unit price from a triangular distribution. The entered price is the most likely value. The optimistic and pessimistic percentages come from **Class ranges**. Those percentages are shared with duration estimates. Each sampled unit price applies to every copy of that component, including quantities in parent assemblies. Received purchases and prices without a class stay fixed. Price sampling leaves delivery dates and recorded costs unchanged.

## Simulate procurement lead times

For a quick setup use **Procurement → Columns → Presaved → Risk inputs** and choose a **Lead time risk class** directly. This keeps any existing distribution and explicit limits. Explicit limits take precedence over class factors. To change them, use the item dialog below.

1. In **Procurement**, right-click an unreceived component with a positive lead time and choose **Lead time uncertainty…**. You can also use **Schedule risk → Lead time uncertainty** and select a BOM item.
2. Choose a risk class and either **Triangular** or **PERT**. Leave both duration limits empty to use the factors under **Class ranges**, or enter optimistic and pessimistic durations that bracket the current lead time. Use the same units of working or elapsed time. For example, for a most likely **5ed** you could set **3ed** and **9ed**.
3. Choose **Save lead time uncertainty**. Repeat for other purchases. A **?** by itself does not enable sampling. Use **Remove lead time uncertainty** to stop sampling a component.
4. Open **Forecast**, set the iteration count and seed, then choose **Run simulation**. Select an item under **Availability** to inspect its distribution. P80 means 80% of successful samples had the item available by that date and time. Review skipped inputs and conflicts before relying on the results.
5. Choose **Save simulation result**, then open **Columns → Presaved → Lead time risk** in Procurement. The P50, P80 and P90 columns show current saved results. If they go blank after a change, run and save again.

Each iteration samples independent lead times alongside task durations. The same delivery is used for every linked task. Assemblies wait for the last component in each iteration. Received items stay fixed. With no scheduled tasks, the finish forecast represents the last delivery. Running the simulation leaves planned dates, quantities and prices unchanged.

If the plan is behind, make a native copy before changing links, resources or constraints. Use a saved baseline and **Tracking Gantt** to compare the effects, or choose **File → Compare saved projects…** to review the saved alternatives. A stable recovery plan preserves posted actuals. Native files can preserve additional recovery records that are absent from the current desktop navigation.

After an unexpected exit, the crash reporter opens separately. Review the local log before sharing it. **Copy log and open GitHub** copies the log to the clipboard and opens a draft in the [JacaPlan issue tracker](https://github.com/Ryan6338/JacaPlan/issues/new). You choose what to paste and when to submit it.
