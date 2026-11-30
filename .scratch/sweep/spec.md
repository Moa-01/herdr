Status: ready-for-agent

# Sweep and restore

## Problem Statement

Agent sessions pile up in herdr. Every workspace keeps its Claude Code (or other agent) panes alive long after the work is done, each holding 0.5 to 1 GB of memory with its helper processes, plus the dev servers and shells that went with them. On a 16 GB Windows machine this keeps memory at 80%+ all the time. Closing them by hand means walking every workspace and tab, and it throws away the layout, so getting back to a project later means rebuilding its tabs, splits, agents and servers from memory.

## Solution

A **sweep** frees memory in one action. It ends every sweepable agent (any agent that is not working) across all workspaces except the one the user is in, and keeps each workspace in the sidebar.

- A workspace whose agents are all sweepable is reset to one fresh shell pane in the folder of the pane that was focused there. Everything else in it closes, dev servers included.
- A workspace with a working agent keeps the working agent and every non-agent pane. Only its sweepable agent panes close.
- Workspaces without agents, and the current workspace, are untouched.

Before closing anything, a sweep saves a **snapshot** per workspace on disk. A **restore** rebuilds the current workspace (or every swept workspace with `--all`) from its snapshot: tabs and splits come back, agents resume their sessions, and the commands that were running (such as `npm run dev`) run again. A snapshot is used once. Restoring deletes it, and the next sweep writes a new one.

Both actions show what they will do and ask for confirmation first. Both are available from a keybinding and from the CLI.

## User Stories

1. As a herdr user, I want one keybinding that ends all my finished agent sessions, so that I free memory without visiting every workspace.
2. As a herdr user, I want the sweep keybinding to be `prefix+backtick` by default, so that it is far from everyday keys and hard to hit by accident.
3. As a herdr user, I want a `herdr workspace sweep` CLI command, so that I can script or run a sweep outside the TUI.
4. As a herdr user, I want a confirmation that says how many workspaces, panes and agents a sweep will close, so that I never sweep by accident.
5. As a script author, I want `--yes` on the CLI to skip the confirmation, so that sweeps can run unattended.
6. As a herdr user, I want working agents never to be ended by a sweep, so that a running task is never interrupted.
7. As a herdr user, I want `--force` to also end working agents, so that I can reclaim everything when I really mean it.
8. As a herdr user, I want the workspace I am in left completely untouched, so that my current work and this session survive the sweep.
9. As a herdr user, I want every workspace to stay in the sidebar after a sweep, so that my list of projects stays intact.
10. As a herdr user, I want a fully swept workspace reduced to one fresh shell pane, so that it holds almost no memory but is ready to use.
11. As a herdr user, I want that fresh pane to open in the folder of the pane that was focused there, so that I land in the project root I work from.
12. As a herdr user, I want dev servers and other processes in a fully swept workspace closed too, so that the sweep frees all the memory that workspace was using.
13. As a herdr user, I want a workspace with a working agent to lose only its sweepable agent panes, so that servers the working agent may rely on keep running.
14. As a herdr user, I want servers an agent started itself to be kept along with that working agent, so that its task keeps its environment.
15. As a herdr user, I want workspaces with no agents left alone, so that a workspace running only a database or server I started is not disturbed.
16. As a herdr user, I want `--workspace` to limit a sweep to one workspace, so that I can clean up a single project.
17. As a herdr user, I want agents asked to exit gracefully first and force-closed only if they do not exit within about two seconds, so that agents shut down cleanly when they can and stuck ones still go away.
18. As a herdr user, I want a snapshot of each swept workspace saved before anything closes, so that I can get the workspace back later.
19. As a herdr user, I want the snapshot to keep the tabs, tab names, splits and their sizes, and the folders, so that restore rebuilds the layout as it was.
20. As a herdr user, I want the snapshot to keep each agent's session reference, so that restore can resume the exact conversation.
21. As a herdr user, I want the snapshot to keep the command each non-agent pane was running, so that restore can start my dev servers again.
22. As a herdr user, I want snapshots stored on disk, so that they survive a herdr restart or a reboot.
23. As a herdr user, I want a second sweep of a workspace I have not restored to merge into its existing snapshot, so that no sweep loses a layout I never restored.
24. As a herdr user, I want a `herdr workspace restore` command that rebuilds the workspace I am in, so that I can pick a project back up in one step.
25. As a herdr user, I want `herdr workspace restore --all` to rebuild every swept workspace, so that I can bring everything back at once.
26. As a herdr user, I want a restore keybinding (`prefix+shift+backtick`), so that restore sits next to sweep.
27. As a herdr user, I want the restore confirmation to list the commands it will run, so that no server starts by surprise.
28. As a herdr user, I want restored agents resumed with their own resume command (for example `claude --resume <id>`), so that I continue the same conversation.
29. As a herdr user, I want agents with no session reference started fresh in the same folder with a note saying the old conversation could not be resumed, so that the layout still comes back working and I know why the context is gone.
30. As a herdr user, I want restore to rebuild the layout around the kept pane when I have not used the workspace since the sweep, so that it looks exactly as before.
31. As a herdr user, I want restore to add the restored tabs next to any tabs I opened since the sweep, so that my newer work is not touched.
32. As a herdr user, I want panes closed by a partial sweep to come back as splits in the tabs they were in, or as a new tab if that tab is gone, so that a partly swept workspace returns to its shape.
33. As a herdr user, I want the snapshot deleted from disk as soon as it is restored, so that snapshots never go stale or pile up.
34. As a herdr user, I want a restore that partly fails to still rebuild everything else and show the error and the resume command in the failed pane, so that one deleted session does not block the rest and I can retry by hand.
35. As a herdr user, I want restore in a workspace with no snapshot to say so plainly, so that I know there is nothing to bring back.
36. As a herdr user, I want a sweep with nothing to sweep to say so and change nothing, so that an accidental press is harmless.
37. As a herdr user, I want the sweep and restore keybindings configurable under `[keys]`, so that I can move them like any other action.
38. As an API client author, I want `workspace.sweep` and `workspace.restore` socket methods with a dry-run option, so that tools can preview and run sweeps the same way the TUI does.

