# 04: Restore from the CLI

**What to build:** `herdr workspace restore [--all] [--yes]` rebuilds the current workspace (or every swept workspace with `--all`) from its snapshot through a new `workspace.restore` socket API method with `dry_run`. The confirmation lists the commands that will run. Covers fully swept workspaces.

**Blocked by:** 03 (Snapshot on sweep).

**Status:** ready-for-agent

- [ ] If the workspace still holds only the kept fresh pane, the original layout is rebuilt around it; otherwise restored tabs are added after the existing ones
- [ ] Agent panes resume through the existing pending agent resume machinery
- [ ] Non-agent panes re-run their captured command in their folder
- [ ] Agents without a session reference start fresh with their launch command and show a one-line note in the pane
- [ ] A pane that fails to restore shows the error and its resume command; the rest still restores
- [ ] The snapshot file is deleted once restore has been attempted
- [ ] No snapshot: restore says so and changes nothing
- [ ] Dry run lists the panes and commands and changes nothing
