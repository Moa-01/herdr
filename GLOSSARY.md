# herdr fork

Terms specific to this fork's features, layered on herdr's workspaces, tabs, panes and agents.

## Language

**Sweep**:
A one-shot cleanup that ends sweepable agents across workspaces to free memory, leaving working agents and the current workspace alone.
_Avoid_: close-others, kill all, reset

**Sweepable agent**:
An agent whose status is anything other than working (idle, done, blocked or unknown).
_Avoid_: idle agent (clashes with the idle status), stale agent

**Snapshot**:
The saved shape of what a sweep closed in one workspace: tabs, splits, folders, and each pane's agent session or running command. A workspace has at most one, and it is used up by a restore.
_Avoid_: backup, save, session

**Restore**:
Rebuilding a swept workspace from its snapshot, resuming agents and re-running commands, then discarding the snapshot.
_Avoid_: undo, unsweep, reload
