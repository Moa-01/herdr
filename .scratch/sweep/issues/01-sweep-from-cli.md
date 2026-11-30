# 01: Sweep from the CLI

**What to build:** `herdr workspace sweep [--workspace <id>] [--force] [--yes]` ends every sweepable agent across workspaces (see spec `.scratch/sweep/spec.md`), through a new `workspace.sweep` socket API method that supports `dry_run`. The CLI runs the dry run, prints the plan (workspaces, panes to close, agents to end) and asks for confirmation unless `--yes`. No snapshots yet.

**Blocked by:** None (can start immediately).

**Status:** ready-for-agent

- [ ] The current workspace and workspaces without agent panes are untouched
- [ ] A workspace whose agents are all sweepable ends with exactly one fresh shell pane in the folder of the pane that was focused there; all its other tabs and panes are closed
- [ ] A workspace with a working agent loses only its sweepable agent panes; the working agent and every non-agent pane stay
- [ ] `--force` treats working agents as sweepable
- [ ] `--workspace` limits the sweep to that workspace
- [ ] Agent panes get the agent's graceful exit input first, then are closed through the existing pane close path after about two seconds if still running
- [ ] `dry_run` returns the same plan the real call executes and changes nothing
- [ ] A sweep with nothing to sweep reports that and changes nothing
- [ ] Without `--yes` the CLI asks for confirmation and aborts on anything but yes
- [ ] New method is appended per the protocol rules; tests cover each workspace class at the API seam
