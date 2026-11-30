# 06: Restore keybinding

**What to build:** pressing `prefix+shift+backtick` in the TUI shows a confirm prompt listing what will be restored and which commands will run (from the `workspace.restore` dry run), then restores the current workspace. Configurable as `keys.restore_workspace`.

**Blocked by:** 02 (Sweep keybinding), 04 (Restore from the CLI).

**Status:** ready-for-agent

- [ ] Default binding `prefix+shift+backtick`, rebindable under `[keys]`, listed in keybinding help
- [ ] Confirm prompt lists the commands; no means nothing changes
- [ ] No snapshot shows a short message instead of a prompt
- [ ] Configuration and CLI reference docs list the action and command
