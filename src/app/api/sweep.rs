//! `workspace.sweep`: end sweepable agents across workspaces to free memory.

use std::time::{Duration, Instant};

use bytes::Bytes;

use crate::api::schema::{
    AgentStatus, PaneTarget, ResponseResult, WorkspaceSweepEntry, WorkspaceSweepKind,
    WorkspaceSweepParams, WorkspaceSweepTarget,
};
use crate::app::App;
use crate::layout::PaneId;

use super::responses::{encode_error, encode_success};

/// How long a swept agent gets to exit after its exit input before its pane
/// is closed anyway.
const SWEEP_EXIT_GRACE: Duration = Duration::from_secs(2);

/// One workspace the sweep will change, with the internal ids it acts on.
struct PlannedSweep {
    ws_idx: usize,
    close: Vec<ClosingPane>,
    entry: WorkspaceSweepEntry,
}

/// A pane a planned sweep closes.
#[derive(Clone, Copy)]
struct ClosingPane {
    pane_id: PaneId,
    /// Agent panes get time to exit before they close.
    holds_agent: bool,
}

impl App {
    pub(super) fn handle_workspace_sweep(
        &mut self,
        id: String,
        params: WorkspaceSweepParams,
    ) -> String {
        let Some(dir) = self.sweep_snapshot_dir.clone() else {
            return encode_error(
                id,
                "snapshot_unavailable",
                "sweep needs session persistence to save its snapshots; nothing was swept",
            );
        };
        let only = match params.workspace_id.as_deref() {
            Some(workspace_id) => match self
                .parse_workspace_id(workspace_id)
                .filter(|index| self.state.workspaces.get(*index).is_some())
            {
                Some(index) => Some(index),
                None => {
                    return encode_error(
                        id,
                        "workspace_not_found",
                        format!("workspace {workspace_id} not found"),
                    )
                }
            },
            None => None,
        };
        let plan = if params.plan.is_empty() {
            self.plan_sweep(only, params.force)
                .into_iter()
                .map(Ok)
                .collect()
        } else {
            self.recheck_sweep_plan(&params.plan, params.force)
        };
        let workspaces = plan
            .into_iter()
            .map(|planned| match planned {
                Ok(mut planned) => {
                    if !params.dry_run {
                        if let Err(error) = self.execute_workspace_sweep(&dir, &mut planned) {
                            tracing::warn!(workspace_id = %planned.entry.workspace_id,
                                error = %error, "sweep left a workspace untouched");
                            planned.entry.error = Some(error);
                        }
                    }
                    planned.entry
                }
                Err(skipped) => *skipped,
            })
            .collect();
        encode_success(
            id,
            ResponseResult::WorkspaceSweep {
                dry_run: params.dry_run,
                workspaces,
            },
        )
    }

    /// Plans each confirmed workspace again; one whose plan is no longer the
    /// confirmed one comes back as an entry with an error and is left alone.
    fn recheck_sweep_plan(
        &self,
        confirmed: &[WorkspaceSweepTarget],
        force: bool,
    ) -> Vec<Result<PlannedSweep, Box<WorkspaceSweepEntry>>> {
        confirmed
            .iter()
            .map(|target| {
                let ws_idx = self
                    .parse_workspace_id(&target.workspace_id)
                    .filter(|index| self.state.workspaces.get(*index).is_some());
                let planned = ws_idx
                    .filter(|ws_idx| self.state.active != Some(*ws_idx))
                    .and_then(|ws_idx| self.plan_workspace_sweep(ws_idx, force));
                let unchanged = |planned: &PlannedSweep| {
                    let mut now = WorkspaceSweepTarget::of(&planned.entry);
                    let mut then = target.clone();
                    now.pane_ids.sort();
                    then.pane_ids.sort();
                    now == then
                };
                let error = Some("changed since it was planned; nothing was closed".to_string());
                match planned {
                    Some(planned) if unchanged(&planned) => Ok(planned),
                    Some(planned) => Err(Box::new(WorkspaceSweepEntry {
                        error,
                        ..planned.entry
                    })),
                    None => Err(Box::new(WorkspaceSweepEntry {
                        workspace_id: target.workspace_id.clone(),
                        label: ws_idx.map_or_else(
                            || target.workspace_id.clone(),
                            |ws_idx| self.workspace_info(ws_idx).label,
                        ),
                        kind: target.kind,
                        panes: Vec::new(),
                        fresh_pane_cwd: None,
                        fresh_pane_id: None,
                        error,
                    })),
                }
            })
            .collect()
    }

