# 02: Sweep keybinding

**What to build:** pressing `prefix+backtick` in the TUI shows a confirm prompt such as "Sweep 4 workspaces: close 9 panes, end 6 agents?" (from the `workspace.sweep` dry run) and runs the sweep on yes. Configurable as `keys.sweep_workspaces`.

**Blocked by:** 01 (Sweep from the CLI).

**Status:** ready-for-agent

- [ ] Default binding `prefix+backtick`, rebindable under `[keys]`, listed in keybinding help
- [ ] Confirm prompt shows the dry-run counts; no means nothing changes
- [ ] Nothing to sweep shows a short message instead of a prompt
- [ ] Configuration and CLI reference docs list the action and command
