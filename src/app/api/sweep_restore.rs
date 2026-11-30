//! `workspace.restore`: rebuild swept workspaces from their sweep snapshots.

use std::collections::HashMap;
use std::path::Path;

use bytes::Bytes;

use crate::api::schema::{
    ResponseResult, WorkspaceRestoreEntry, WorkspaceRestoreMode, WorkspaceRestorePane,
    WorkspaceRestorePaneKind, WorkspaceRestoreParams,
};
use crate::app::App;
use crate::layout::PaneId;
use crate::persist::{PaneSnapshot, WorkspaceSnapshot};

use super::responses::{encode_error, encode_success};

/// One workspace the restore will rebuild.
struct PlannedRestore {
    ws_idx: usize,
    snapshot: WorkspaceSnapshot,
    /// (tab index, snapshot pane id) of each pane in `entry.panes`.
    sources: Vec<(usize, u32)>,
    entry: WorkspaceRestoreEntry,
}

impl App {
    pub(super) fn handle_workspace_restore(
        &mut self,
        id: String,
        params: WorkspaceRestoreParams,
    ) -> String {
        let Some(dir) = self.sweep_snapshot_dir.clone() else {
            return encode_error(
                id,
                "snapshot_unavailable",
                "sweep snapshots are not available",
            );
        };
        let targets: Vec<usize> = if params.all {
            (0..self.state.workspaces.len()).collect()
        } else {
            let target = match params.workspace_id.as_deref() {
                Some(workspace_id) => self
                    .parse_workspace_id(workspace_id)
                    .filter(|index| self.state.workspaces.get(*index).is_some()),
                None => self.state.active,
            };
            let Some(target) = target else {
                return encode_error(
                    id,
                    "workspace_not_found",
                    format!(
                        "workspace {} not found",
                        params.workspace_id.as_deref().unwrap_or("(current)")
                    ),
                );
            };
            vec![target]
        };
        let mut plan: Vec<_> = targets
            .iter()
            .filter_map(|ws_idx| self.plan_workspace_restore(&dir, *ws_idx))
            .collect();
        if plan.is_empty() && !params.all {
            return encode_error(
                id,
                "snapshot_not_found",
                format!(
                    "workspace {} has no sweep snapshot to restore",
                    self.public_workspace_id(targets[0])
                ),
            );
        }
        if !params.dry_run {
            for planned in &mut plan {
                self.execute_workspace_restore(&dir, planned);
            }
            self.schedule_session_save();
            self.sync_pending_agent_resume_deadline(std::time::Instant::now());
        }
        encode_success(
            id,
            ResponseResult::WorkspaceRestore {
                dry_run: params.dry_run,
                workspaces: plan.into_iter().map(|planned| planned.entry).collect(),
            },
        )
    }

    fn plan_workspace_restore(&self, dir: &Path, ws_idx: usize) -> Option<PlannedRestore> {
        let workspace_id = self.public_workspace_id(ws_idx);
        let mut snapshot = crate::persist::load_sweep_snapshot(dir, &workspace_id)?.workspace;
        let full_sweep = snapshot
            .tabs
            .iter()
            .all(|tab| crate::persist::layout_panes(&tab.layout).len() == tab.panes.len());
        crate::persist::keep_closed_panes(&mut snapshot);
        let ws = self.state.workspaces.get(ws_idx)?;
        // Only the pane a full sweep kept is left: rebuild the original tabs around it.
        let mode = match ws.tabs.as_slice() {
            [tab]
                if full_sweep
                    && tab.layout.pane_ids().len() == 1
                    && !self.pane_holds_agent(tab.root_pane) =>
            {
                WorkspaceRestoreMode::Rebuild
            }
            _ => WorkspaceRestoreMode::Append,
        };
        let mut sources = Vec::new();
        let mut panes = Vec::new();
        for (tab_idx, tab) in snapshot.tabs.iter().enumerate() {
            for raw in crate::persist::layout_panes(&tab.layout) {
                if let Some(pane) = tab.panes.get(&raw) {
                    sources.push((tab_idx, raw));
                    panes.push(planned_pane(pane));
                }
            }
        }
        Some(PlannedRestore {
            ws_idx,
            snapshot,
            sources,
            entry: WorkspaceRestoreEntry {
                workspace_id,
                label: self.workspace_info(ws_idx).label,
                mode,
                panes,
            },
        })
    }

