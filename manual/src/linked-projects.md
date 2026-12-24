# Linked projects

Use a master project when schedules need to stay in separate files but a cross-project dependency or pool affects their dates. Save each child as a native plan first. Keep a working copy of the master and children together so you can test a move before changing anyone else's files.

Open **File → Master project…**, attach the children and inspect their dates and any external predecessor links. If a child moved, resolve the missing path before relying on the schedule. Cross-project links and shared resources can reschedule work in another child. Close other editors before saving changes that affect multiple files. Use **External predecessors…** in a saved local plan to review links when working outside the master.

A `.jmaster` identifies related plan files. Share the children along with it, preserving their relative layout where applicable. For a single linked project that needs portable dates, create and verify a standalone export where offered.
