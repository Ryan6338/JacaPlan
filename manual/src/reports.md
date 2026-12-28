# Reports and templates

The **Reports** tab builds page layouts with metrics, charts, tables, and commentary from the plan. Pick a saved report in the toolbar to open it. The page canvas shows the layout and the **Sections** list gives direct access to the elements on that page.

<figure class="app-figure">
  <a href="images/reports/overview.png">
    <img src="images/reports/overview.png" width="1252" height="706" alt="Reports tab in the Orchard sample with callouts for the report picker, page canvas and Sections list.">
    <span>View full size</span>
  </a>
  <figcaption>
    <ul>
      <li><b>A</b><span><strong>Report picker</strong> Switch between reports saved in this plan.</span></li>
      <li><b>B</b><span><strong>Page canvas</strong> Compose the report from cards, charts and tables.</span></li>
      <li><b>C</b><span><strong>Sections list</strong> Select or open the properties of a section.</span></li>
    </ul>
  </figcaption>
</figure>

## Choose a starting report

Choose **New report…** for a delivery, capacity or budget preset, or start from a blank page. Presets create editable sections. Check the report title, status date, table scope, chart measures and baseline before sharing.

A report is saved in the native plan. Use **Organizer…** to copy a report from another plan. A copied report still needs the receiving plan to have the fields, baseline and data the report expects. Use **File → Export → Project template…** for a reusable project starting point. Use **File → New from template…** to check which plan data was copied.

If a report is empty, confirm that its filters match the current rows and that its date range includes planned or actual work. Check saved settings before creating a replacement.

<figure class="app-figure app-figure--side">
  <a href="images/reports/new.png">
    <img src="images/reports/new.png" width="642" height="570" alt="New report dialog with the Template field and editable report name.">
    <span>View full size</span>
  </a>
  <figcaption>
    <ul>
      <li><b>A</b><span><strong>Choose a template</strong> Start with a report suited to your audience.</span></li>
      <li><b>B</b><span><strong>Report name</strong> Give the new report a clear title.</span></li>
      <li><b>C</b><span><strong>Budget templates</strong> Cost overview, Procurement overview and Cash flow are available.</span></li>
    </ul>
  </figcaption>
</figure>

## Edit a report page

Right-click an empty spot on the page and choose a section type. Over an existing section, right-click and open **Add section**. JacaPlan looks for free space near the pointer. If the page is full, the new section appears in front of the others at the clicked spot, shifted inside the page edges if needed. **Add section** on the toolbar uses the top-left corner when the page is full.

Right-click a section on the page or in the **Sections** list to format, duplicate, reorder or remove it. On the page, right-click a table cell, data point or chart label for options specific to that item.

Double-click a section to open its properties in a separate window. You can move or resize it to keep the report in view. Use **Content** for the title, text or data, **Appearance** for formatting and **Layout** for size, position and layer order. The page preview highlights the section as you adjust it. Double-clicking a cell, data point or label opens its own tab alongside the section settings.

When you open another editor inside properties, **Apply** returns you to the draft. Choose **Apply** in the properties window to commit the draft in one undo step, or **Cancel** to discard it. If you close the properties window with a draft open, **Save Changes?** lets you save it, discard it or keep editing. Save the plan to keep the applied changes when you reopen it.

<figure class="app-figure">
  <a href="images/reports/sections.png">
    <img src="images/reports/sections.png" width="1156" height="678" alt="The Add section menu is open beside the list of sections in the report designer.">
    <span>View full size</span>
  </a>
  <figcaption>
    <ul>
      <li><b>A</b><span><strong>Add section</strong> Insert a metric, chart, table, text, picture or specialised section.</span></li>
      <li><b>B</b><span><strong>Sections list</strong> Open, reorder or format sections from the page or list.</span></li>
    </ul>
  </figcaption>
</figure>

## Review procurement and the project budget

Under **Budget review**, choose **Procurement overview** for forecast, saved budget, variance, the three purchasing stages and value-weighted progress. The chart compares cumulative forecast, baseline and actual purchases. Set the baseline slot on each comparison card and chart when using a numbered baseline. The default is the first slot.

**Cost overview** includes the BOM in the project forecast. Project actuals include received purchases. Project remaining cost includes both scheduled and committed purchases. Project scheduled cost is the full forecast across all stages. The project budget and earned value include purchases from the same baseline slot. The phase table, individual tasks and resource reports keep their own work and costs. Enter each purchase in the BOM only once and avoid duplicating the amount in a task fixed cost or resource assignment.

Page two of a new **Cash flow** report compares the project forecast with its baseline and shows procurement by period. With a project-wide cash flow chart selected, choose **Costs → Whole project**, **Procurement only** or **Excluding procurement**. Use two charts with the latter two choices for a split view. Planned purchases appear on their planned order date or calculated release date. As orders and receipts are entered, the live forecast moves to the applicable date. The baseline stays on the dates captured. Actual chart values respect the report status date.

After saving a lead time simulation, add **Procurement availability** to show P50, P80 and P90 delivery dates in a report. Rerun and save after changes to the schedule or risk inputs.

<figure class="app-figure">
  <a href="images/reports/budget.png">
    <img src="images/reports/budget.png" width="724" height="527" alt="Purchasing review showing forecast, baseline and variance cards above the cumulative procurement chart.">
    <span>View full size</span>
  </a>
  <figcaption>
    <ul>
      <li><b>A</b><span><strong>Forecast and baseline</strong> The comparison also shows the procurement variance.</span></li>
      <li><b>B</b><span><strong>Purchasing stages</strong> Review scheduled, committed and actual purchase costs.</span></li>
      <li><b>C</b><span><strong>Spend over time</strong> The chart compares cumulative amounts across dates.</span></li>
    </ul>
  </figcaption>
</figure>

## Preview and export

Use **Preview** to check the pages without editing controls. Review titles, date ranges, legends, page breaks and the data scope. Toggle **Preview** again to revise the report. Choose **Export PDF…** to save a shareable copy of the report. Save the native plan to keep the report layout editable.

<figure class="app-figure">
  <a href="images/reports/preview.png">
    <img src="images/reports/preview.png" width="987" height="684" alt="Reports preview with the editing panels hidden and callouts for Preview, page navigation and Export PDF.">
    <span>View full size</span>
  </a>
  <figcaption>
    <ul>
      <li><b>A</b><span><strong>Page navigation</strong> Check each page before creating the PDF.</span></li>
      <li><b>B</b><span><strong>Preview</strong> Preview mode hides the editing panels.</span></li>
      <li><b>C</b><span><strong>Export PDF</strong> Save the report as a shareable file.</span></li>
    </ul>
  </figcaption>
</figure>