    /// Carries out one planned workspace sweep: saves its snapshot, opens the
    /// fresh pane of a full sweep, then closes the planned panes. On an error
    /// nothing in the workspace has changed.
    fn execute_workspace_sweep(
        &mut self,
        dir: &std::path::Path,
        planned: &mut PlannedSweep,
    ) -> Result<(), String> {
        let workspace_id = planned.entry.workspace_id.clone();
        // Capture before the fresh pane exists and before any agent is told to exit.
        let snapshot = self.capture_sweep_snapshot(planned);
        let replaced = crate::persist::merge_sweep_snapshot(dir, &workspace_id, snapshot)
            .map_err(|err| format!("could not save its snapshot ({err}); nothing was closed"))?;
        if planned.entry.kind == WorkspaceSweepKind::Full {
            // Open the fresh pane first so the workspace never becomes empty.
            let cwd = planned
                .entry
                .fresh_pane_cwd
                .as_ref()
                .map(std::path::PathBuf::from);
            let tab_idx = match self.open_shell_tab(planned.ws_idx, cwd, Vec::new()) {
                Ok(tab_idx) => tab_idx,
                Err(err) => {
                    if let Err(revert) =
                        crate::persist::revert_sweep_snapshot(dir, &workspace_id, replaced)
                    {
                        tracing::warn!(workspace_id = %workspace_id, err = %revert,
                            "sweep could not put back the snapshot it replaced");
                    }
                    return Err(format!(
                        "could not open the fresh pane ({err}); nothing was closed"
                    ));
                }
            };
            self.schedule_session_save();
            self.emit_tab_created_events(planned.ws_idx, tab_idx);
            let fresh = self.state.workspaces[planned.ws_idx].tabs[tab_idx].root_pane;
            planned.entry.fresh_pane_id = self.public_pane_id(planned.ws_idx, fresh);
            let number = self.state.workspaces[planned.ws_idx].public_pane_number(fresh);
            if let Some(Err(err)) =
                number.map(|number| crate::persist::record_kept_pane(dir, &workspace_id, number))
            {
                // Restore then adds the tabs after the fresh one instead of replacing it.
                tracing::warn!(workspace_id = %workspace_id, err = %err,
                    "sweep could not record its fresh pane");
            }
        }
        let deadline = Instant::now() + SWEEP_EXIT_GRACE;
        for pane in planned.close.clone() {
            if pane.holds_agent {
                self.send_sweep_exit_input(planned.ws_idx, pane.pane_id);
                self.pending_sweep_closes.push((pane.pane_id, deadline));
            } else {
                self.close_sweep_pane(pane.pane_id);
            }
        }
        Ok(())
    }

    fn capture_sweep_snapshot(&self, planned: &PlannedSweep) -> crate::persist::SweepSnapshot {
        let closing: Vec<_> = planned
            .close
            .iter()
            .map(|pane| crate::persist::SweptPane {
                pane_id: pane.pane_id,
                command: (!pane.holds_agent)
                    .then(|| self.pane_foreground_command(planned.ws_idx, pane.pane_id))
                    .flatten(),
                agent: pane
                    .holds_agent
                    .then(|| self.pane_agent_label(pane.pane_id).map(str::to_string))
                    .flatten(),
            })
            .collect();
        crate::persist::capture_sweep(
            &self.state.workspaces[planned.ws_idx],
            &self.state.terminals,
            &self.terminal_runtimes,
            &closing,
        )
    }

    pub(super) fn pane_foreground_command(
        &self,
        ws_idx: usize,
        pane_id: PaneId,
    ) -> Option<Vec<String>> {
        let shell = self.lookup_runtime_sender(ws_idx, pane_id)?.child_pid()?;
        foreground_command(shell, crate::detect::foreground_job(shell)?)
    }

    fn send_sweep_exit_input(&self, ws_idx: usize, pane_id: PaneId) {
        let Some(runtime) = self.lookup_runtime_sender(ws_idx, pane_id) else {
            return;
        };
        // One exit input for every agent; two Ctrl+C leave most
        // agent TUIs from their prompt. Add a per-agent table when one needs
        // another sequence; the grace close covers the rest.
        let keys = ["ctrl+c".to_string(), "ctrl+c".to_string()];
        let Ok(encoded) = super::super::api_helpers::encode_api_keys(runtime, &keys) else {
            return;
        };
        for bytes in encoded.into_iter().filter(|bytes| !bytes.is_empty()) {
            if let Err(err) = runtime.try_send_bytes(Bytes::from(bytes)) {
                tracing::warn!(err = %err, "sweep could not send exit input");
                return;
            }
        }
    }

    /// Closes a swept pane through the regular pane close path, unless it is
    /// gone already or closing it would close its workspace.
    pub(super) fn close_sweep_pane(&mut self, pane_id: PaneId) {
        let Some((ws_idx, _)) = self.find_pane(pane_id) else {
            return;
        };
        if self.state.close_pane_would_close_workspace(ws_idx, pane_id) {
            return;
        }
        let Some(public_pane_id) = self.public_pane_id(ws_idx, pane_id) else {
            return;
        };
        if let Err(response) = self.close_pane(
            "sweep".into(),
            &PaneTarget {
                pane_id: public_pane_id,
            },
        ) {
            tracing::warn!(response = %response, "sweep could not close pane");
        }
    }

