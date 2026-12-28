# MCP reference

JacaPlan MCP runs locally over standard I/O. It can read or edit explicitly configured saved projects. A separate mode connects to a desktop window you open with a session file. Start with a copy of [Field Kit Launch](../examples/parallel-tracks.jplan) and an MCP client you trust. The client can send plan contents to its configured service, so review the client's data handling before connecting work plans.

## Work on a saved plan

Build the server from the source root:

```sh
cargo build --locked -p jacaplan-mcp
```

Point your MCP client's local standard I/O configuration to the built executable. Substitute absolute paths. Use `jacaplan-mcp.exe` on Windows.

```json
{
  "mcpServers": {
    "jacaplan": {
      "command": "/path/to/jacaplan/target/debug/jacaplan-mcp",
      "args": ["--project", "demo=/path/to/scratch/demo.jplan"]
    }
  }
}
```

1. Call `list_projects` and confirm that the only connected project is your copy.
2. Call `list_tasks` with `{"project_id":"demo","limit":5}`. Use `get_project` with the same project ID for the project summary and revision.
3. For an edit, call `preview_changes` using the current revision and review the returned schedule effects. Call `apply_changes` with `project_id` and the returned `preview_id` only after accepting the preview. This writes the configured file. Reopen a desktop window displaying an earlier copy to read the new saved state.

A master can be registered using `--master <id>=<absolute-path.jmaster>`. Its children and pools affect reads and edits. Keep a complete, disposable directory for master experiments.

## Work in a desktop window

Build both:

```sh
cargo build --locked -p jacaplan -p jacaplan-mcp
```

Choose an absolute, unused session file path in a private directory. Replace the paths below with yours.

```sh
target/debug/jacaplan --mcp-session /path/to/private/session.json /path/to/scratch/demo.jplan
target/debug/jacaplan-mcp --help
```

Configure your client to launch `jacaplan-mcp` with `["--live-desktop","/path/to/private/session.json"]`. The desktop window shows **MCP enabled**.

With a fresh copy of Field Kit Launch open, try changing the Bench setup duration:

1. Call `get_live_state` and check that Field Kit Launch is open. Call `get_live_plan` with `{"task_ids":[2,7]}`. Task 2 is Bench setup and task 7 is Release to field. The release initially finishes at 17:00 on 15 January 2026.
2. Call `preview_live_changes` with the arguments below. Replace `REVISION_FROM_GET_LIVE_PLAN` with the returned revision. The preview reports the effects without changing the open plan.

   ```json
   {
     "expected_revision": "REVISION_FROM_GET_LIVE_PLAN",
     "operations": [
       { "op": "edit_task", "task": 2, "duration_minutes": 960 }
     ]
   }
   ```

3. If the preview matches your intent, call `apply_live_changes` with the `preview_id` it returned. Call `get_live_plan` again to check that Release to field now finishes at 17:00 on 16 January. The edit is open and unsaved. Review it in the desktop and save it there, or use **Undo** to restore the original schedule.

Start the desktop with `--mcp-gui-session` in place of `--mcp-session` when you want the client to work through the window's labelled controls and input queue.

## Protect the session

Treat the session descriptor as an access credential. Keep it out of source control, screenshots and shared folders. Close the MCP client and the desktop when finished. Avoid concurrent file edits and repeated writes after a timeout. If `stale_revision` occurs, read the plan again and build a new preview. If the desktop reports it is busy, finish the open edit or dialog before trying again. If no tools appear, test the executable with `--help` and confirm that paths are absolute and readable by the client.