    /// Rebuilds one planned workspace. The snapshot is deleted once the
    /// attempt is made; panes that fail show their error and command.
    fn execute_workspace_restore(&mut self, dir: &Path, planned: &mut PlannedRestore) {
        let notes: HashMap<(usize, u32), String> = planned
            .sources
            .iter()
            .zip(&planned.entry.panes)
            .filter_map(|(source, pane)| Some((*source, pane.note.clone()?)))
            .collect();
        let (rows, cols) = self.state.new_pane_size(crate::ui::NewPanePlacement::Alone);
        let restored = crate::persist::restore_sweep_workspace(
            &planned.snapshot,
            &notes,
            rows,
            cols,
            self.state.pane_scrollback_limit_bytes,
            crate::pane::PaneShellConfig::new(&self.state.default_shell, self.state.shell_mode),
            self.event_tx.clone(),
            self.render_notify.clone(),
            self.render_dirty.clone(),
        );
        if let Err(err) = crate::persist::delete_sweep_snapshot(dir, &planned.entry.workspace_id) {
            tracing::warn!(workspace_id = %planned.entry.workspace_id, err = %err,
                "restore could not delete the sweep snapshot");
        }
        let Some((workspace, terminals, runtimes)) = restored else {
            for pane in &mut planned.entry.panes {
                pane.error = Some("the pane could not be rebuilt".into());
            }
            return;
        };
        // Restored panes keep their public numbers; find each one by it.
        let by_number: HashMap<usize, PaneId> = workspace
            .public_pane_numbers
            .iter()
            .map(|(pane_id, number)| (*number, *pane_id))
            .collect();
        let new_ids: Vec<Option<PaneId>> = planned
            .sources
            .iter()
            .map(|(_, raw)| {
                let number = planned.snapshot.public_pane_numbers.get(raw)?;
                by_number.get(number).copied()
            })
            .collect();
        let active = workspace.active_tab;
        for terminal in terminals {
            self.state.terminals.insert(terminal.id.clone(), terminal);
        }
        for (terminal_id, runtime) in runtimes {
            runtime.apply_host_terminal_theme(self.state.host_terminal_theme);
            self.terminal_runtimes.insert(terminal_id, runtime);
        }
        let ws_idx = planned.ws_idx;
        let ws = &mut self.state.workspaces[ws_idx];
        let at = match planned.entry.mode {
            WorkspaceRestoreMode::Rebuild => 0,
            WorkspaceRestoreMode::Append => ws.tabs.len(),
        };
        let tabs = ws.adopt_restored_tabs(workspace, at);
        if planned.entry.mode == WorkspaceRestoreMode::Rebuild {
            ws.switch_tab(at + active);
        }
        for tab_idx in tabs {
            for pane_id in self.state.workspaces[ws_idx].tabs[tab_idx]
                .layout
                .pane_ids()
            {
                self.state.remove_alias_shadowed_by_new_pane(pane_id);
            }
            self.emit_tab_created_events(ws_idx, tab_idx);
        }
        for (pane, new_id) in planned.entry.panes.iter_mut().zip(new_ids) {
            let Some(new_id) = new_id else {
                pane.error = Some("the pane could not be rebuilt".into());
                continue;
            };
            pane.pane_id = self.public_pane_id(ws_idx, new_id);
            self.start_restored_pane(new_id, pane);
        }
    }