    fn pane_agent_label(&self, pane_id: PaneId) -> Option<&str> {
        self.find_pane(pane_id)
            .and_then(|(_, pane)| self.state.terminals.get(&pane.attached_terminal_id))
            .and_then(|terminal| terminal.effective_agent_label())
    }

    pub(super) fn pane_holds_agent(&self, pane_id: PaneId) -> bool {
        self.pane_agent_label(pane_id).is_some()
    }

    /// Closes swept agent panes whose agent has left or whose grace period
    /// ended. Returns whether anything was closed.
    pub(crate) fn close_due_sweep_panes(&mut self, now: Instant) -> bool {
        let (due, waiting): (Vec<_>, Vec<_>) = std::mem::take(&mut self.pending_sweep_closes)
            .into_iter()
            .partition(|(pane_id, deadline)| now >= *deadline || !self.pane_holds_agent(*pane_id));
        self.pending_sweep_closes = waiting;
        for (pane_id, _) in &due {
            self.close_sweep_pane(*pane_id);
        }
        !due.is_empty()
    }

    pub(crate) fn next_sweep_close_deadline(&self) -> Option<Instant> {
        self.pending_sweep_closes
            .iter()
            .map(|(_, deadline)| *deadline)
            .min()
    }

    /// Classifies every workspace (or just `only`) for a sweep. The current
    /// workspace and workspaces without agent panes are left out.
    fn plan_sweep(&self, only: Option<usize>, force: bool) -> Vec<PlannedSweep> {
        (0..self.state.workspaces.len())
            .filter(|ws_idx| only.is_none_or(|only| only == *ws_idx))
            .filter(|ws_idx| self.state.active != Some(*ws_idx))
            .filter_map(|ws_idx| self.plan_workspace_sweep(ws_idx, force))
            .collect()
    }

    fn plan_workspace_sweep(&self, ws_idx: usize, force: bool) -> Option<PlannedSweep> {
        let ws = self.state.workspaces.get(ws_idx)?;
        let panes: Vec<_> = ws
            .tabs
            .iter()
            .flat_map(|tab| tab.layout.pane_ids())
            .filter_map(|pane_id| Some((pane_id, self.pane_metadata(ws_idx, pane_id)?)))
            .collect();
        if !panes.iter().any(|(_, info)| info.agent.is_some()) {
            return None;
        }
        let working =
            |info: &crate::api::schema::PaneInfo| info.agent_status == AgentStatus::Working;
        let full = force
            || !panes
                .iter()
                .any(|(_, info)| info.agent.is_some() && working(info));
        let closing: Vec<_> = panes
            .into_iter()
            .filter(|(_, info)| full || (info.agent.is_some() && !working(info)))
            .collect();
        if closing.is_empty() {
            return None;
        }
        Some(PlannedSweep {
            ws_idx,
            close: closing
                .iter()
                .map(|(pane_id, info)| ClosingPane {
                    pane_id: *pane_id,
                    holds_agent: info.agent.is_some(),
                })
                .collect(),
            entry: WorkspaceSweepEntry {
                workspace_id: self.public_workspace_id(ws_idx),
                label: self.workspace_info(ws_idx).label,
                kind: if full {
                    WorkspaceSweepKind::Full
                } else {
                    WorkspaceSweepKind::Partial
                },
                panes: closing.into_iter().map(|(_, info)| info).collect(),
                fresh_pane_cwd: full
                    .then(|| self.focused_pane_cwd_in_workspace(ws_idx))
                    .flatten()
                    .map(|cwd| cwd.display().to_string()),
                fresh_pane_id: None,
                error: None,
            },
        })
    }
}