## Implementation Decisions

- **Domain terms** follow `GLOSSARY.md`: sweep, sweepable agent, snapshot, restore.
- **Sweepable agent**: a pane with a detected or reported agent whose status is idle, done, blocked or unknown. Working agents are never swept unless the request is forced.
- **Workspace classes** decided per workspace at sweep time:
  - current workspace: untouched;
  - no agent panes: untouched;
  - all agent panes sweepable: full sweep (every tab and pane closes, one fresh shell pane opens in the focused pane's folder);
  - at least one working agent: partial sweep (only sweepable agent panes close).
- **New socket API methods** `workspace.sweep` and `workspace.restore`, appended as new methods per the protocol rules (no changes to frozen codecs). Both accept `dry_run`. Sweep accepts `force` and an optional workspace target. Restore accepts an optional workspace target and `all`. A dry run returns the plan: affected workspaces, panes to close, agents to end, and for restore the commands to run. The real call returns the same shape describing what happened.
- **Single code path**: the keybinding and the CLI both call the dry run, show the confirmation, then make the real call. No TUI-only logic: the plan and the outcome live in server state and the API.
- **Ending agents**: for each agent pane being closed, send the agent's graceful exit input first, wait up to about two seconds for the agent to leave the pane, then close the pane through the existing pane close path, which already shuts down its process tree in stages. No new platform kill helper.
- **Full sweep mechanics**: open the fresh pane first, then close every other pane, so the workspace is never empty and never closes.
- **Snapshot format** reuses the existing session persistence shapes (workspace, tab, pane and layout snapshots, including agent session and resume data). One addition per pane: the foreground command argv of a non-agent pane, captured from the pane's foreground job at sweep time. For a partial sweep the snapshot records which tab each closed pane came from and its place in that tab's split tree.
- **Snapshot storage**: one file per swept workspace in herdr's data directory, next to `session.json`, keyed by workspace id. Writing a snapshot for a workspace that already has one merges the newly closed tabs and panes into it. Restore deletes the file once the rebuild has been attempted, whether or not every pane succeeded.
- **Restore mechanics**: rebuild tabs and splits from the snapshot. Agent panes resume through the existing pending agent resume machinery (the same one used after a server restart). Panes with a captured command re-run it in their folder. Agents without a session reference start fresh with their launch command and get a one-line note in the pane. If the workspace still holds only the kept fresh pane, the original layout is rebuilt around it; otherwise the restored tabs are added after the existing ones. Partial-sweep panes go back into their original tab as splits when that tab still exists, otherwise into a new tab.
- **Keybindings**: `keys.sweep_workspaces` (default `prefix+backtick`) and `keys.restore_workspace` (default `prefix+shift+backtick`), wired like existing actions such as `clear_pane`, and listed in keybinding help.
- **CLI**: `herdr workspace sweep [--workspace <id>] [--force] [--yes]` and `herdr workspace restore [--all] [--yes]`. Without `--yes` the CLI prints the plan and asks for confirmation on the terminal.
- **Docs**: the configuration and CLI reference pages under the docs site gain the two actions. Per the repo rules, the changelog files are not edited by feature work.

## Testing Decisions

- Good tests check behaviour through the public seams only: what the API returns and what workspaces, tabs, panes and snapshots look like afterwards. They do not reach into helper functions or private state.
- **Seam 1, the API**: `workspace.sweep` and `workspace.restore` handlers on an in-memory app state built with the existing test constructor, with agents placed in panes and their states set the way the existing agent API tests do. Cases: each workspace class; current workspace untouched; working agents kept; `force`; dry run changes nothing and matches the real run; fresh pane folder; snapshot contents; restore into an untouched workspace, into a used workspace, and for a partial sweep; restore with no snapshot; nothing to sweep.
- **Seam 2, the snapshot store**: save, merge on a second sweep, load, delete after restore, against a temporary directory, following the existing `session.json` persistence tests.
- No real PTYs in tests, per repo rules. Real process shutdown, graceful exit timing and real `claude --resume` are checked once by hand on Windows after the CI build.
- Prior art: the agent API tests, the agent suspend tests, the pane close tests, and the persistence io tests.

## Out of Scope

- Automatic sweeps on a timer or memory threshold.
- Per-agent memory display in the agent panel.
- Sweeping across remote machines or other herdr sessions.
- Keeping more than one snapshot generation per workspace beyond the merge rule.
- Detecting which dev servers a working agent depends on beyond the pane-level rule.

## Further Notes

- The motivating case is a 15.6 GB Windows machine where seven forgotten Claude Code sessions plus helpers held 3 to 5 GB.
- Delivery order: sweep without snapshots first (usable on its own), then snapshots, then restore.
