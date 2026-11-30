# 05: Restoring partly swept workspaces

**What to build:** restoring a workspace that was partly swept (it had a working agent) puts each closed pane back as a split in the tab it came from, at its recorded split position, or into a new tab if that tab no longer exists.

**Blocked by:** 04 (Restore from the CLI).

**Status:** ready-for-agent

- [ ] Panes return into their original tab when it still exists
- [ ] Panes whose tab is gone come back together in a new tab with their recorded layout
- [ ] Panes that stayed through the sweep are not moved or restarted