/// The command a pane runs in the foreground: the argv of its job's leader,
/// or `None` when the pane's shell holds the foreground itself.
fn foreground_command(shell_pid: u32, job: crate::platform::ForegroundJob) -> Option<Vec<String>> {
    if job.process_group_id == shell_pid {
        return None;
    }
    job.processes
        .into_iter()
        .find(|process| process.pid == job.process_group_id)?
        .argv
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::schema::SuccessResponse;
    use crate::app::Mode;
    use crate::config::Config;
    use crate::detect::{Agent, AgentState};
    use crate::layout::PaneId;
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
        snapshot_dir(&mut app, "default");
        app
    }

    fn set_agent(app: &mut App, ws_idx: usize, pane_id: PaneId, state: AgentState) {
        let terminal_id = app.state.workspaces[ws_idx]
            .terminal_id(pane_id)
            .cloned()
            .expect("pane terminal");
        app.state
            .terminals
            .get_mut(&terminal_id)
            .expect("terminal")
            .set_detected_state(Some(Agent::Claude), state);
    }

    fn root(app: &App, ws_idx: usize) -> PaneId {
        app.state.workspaces[ws_idx].tabs[0].root_pane
    }

    fn sweep(app: &mut App, params: WorkspaceSweepParams) -> (bool, Vec<WorkspaceSweepEntry>) {
        let response = app.handle_workspace_sweep("req".into(), params);
        let success: SuccessResponse =
            serde_json::from_str(&response).unwrap_or_else(|_| panic!("sweep failed: {response}"));
        let ResponseResult::WorkspaceSweep {
            dry_run,
            workspaces,
        } = success.result
        else {
            panic!("expected sweep result: {response}");
        };
        (dry_run, workspaces)
    }

    fn dry_run() -> WorkspaceSweepParams {
        WorkspaceSweepParams {
            dry_run: true,
            ..Default::default()
        }
    }

    fn pane_ids(entry: &WorkspaceSweepEntry) -> Vec<String> {
        let mut ids: Vec<_> = entry.panes.iter().map(|p| p.pane_id.clone()).collect();
        ids.sort();
        ids
    }

    /// Workspace 0 is current with an idle agent; workspace 1 has an idle
    /// agent plus a non-agent split.
    fn current_and_idle() -> App {
        let mut idle = Workspace::test_new("idle");
        idle.test_split(Direction::Horizontal);
        let mut app = app_with(vec![Workspace::test_new("current"), idle]);
        let current_root = root(&app, 0);
        set_agent(&mut app, 0, current_root, AgentState::Idle);
        let idle_root = root(&app, 1);
        set_agent(&mut app, 1, idle_root, AgentState::Idle);
        app
    }

    #[test]
    fn dry_run_plans_full_sweep_of_workspace_whose_agents_are_all_sweepable() {
        let mut app = current_and_idle();
        let idle_root = root(&app, 1);
        let mut expected_panes: Vec<_> = app.state.workspaces[1].tabs[0]
            .layout
            .pane_ids()
            .into_iter()
            .map(|pane_id| app.public_pane_id(1, pane_id).unwrap())
            .collect();
        expected_panes.sort();
        let focused_cwd = app
            .pane_metadata(1, app.state.workspaces[1].focused_pane_id().unwrap())
            .unwrap()
            .cwd;

        let (dry, workspaces) = sweep(&mut app, dry_run());

        assert!(dry);
        assert_eq!(workspaces.len(), 1, "only the non-current workspace");
        let entry = &workspaces[0];
        assert_eq!(entry.workspace_id, app.public_workspace_id(1));
        assert_eq!(entry.kind, WorkspaceSweepKind::Full);
        assert_eq!(pane_ids(entry), expected_panes);
        let agents: Vec<_> = entry.panes.iter().filter(|p| p.agent.is_some()).collect();
        assert_eq!(agents.len(), 1);
        assert_eq!(agents[0].pane_id, app.public_pane_id(1, idle_root).unwrap());
        assert_eq!(entry.fresh_pane_cwd, focused_cwd);
        assert_eq!(entry.fresh_pane_id, None);
    }

    /// Workspace 1 has a working agent, an idle agent and a non-agent pane.
    fn with_working_agent() -> (App, PaneId, PaneId, PaneId) {
        let mut busy = Workspace::test_new("busy");
        let idle_pane = busy.test_split(Direction::Horizontal);
        let shell_pane = busy.test_split(Direction::Vertical);
        let mut app = app_with(vec![Workspace::test_new("current"), busy]);
        let working_pane = root(&app, 1);
        set_agent(&mut app, 1, working_pane, AgentState::Working);
        set_agent(&mut app, 1, idle_pane, AgentState::Idle);
        (app, working_pane, idle_pane, shell_pane)
    }

    #[test]
    fn current_workspace_and_workspaces_without_agents_are_left_out() {
        let mut shells = Workspace::test_new("shells");
        shells.test_split(Direction::Horizontal);
        let mut app = app_with(vec![Workspace::test_new("current"), shells]);
        let current_root = root(&app, 0);
        set_agent(&mut app, 0, current_root, AgentState::Idle);

        let (_, workspaces) = sweep(&mut app, dry_run());
        assert!(workspaces.is_empty(), "nothing to sweep: {workspaces:?}");

        let current = app.public_workspace_id(0);
        let (_, workspaces) = sweep(
            &mut app,
            WorkspaceSweepParams {
                workspace_id: Some(current),
                dry_run: true,
                ..Default::default()
            },
        );
        assert!(workspaces.is_empty(), "current workspace stays untouched");
    }

    #[test]
    fn dry_run_plans_partial_sweep_that_keeps_working_agent_and_other_panes() {
        let (mut app, _working, idle_pane, _shell) = with_working_agent();

        let (_, workspaces) = sweep(&mut app, dry_run());

        assert_eq!(workspaces.len(), 1);
        let entry = &workspaces[0];
        assert_eq!(entry.kind, WorkspaceSweepKind::Partial);
        assert_eq!(
            pane_ids(entry),
            vec![app.public_pane_id(1, idle_pane).unwrap()]
        );
        assert_eq!(entry.fresh_pane_cwd, None);
    }

    #[test]
    fn workspace_with_only_working_agents_is_left_out() {
        let mut app = app_with(vec![
            Workspace::test_new("current"),
            Workspace::test_new("busy"),
        ]);
        let busy_root = root(&app, 1);
        set_agent(&mut app, 1, busy_root, AgentState::Working);

        let (_, workspaces) = sweep(&mut app, dry_run());

        assert!(workspaces.is_empty());
    }

    #[test]
    fn force_treats_working_agents_as_sweepable() {
        let (mut app, ..) = with_working_agent();

        let (_, workspaces) = sweep(
            &mut app,
            WorkspaceSweepParams {
                force: true,
                dry_run: true,
                ..Default::default()
            },
        );

        assert_eq!(workspaces.len(), 1);
        assert_eq!(workspaces[0].kind, WorkspaceSweepKind::Full);
        assert_eq!(workspaces[0].panes.len(), 3);
    }

    #[test]
    fn workspace_filter_limits_the_sweep() {
        let mut other = Workspace::test_new("other");
        other.test_split(Direction::Horizontal);
        let mut app = app_with(vec![
            Workspace::test_new("current"),
            Workspace::test_new("target"),
            other,
        ]);
        for ws_idx in [1, 2] {
            let pane = root(&app, ws_idx);
            set_agent(&mut app, ws_idx, pane, AgentState::Idle);
        }
        let target = app.public_workspace_id(1);

        let (_, workspaces) = sweep(
            &mut app,
            WorkspaceSweepParams {
                workspace_id: Some(target.clone()),
                dry_run: true,
                ..Default::default()
            },
        );

        assert_eq!(workspaces.len(), 1);
        assert_eq!(workspaces[0].workspace_id, target);

        let response = app.handle_workspace_sweep(
            "req".into(),
            WorkspaceSweepParams {
                workspace_id: Some("missing".into()),
                ..Default::default()
            },
        );
        assert!(response.contains("workspace_not_found"), "{response}");
    }

    fn real_run() -> WorkspaceSweepParams {
        WorkspaceSweepParams::default()
    }

    fn pane_exists(app: &App, pane_id: PaneId) -> bool {
        app.find_pane(pane_id).is_some()
    }

    fn plan_summary(
        workspaces: &[WorkspaceSweepEntry],
    ) -> Vec<(String, WorkspaceSweepKind, Vec<String>)> {
        workspaces
            .iter()
            .map(|entry| (entry.workspace_id.clone(), entry.kind, pane_ids(entry)))
            .collect()
    }

    #[tokio::test]
    async fn partial_sweep_interrupts_sweepable_agent_then_closes_it_after_grace_period() {
        let (mut app, working, idle_pane, shell) = with_working_agent();
        let (runtime, mut rx) = crate::terminal::TerminalRuntime::test_with_channel(80, 24);
        app.state.insert_test_runtime(idle_pane, runtime);
        let (_, planned) = sweep(&mut app, dry_run());
        assert!(rx.try_recv().is_err(), "dry run sends nothing");
        let started = std::time::Instant::now();

        let (dry, done) = sweep(&mut app, real_run());

        assert!(!dry);
        assert_eq!(plan_summary(&done), plan_summary(&planned));
        assert_eq!(rx.try_recv().unwrap(), bytes::Bytes::from(vec![0x03]));
        assert_eq!(rx.try_recv().unwrap(), bytes::Bytes::from(vec![0x03]));
        assert!(pane_exists(&app, idle_pane), "agent gets time to exit");
        let wake = app
            .next_headless_loop_deadline_with_git_refresh(started, false, false)
            .expect("server loop wakes for the pending close");
        assert!(wake <= std::time::Instant::now() + std::time::Duration::from_secs(2));

        app.close_due_sweep_panes(started);
        assert!(
            pane_exists(&app, idle_pane),
            "still inside the grace period"
        );

        app.close_due_sweep_panes(started + std::time::Duration::from_secs(3));
        assert!(!pane_exists(&app, idle_pane));
        assert!(pane_exists(&app, working));
        assert!(pane_exists(&app, shell));
        assert_eq!(app.state.workspaces.len(), 2);
    }

    #[test]
    fn agent_pane_closes_early_once_the_agent_has_left() {
        let (mut app, _working, idle_pane, _shell) = with_working_agent();
        sweep(&mut app, real_run());

        let terminal_id = app.state.workspaces[1]
            .terminal_id(idle_pane)
            .cloned()
            .unwrap();
        app.state
            .terminals
            .get_mut(&terminal_id)
            .unwrap()
            .set_detected_state(None, AgentState::Idle);
        app.close_due_sweep_panes(std::time::Instant::now());

        assert!(!pane_exists(&app, idle_pane));
    }

    #[test]
    fn nothing_to_sweep_changes_nothing() {
        let mut app = app_with(vec![
            Workspace::test_new("current"),
            Workspace::test_new("shell"),
        ]);

        let (_, workspaces) = sweep(&mut app, real_run());

        assert!(workspaces.is_empty());
        assert_eq!(app.state.workspaces.len(), 2);
        assert!(app.next_sweep_close_deadline().is_none());
    }

    #[tokio::test]
    async fn full_sweep_leaves_one_fresh_shell_pane_in_the_focused_folder() {
        use super::super::test_support::{exiting_test_command, shutdown_test_runtimes};

        let mut idle = Workspace::test_new("idle");
        let shell = idle.test_split(Direction::Horizontal);
        idle.test_add_tab(Some("second"));
        let mut app = app_with(vec![Workspace::test_new("current"), idle]);
        app.state.default_shell = exiting_test_command().into();
        app.state.shell_mode = crate::config::ShellModeConfig::NonLogin;
        let agent_pane = root(&app, 1);
        set_agent(&mut app, 1, agent_pane, AgentState::Idle);
        let focused_cwd = std::env::temp_dir();
        let focused = app.state.workspaces[1].focused_pane_id().unwrap();
        let terminal_id = app.state.workspaces[1]
            .terminal_id(focused)
            .cloned()
            .unwrap();
        app.state.terminals.get_mut(&terminal_id).unwrap().cwd = focused_cwd.clone();
        let workspace_id = app.public_workspace_id(1);
        let (_, planned) = sweep(&mut app, dry_run());
        assert_eq!(
            app.state.workspaces[1].tabs.len(),
            2,
            "dry run changes nothing"
        );
        assert_eq!(planned[0].panes.len(), 3);
        assert_eq!(
            planned[0].fresh_pane_cwd.as_deref(),
            Some(focused_cwd.display().to_string().as_str())
        );

        let (_, done) = sweep(&mut app, real_run());

        assert_eq!(plan_summary(&done), plan_summary(&planned));
        let fresh_pane_id = done[0].fresh_pane_id.clone().expect("fresh pane opened");
        assert!(!pane_exists(&app, shell), "non-agent panes close at once");
        assert!(pane_exists(&app, agent_pane), "agent gets time to exit");

        app.close_due_sweep_panes(std::time::Instant::now() + std::time::Duration::from_secs(3));

        assert_eq!(app.state.workspaces.len(), 2);
        let ws_idx = app.parse_workspace_id(&workspace_id).unwrap();
        let ws = &app.state.workspaces[ws_idx];
        assert_eq!(ws.tabs.len(), 1);
        let remaining: Vec<_> = ws.tabs[0].layout.pane_ids();
        assert_eq!(remaining.len(), 1);
        assert_eq!(
            app.public_pane_id(ws_idx, remaining[0]),
            Some(fresh_pane_id)
        );
        // Windows may report the temp dir as an 8.3 short path on one side
        // and the long path on the other, so compare resolved paths.
        let fresh_cwd = app
            .pane_metadata(ws_idx, remaining[0])
            .unwrap()
            .cwd
            .map(std::path::PathBuf::from)
            .expect("fresh pane has a cwd");
        assert_eq!(
            std::fs::canonicalize(fresh_cwd).unwrap(),
            std::fs::canonicalize(&focused_cwd).unwrap()
        );
        shutdown_test_runtimes(&mut app);
    }

    fn snapshot_dir(app: &mut App, name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "herdr-sweep-api-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        app.sweep_snapshot_dir = Some(dir.clone());
        dir
    }

    fn use_exiting_shell(app: &mut App) {
        app.state.default_shell = super::super::test_support::exiting_test_command().into();
        app.state.shell_mode = crate::config::ShellModeConfig::NonLogin;
    }

    fn closed_raw_ids(tab: &crate::persist::TabSnapshot) -> Vec<u32> {
        let mut ids: Vec<_> = tab.panes.keys().copied().collect();
        ids.sort();
        ids
    }

    fn raw_ids(panes: &[PaneId]) -> Vec<u32> {
        let mut ids: Vec<_> = panes.iter().map(|pane| pane.raw()).collect();
        ids.sort();
        ids
    }

    #[tokio::test]
    async fn full_sweep_saves_the_whole_workspace_and_dry_run_saves_nothing() {
        let mut idle = Workspace::test_new("idle");
        let shell = idle.test_split(Direction::Horizontal);
        idle.tabs[0].set_custom_name("work".into());
        assert!(idle.tabs[0].layout.set_ratio_at(&[], 0.3));
        idle.test_add_tab(Some("second"));
        let mut app = app_with(vec![Workspace::test_new("current"), idle]);
        use_exiting_shell(&mut app);
        let dir = snapshot_dir(&mut app, "full");
        let agent_pane = root(&app, 1);
        set_agent(&mut app, 1, agent_pane, AgentState::Idle);
        let terminal_id = app.state.workspaces[1]
            .terminal_id(agent_pane)
            .cloned()
            .unwrap();
        let terminal = app.state.terminals.get_mut(&terminal_id).unwrap();
        terminal.cwd = "/src/app".into();
        terminal.persisted_agent_session = Some(crate::agent_resume::PersistedAgentSession {
            source: "herdr:claude".into(),
            agent: "claude".into(),
            session_ref: crate::agent_resume::AgentSessionRef {
                kind: crate::agent_resume::AgentSessionRefKind::Id,
                value: "session-1".into(),
            },
        });
        let workspace_id = app.public_workspace_id(1);
        let tab_numbers: Vec<_> = app.state.workspaces[1]
            .tabs
            .iter()
            .map(|tab| tab.number)
            .collect();

        sweep(&mut app, dry_run());
        assert!(crate::persist::load_sweep_snapshot(&dir, &workspace_id).is_none());

        let (_, done) = sweep(&mut app, real_run());

        let snapshot =
            crate::persist::load_sweep_snapshot(&dir, &workspace_id).expect("snapshot saved");
        let fresh_number = done[0]
            .fresh_pane_id
            .as_deref()
            .and_then(|fresh| app.parse_pane_id(fresh))
            .and_then(|(ws_idx, pane)| app.state.workspaces[ws_idx].public_pane_number(pane));
        assert!(fresh_number.is_some());
        assert_eq!(snapshot.kept_pane, fresh_number, "fresh pane recorded");
        let ws = &snapshot.workspace;
        assert_eq!(ws.public_tab_numbers, tab_numbers, "fresh tab left out");
        assert_eq!(ws.tabs[0].custom_name.as_deref(), Some("work"));
        assert_eq!(ws.tabs[1].custom_name.as_deref(), Some("second"));
        assert_eq!(closed_raw_ids(&ws.tabs[0]), raw_ids(&[agent_pane, shell]));
        assert_eq!(ws.tabs[1].panes.len(), 1);
        assert!(matches!(
            ws.tabs[0].layout,
            crate::persist::LayoutSnapshot::Split { ratio, .. } if ratio == 0.3
        ));
        let agent = &ws.tabs[0].panes[&agent_pane.raw()];
        assert_eq!(agent.cwd, std::path::PathBuf::from("/src/app"));
        assert_eq!(
            agent.agent_session.as_ref().map(|s| s.value.as_str()),
            Some("session-1")
        );
        shutdown_test_runtimes_in(&mut app);
    }

    #[tokio::test]
    async fn partial_sweep_saves_closed_panes_and_a_later_sweep_merges_into_it() {
        let (mut app, working, idle_pane, shell) = with_working_agent();
        use_exiting_shell(&mut app);
        let dir = snapshot_dir(&mut app, "partial");
        let workspace_id = app.public_workspace_id(1);
        let tab_number = app.state.workspaces[1].tabs[0].number;

        sweep(&mut app, real_run());

        let snapshot = crate::persist::load_sweep_snapshot(&dir, &workspace_id).unwrap();
        let ws = &snapshot.workspace;
        assert_eq!(ws.public_tab_numbers, vec![tab_number]);
        assert_eq!(closed_raw_ids(&ws.tabs[0]), raw_ids(&[idle_pane]));
        let mut leaves = ws.tabs[0].layout.pane_ids();
        leaves.sort();
        assert_eq!(
            leaves,
            raw_ids(&[working, idle_pane, shell]),
            "split position kept"
        );

        app.close_due_sweep_panes(std::time::Instant::now() + std::time::Duration::from_secs(3));
        set_agent(&mut app, 1, working, AgentState::Idle);
        sweep(&mut app, real_run());

        let merged = crate::persist::load_sweep_snapshot(&dir, &workspace_id).unwrap();
        assert_eq!(merged.workspace.tabs.len(), 1);
        assert_eq!(
            closed_raw_ids(&merged.workspace.tabs[0]),
            raw_ids(&[working, idle_pane, shell])
        );
        shutdown_test_runtimes_in(&mut app);
    }

    #[test]
    fn sweep_that_cannot_save_its_snapshot_reports_it_and_closes_nothing() {
        let (mut app, _working, idle_pane, _shell) = with_working_agent();
        let blocked = snapshot_dir(&mut app, "blocked");
        std::fs::write(&blocked, "not a directory").unwrap();

        let (_, done) = sweep(&mut app, real_run());

        assert_eq!(done.len(), 1, "{done:?}");
        assert!(done[0].error.is_some(), "{done:?}");
        assert!(app.next_sweep_close_deadline().is_none());
        assert!(pane_exists(&app, idle_pane));
    }

    #[test]
    fn full_sweep_over_an_unreadable_snapshot_opens_no_fresh_tab_and_keeps_the_file() {
        let mut app = current_and_idle();
        let dir = snapshot_dir(&mut app, "unreadable");
        let workspace_id = app.public_workspace_id(1);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join(format!("sweep-{workspace_id}.json"));
        std::fs::write(&file, "{ not json").unwrap();
        let panes = app.state.workspaces[1].tabs[0].layout.pane_ids();

        let (_, done) = sweep(&mut app, real_run());

        assert_eq!(done[0].kind, WorkspaceSweepKind::Full);
        assert!(done[0].error.is_some(), "{done:?}");
        assert_eq!(done[0].fresh_pane_id, None);
        assert_eq!(app.state.workspaces[1].tabs.len(), 1, "no fresh tab");
        assert!(panes.iter().all(|pane| pane_exists(&app, *pane)));
        assert!(app.next_sweep_close_deadline().is_none());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{ not json");
    }

    #[tokio::test]
    async fn full_sweep_whose_fresh_pane_cannot_open_takes_its_snapshot_back() {
        let mut app = current_and_idle();
        app.state.default_shell = "/nonexistent/herdr-sweep-shell".into();
        app.state.shell_mode = crate::config::ShellModeConfig::NonLogin;
        let dir = snapshot_dir(&mut app, "no-fresh");
        let workspace_id = app.public_workspace_id(1);

        let (_, done) = sweep(&mut app, real_run());

        assert!(done[0].error.is_some(), "{done:?}");
        assert_eq!(app.state.workspaces[1].tabs.len(), 1, "no fresh tab");
        assert!(app.next_sweep_close_deadline().is_none());
        assert!(crate::persist::load_sweep_snapshot(&dir, &workspace_id).is_none());
        shutdown_test_runtimes_in(&mut app);
    }

    #[test]
    fn sweep_without_session_persistence_refuses_and_closes_nothing() {
        let (mut app, _working, idle_pane, _shell) = with_working_agent();
        app.sweep_snapshot_dir = None;

        for params in [dry_run(), real_run()] {
            let response = app.handle_workspace_sweep("req".into(), params);
            assert!(response.contains("snapshot_unavailable"), "{response}");
        }
        assert!(pane_exists(&app, idle_pane));
        assert!(app.next_sweep_close_deadline().is_none());
    }

    fn confirm(planned: &[WorkspaceSweepEntry]) -> WorkspaceSweepParams {
        WorkspaceSweepParams {
            plan: planned.iter().map(WorkspaceSweepTarget::of).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn a_confirmed_plan_sweeps_only_the_workspaces_it_shows() {
        let (mut app, _working, idle_pane, _shell) = with_working_agent();
        let (_, planned) = sweep(&mut app, dry_run());
        let mut late = Workspace::test_new("late");
        late.test_split(Direction::Horizontal);
        app.state.workspaces.push(late);
        app.state.ensure_test_terminals();
        let late_root = root(&app, 2);
        set_agent(&mut app, 2, late_root, AgentState::Idle);

        let (_, done) = sweep(&mut app, confirm(&planned));

        assert_eq!(plan_summary(&done), plan_summary(&planned));
        assert!(done[0].error.is_none(), "{done:?}");
        assert_eq!(app.pending_sweep_closes.len(), 1);
        assert_eq!(app.pending_sweep_closes[0].0, idle_pane);
        assert!(app.state.workspaces[2]
            .tabs
            .iter()
            .flat_map(|tab| tab.layout.pane_ids())
            .all(|pane| pane_exists(&app, pane)));
    }

    #[test]
    fn a_confirmed_workspace_whose_plan_changed_is_skipped_with_an_error() {
        let (mut app, working, idle_pane, shell) = with_working_agent();
        let (_, planned) = sweep(&mut app, dry_run());
        assert_eq!(planned[0].kind, WorkspaceSweepKind::Partial);
        set_agent(&mut app, 1, working, AgentState::Idle);

        let (_, done) = sweep(&mut app, confirm(&planned));

        assert_eq!(done.len(), 1);
        assert!(done[0].error.is_some(), "{done:?}");
        assert!(app.next_sweep_close_deadline().is_none());
        for pane in [working, idle_pane, shell] {
            assert!(pane_exists(&app, pane));
        }
        assert_eq!(app.state.workspaces[1].tabs.len(), 1);
    }

    fn shutdown_test_runtimes_in(app: &mut App) {
        super::super::test_support::shutdown_test_runtimes(app);
    }

    fn process(pid: u32, argv: &[&str]) -> crate::platform::ForegroundProcess {
        crate::platform::ForegroundProcess {
            pid,
            name: argv[0].into(),
            argv0: Some(argv[0].into()),
            argv: Some(argv.iter().map(|arg| arg.to_string()).collect()),
            cmdline: Some(argv.join(" ")),
        }
    }

    #[test]
    fn foreground_command_is_the_job_leader_argv_unless_the_shell_is_idle() {
        let shell = 10;
        let dev_server = crate::platform::ForegroundJob {
            process_group_id: 20,
            processes: vec![
                process(21, &["node", "vite"]),
                process(20, &["npm", "run", "dev"]),
            ],
        };
        let at_prompt = crate::platform::ForegroundJob {
            process_group_id: shell,
            processes: vec![process(shell, &["bash"])],
        };

        assert_eq!(
            foreground_command(shell, dev_server),
            Some(vec!["npm".into(), "run".into(), "dev".into()])
        );
        assert_eq!(foreground_command(shell, at_prompt), None);
    }
}