    /// Shows a restored pane's error with the command that would bring it
    /// back, or types its command into its shell.
    fn start_restored_pane(&mut self, pane_id: PaneId, pane: &mut WorkspaceRestorePane) {
        let Some(terminal_id) = self
            .find_pane(pane_id)
            .map(|(_, state)| state.attached_terminal_id.clone())
        else {
            return;
        };
        let Some(terminal) = self.state.terminals.get_mut(&terminal_id) else {
            return;
        };
        if let Some(error) = terminal.restore_error.clone() {
            if let Some(command) = &pane.command {
                terminal.restore_error = Some(format!(
                    "{error}\nTo start it by hand, run in {}: {command}",
                    pane.cwd
                ));
            }
            pane.error = Some(error);
            return;
        }
        if !matches!(
            pane.kind,
            WorkspaceRestorePaneKind::Command | WorkspaceRestorePaneKind::AgentFresh
        ) {
            return;
        }
        let (Some(command), Some(runtime)) =
            (&pane.command, self.terminal_runtimes.get(&terminal_id))
        else {
            return;
        };
        if let Err(err) = runtime.try_send_bytes(Bytes::from(format!("{command}\r"))) {
            pane.error = Some(format!("could not type the command: {err}"));
        }
    }
}

/// What restoring `pane` will start, as listed in the plan.
fn planned_pane(pane: &PaneSnapshot) -> WorkspaceRestorePane {
    let (kind, argv, note) = if let Some(plan) = crate::persist::sweep_pane_resume_plan(pane) {
        (WorkspaceRestorePaneKind::AgentResume, Some(plan.argv), None)
    } else if let Some(agent) = &pane.swept_agent {
        // ponytail: an agent typed into a shell has no recorded argv; its label
        // is its command for the bundled agents.
        let argv = pane
            .launch_argv
            .clone()
            .unwrap_or_else(|| vec![agent.clone()]);
        let note = format!("herdr: no saved {agent} session to resume, started a new one");
        (WorkspaceRestorePaneKind::AgentFresh, Some(argv), Some(note))
    } else if let Some(argv) = &pane.command_argv {
        (WorkspaceRestorePaneKind::Command, Some(argv.clone()), None)
    } else {
        (WorkspaceRestorePaneKind::Shell, None, None)
    };
    WorkspaceRestorePane {
        kind,
        cwd: pane.cwd.display().to_string(),
        command: argv.and_then(|argv| crate::app::agent_resume::shell_command_from_argv(&argv)),
        note,
        pane_id: None,
        error: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::schema::{SuccessResponse, TabCreateParams, WorkspaceSweepParams};
    use crate::app::Mode;
    use crate::config::Config;
    use crate::detect::{Agent, AgentState};
    use crate::workspace::Workspace;
    use ratatui::layout::Direction;

    fn app_with(workspaces: Vec<Workspace>) -> App {
        let (_api_tx, api_rx) = tokio::sync::mpsc::unbounded_channel();
        let mut app = App::new(
            &Config::default(),
            crate::app::AppPolicy::TEST,
            None,
            api_rx,
            crate::api::EventHub::default(),
        );
        app.state.workspaces = workspaces;
        app.state.ensure_test_terminals();
        app.state.active = Some(0);
        app.state.selected = 0;
        app.state.mode = Mode::Terminal;
        // A shell that stays up, so restore can type commands into it.
        app.state.default_shell = if cfg!(windows) {
            "C:\\Windows\\System32\\cmd.exe"
        } else {
            "/bin/cat"
        }
        .into();
        app.state.shell_mode = crate::config::ShellModeConfig::NonLogin;
        app.sweep_snapshot_dir = Some(std::env::temp_dir().join(format!(
            "herdr-restore-api-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        )));
        let cwd = std::env::temp_dir();
        for terminal in app.state.terminals.values_mut() {
            terminal.cwd = cwd.clone();
        }
        app
    }

    fn terminal(app: &mut App, pane_id: PaneId) -> &mut crate::terminal::TerminalState {
        let terminal_id = app
            .find_pane(pane_id)
            .unwrap()
            .1
            .attached_terminal_id
            .clone();
        app.state.terminals.get_mut(&terminal_id).unwrap()
    }

    fn set_agent(app: &mut App, pane_id: PaneId, state: AgentState) {
        terminal(app, pane_id).set_detected_state(Some(Agent::Claude), state);
    }

    fn dir(app: &App) -> std::path::PathBuf {
        app.sweep_snapshot_dir.clone().unwrap()
    }

    fn sweep_and_settle(app: &mut App) {
        app.handle_workspace_sweep("sweep".into(), WorkspaceSweepParams::default());
        app.close_due_sweep_panes(std::time::Instant::now() + std::time::Duration::from_secs(3));
    }

    fn edit_snapshot(app: &App, workspace_id: &str, edit: impl FnOnce(&mut WorkspaceSnapshot)) {
        let mut snapshot = crate::persist::load_sweep_snapshot(&dir(app), workspace_id).unwrap();
        edit(&mut snapshot.workspace);
        crate::persist::delete_sweep_snapshot(&dir(app), workspace_id).unwrap();
        crate::persist::merge_sweep_snapshot(&dir(app), workspace_id, snapshot).unwrap();
    }

    struct Swept {
        app: App,
        workspace_id: String,
        active_tab_name: Option<String>,
        fresh_agent: u32,
    }

    /// Workspace 1 had tab "work" (an agent with a saved session split with a
    /// shell running `npm run dev`) and tab "second" (an agent without a
    /// session). A full sweep has run, leaving only its fresh pane.
    fn swept() -> Swept {
        let mut idle = Workspace::test_new("idle");
        let shell = idle.test_split(Direction::Horizontal);
        idle.tabs[0].set_custom_name("work".into());
        let second = idle.test_add_tab(Some("second"));
        let fresh_agent = idle.tabs[second].root_pane;
        let resumed = idle.tabs[0].root_pane;
        let active_tab_name = idle.tabs[idle.active_tab].custom_name.clone();
        let mut app = app_with(vec![Workspace::test_new("current"), idle]);
        set_agent(&mut app, resumed, AgentState::Idle);
        terminal(&mut app, resumed).persisted_agent_session =
            Some(crate::agent_resume::PersistedAgentSession {
                source: "herdr:claude".into(),
                agent: "claude".into(),
                session_ref: crate::agent_resume::AgentSessionRef {
                    kind: crate::agent_resume::AgentSessionRefKind::Id,
                    value: "session-1".into(),
                },
            });
        set_agent(&mut app, fresh_agent, AgentState::Idle);
        let workspace_id = app.public_workspace_id(1);
        sweep_and_settle(&mut app);
        edit_snapshot(&app, &workspace_id, |ws| {
            ws.tabs[0].panes.get_mut(&shell.raw()).unwrap().command_argv =
                Some(vec!["npm".into(), "run".into(), "dev".into()]);
        });
        Swept {
            app,
            workspace_id,
            active_tab_name,
            fresh_agent: fresh_agent.raw(),
        }
    }

    fn restore(
        app: &mut App,
        params: WorkspaceRestoreParams,
    ) -> Result<(bool, Vec<WorkspaceRestoreEntry>), String> {
        let response = app.handle_workspace_restore("req".into(), params);
        let Ok(success) = serde_json::from_str::<SuccessResponse>(&response) else {
            return Err(response);
        };
        let ResponseResult::WorkspaceRestore {
            dry_run,
            workspaces,
        } = success.result
        else {
            panic!("expected restore result: {response}");
        };
        Ok((dry_run, workspaces))
    }

    fn of(workspace_id: &str, dry_run: bool) -> WorkspaceRestoreParams {
        WorkspaceRestoreParams {
            workspace_id: Some(workspace_id.into()),
            all: false,
            dry_run,
        }
    }

    fn kinds_and_commands(
        entry: &WorkspaceRestoreEntry,
    ) -> Vec<(WorkspaceRestorePaneKind, Option<String>)> {
        entry
            .panes
            .iter()
            .map(|pane| (pane.kind, pane.command.clone()))
            .collect()
    }

    fn tab_names(app: &App, ws_idx: usize) -> Vec<Option<String>> {
        app.state.workspaces[ws_idx]
            .tabs
            .iter()
            .map(|tab| tab.custom_name.clone())
            .collect()
    }

    fn restored_pane(app: &App, ws_idx: usize, pane: &WorkspaceRestorePane) -> PaneId {
        let public = pane.pane_id.as_deref().expect("restored pane id");
        app.state.workspaces[ws_idx]
            .tabs
            .iter()
            .flat_map(|tab| tab.layout.pane_ids())
            .find(|pane_id| app.public_pane_id(ws_idx, *pane_id).as_deref() == Some(public))
            .expect("restored pane exists")
    }

    #[test]
    fn restore_without_a_snapshot_says_so_and_changes_nothing() {
        let mut app = app_with(vec![
            Workspace::test_new("current"),
            Workspace::test_new("other"),
        ]);

        let err = restore(&mut app, WorkspaceRestoreParams::default()).unwrap_err();
        assert!(err.contains("snapshot_not_found"), "{err}");
        let (_, all) = restore(
            &mut app,
            WorkspaceRestoreParams {
                all: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(all.is_empty());
        assert_eq!(tab_names(&app, 0).len(), 1);
        assert_eq!(tab_names(&app, 1).len(), 1);
    }

    #[tokio::test]
    async fn dry_run_lists_panes_and_commands_and_changes_nothing() {
        let Swept {
            mut app,
            workspace_id,
            ..
        } = swept();

        let (dry, plan) = restore(&mut app, of(&workspace_id, true)).unwrap();

        assert!(dry);
        assert_eq!(plan.len(), 1);
        assert_eq!(plan[0].mode, WorkspaceRestoreMode::Rebuild);
        let panes = kinds_and_commands(&plan[0]);
        assert_eq!(panes.len(), 3, "{panes:?}");
        assert_eq!(panes[0].0, WorkspaceRestorePaneKind::AgentResume);
        assert!(panes[0].1.as_deref().unwrap().contains("session-1"));
        assert_eq!(
            panes[1],
            (
                WorkspaceRestorePaneKind::Command,
                Some("npm run dev".into())
            )
        );
        assert_eq!(
            panes[2],
            (WorkspaceRestorePaneKind::AgentFresh, Some("claude".into()))
        );
        assert!(plan[0].panes[2].note.is_some());
        assert!(plan[0].panes.iter().all(|pane| pane.pane_id.is_none()));
        assert_eq!(tab_names(&app, 1), vec![None], "only the fresh tab");
        assert!(crate::persist::load_sweep_snapshot(&dir(&app), &workspace_id).is_some());
        super::super::test_support::shutdown_test_runtimes(&mut app);
    }

    #[tokio::test]
    async fn restore_rebuilds_an_untouched_workspace_around_its_fresh_pane() {
        let Swept {
            mut app,
            workspace_id,
            active_tab_name,
            ..
        } = swept();
        app.state.view.terminal_area = ratatui::layout::Rect::new(0, 0, 100, 30);
        let (_, plan) = restore(&mut app, of(&workspace_id, true)).unwrap();

        let (dry, done) = restore(&mut app, of(&workspace_id, false)).unwrap();

        assert!(!dry);
        assert_eq!(kinds_and_commands(&done[0]), kinds_and_commands(&plan[0]));
        assert!(
            done[0].panes.iter().all(|pane| pane.error.is_none()),
            "{done:?}"
        );
        let ws_idx = app.parse_workspace_id(&workspace_id).unwrap();
        assert_eq!(
            tab_names(&app, ws_idx),
            vec![Some("work".into()), Some("second".into()), None],
            "original tabs in order, fresh tab kept"
        );
        let ws = &app.state.workspaces[ws_idx];
        assert_eq!(ws.tabs[ws.active_tab].custom_name, active_tab_name);
        let resumed = restored_pane(&app, ws_idx, &done[0].panes[0]);
        let resumed_terminal = terminal(&mut app, resumed);
        assert!(
            resumed_terminal.pending_agent_resume_plan.is_some(),
            "agent resumes through the pending resume machinery"
        );
        let resumed_id = resumed_terminal.id.clone();
        assert!(app.terminal_runtimes.get(&resumed_id).is_none());
        assert!(
            app.pending_agent_resume_deadline.is_some(),
            "resume is armed"
        );
        app.start_pending_agent_resumes(std::time::Instant::now(), true);
        assert!(app.terminal_runtimes.get(&resumed_id).is_some(), "resumed");
        assert!(terminal(&mut app, resumed)
            .pending_agent_resume_plan
            .is_none());
        let command = restored_pane(&app, ws_idx, &done[0].panes[1]);
        let command_id = app
            .find_pane(command)
            .unwrap()
            .1
            .attached_terminal_id
            .clone();
        assert!(app.terminal_runtimes.get(&command_id).is_some());
        assert!(crate::persist::load_sweep_snapshot(&dir(&app), &workspace_id).is_none());
        super::super::test_support::shutdown_test_runtimes(&mut app);
    }

    #[tokio::test]
    async fn restore_appends_tabs_to_a_workspace_used_since_its_sweep() {
        let Swept {
            mut app,
            workspace_id,
            ..
        } = swept();
        app.handle_tab_create(
            "tab".into(),
            TabCreateParams {
                workspace_id: Some(workspace_id.clone()),
                cwd: None,
                focus: false,
                label: Some("new".into()),
                env: Default::default(),
            },
        );
        let ws_idx = app.parse_workspace_id(&workspace_id).unwrap();
        let active = app.state.workspaces[ws_idx].active_tab;

        let (_, done) = restore(&mut app, of(&workspace_id, false)).unwrap();

        assert_eq!(done[0].mode, WorkspaceRestoreMode::Append);
        assert_eq!(
            tab_names(&app, ws_idx),
            vec![
                None,
                Some("new".into()),
                Some("work".into()),
                Some("second".into())
            ]
        );
        assert_eq!(app.state.workspaces[ws_idx].active_tab, active);
        super::super::test_support::shutdown_test_runtimes(&mut app);
    }

    #[tokio::test]
    async fn a_pane_that_fails_shows_its_error_and_command_and_the_rest_restores() {
        let Swept {
            mut app,
            workspace_id,
            fresh_agent,
            ..
        } = swept();
        edit_snapshot(&app, &workspace_id, |ws| {
            ws.tabs[1].panes.get_mut(&fresh_agent).unwrap().cwd =
                "/nonexistent/herdr-restore-test".into();
        });

        let (_, done) = restore(&mut app, of(&workspace_id, false)).unwrap();

        let failed = &done[0].panes[2];
        assert!(failed.error.is_some(), "{done:?}");
        let ws_idx = app.parse_workspace_id(&workspace_id).unwrap();
        let pane = restored_pane(&app, ws_idx, failed);
        let shown = app
            .pane_metadata(ws_idx, pane)
            .unwrap()
            .restore_error
            .unwrap();
        assert!(shown.contains(failed.error.as_deref().unwrap()), "{shown}");
        assert!(shown.contains("claude"), "{shown}");
        assert!(done[0].panes[..2].iter().all(|pane| pane.error.is_none()));
        assert_eq!(tab_names(&app, ws_idx).len(), 3);
        assert!(crate::persist::load_sweep_snapshot(&dir(&app), &workspace_id).is_none());
        super::super::test_support::shutdown_test_runtimes(&mut app);
    }

    #[tokio::test]
    async fn partly_swept_panes_come_back_in_a_new_tab_without_the_panes_that_stayed() {
        let mut busy = Workspace::test_new("busy");
        let idle_pane = busy.test_split(Direction::Horizontal);
        let mut app = app_with(vec![Workspace::test_new("current"), busy]);
        let working = app.state.workspaces[1].tabs[0].root_pane;
        set_agent(&mut app, working, AgentState::Working);
        set_agent(&mut app, idle_pane, AgentState::Idle);
        let workspace_id = app.public_workspace_id(1);
        sweep_and_settle(&mut app);

        let (_, done) = restore(&mut app, of(&workspace_id, false)).unwrap();

        assert_eq!(done[0].mode, WorkspaceRestoreMode::Append);
        assert_eq!(
            kinds_and_commands(&done[0]),
            vec![(WorkspaceRestorePaneKind::AgentFresh, Some("claude".into()))]
        );
        let ws = &app.state.workspaces[1];
        assert_eq!(ws.tabs.len(), 2);
        assert_eq!(ws.tabs[0].layout.pane_ids(), vec![working]);
        assert_eq!(ws.tabs[1].layout.pane_ids().len(), 1);
        super::super::test_support::shutdown_test_runtimes(&mut app);
    }
}
