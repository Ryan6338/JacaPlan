# Linked projects

Use a master project when schedules need to stay in separate files but a cross-project dependency or pool affects their dates. Save each child as a native plan first. Keep a working copy of the master and children together so you can test a move before changing anyone else's files.

Open **File → Master project…** and use **Link project…** on the **Projects** tab to attach each child. Select a child to inspect its schedule or use **Relink file…** to replace its stored path. If a child moved, resolve the missing path before relying on the schedule. Cross-project links and shared resources can reschedule work in another child. Close other editors before saving changes that affect multiple files. Use **External predecessors…** in a saved local plan to review links when working outside the master.

Use **Dependencies** to choose a predecessor and a successor from different child plans and check the result of the link. In the example, the field team’s release milestone depends on Validate kit finishing in Kit assembly.

<figure class="app-figure">
  <a href="images/linked-projects/dependencies.png">
    <img src="images/linked-projects/dependencies.png" width="1032" height="338" alt="Master project Dependencies tab with a satisfied finish-to-start link from Kit assembly to the field team.">
    <span>View full size</span>
  </a>
  <figcaption>
    <ul>
      <li><b>A</b><span><strong>Dependencies</strong> Open the list of links between child plans.</span></li>
      <li><b>B</b><span><strong>Link controls</strong> Choose the predecessor, successor and dependency type.</span></li>
      <li><b>C</b><span><strong>Result</strong> Check the link type and whether the schedule satisfies it.</span></li>
    </ul>
  </figcaption>
</figure>

A `.jmaster` identifies related plan files. Share the children along with it, preserving their relative layout where applicable. For a single linked project that needs portable dates, create and verify a standalone export where offered.
