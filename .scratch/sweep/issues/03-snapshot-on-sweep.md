# 03: Snapshot on sweep

**What to build:** every sweep saves a snapshot of what it closed in each swept workspace, on disk next to `session.json`, one file per workspace id, before anything closes. It reuses the existing session persistence shapes plus the foreground command argv of non-agent panes, and records for partial sweeps which tab and split position each closed pane came from.

**Blocked by:** 01 (Sweep from the CLI).

**Status:** ready-for-agent

- [ ] A full sweep writes the workspace's tabs, tab names, splits and ratios, folders, agent session and resume data, and non-agent pane commands
- [ ] A partial sweep writes only the closed panes with their original tab and split position
- [ ] Sweeping a workspace that already has a snapshot merges the new closures into it
- [ ] A dry run writes nothing
- [ ] Store tests (save, merge, load, delete) run against a temporary directory
