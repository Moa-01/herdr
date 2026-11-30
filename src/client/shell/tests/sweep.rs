use super::*;
use crate::api::schema::{Method, ResponseResult};

fn sweep_result(workspaces: serde_json::Value) -> ResponseResult {
    serde_json::from_value(serde_json::json!({
        "type": "workspace_sweep",
        "dry_run": true,
        "workspaces": workspaces,
    }))
    .expect("sweep result")
}

fn pane(pane_id: &str, workspace_id: &str, agent: Option<&str>) -> serde_json::Value {
    let mut pane = serde_json::json!({
        "pane_id": pane_id,
        "terminal_id": pane_id,
        "workspace_id": workspace_id,
        "tab_id": "tab",
        "focused": false,
        "agent_status": "idle",
        "revision": 0,
    });
    if let Some(agent) = agent {
        pane["agent"] = agent.into();
    }
    pane
}

fn two_workspace_plan() -> ResponseResult {
    sweep_result(serde_json::json!([
        {
            "workspace_id": "ws_2",
            "label": "api",
            "kind": "full",
            "panes": [pane("p1", "ws_2", Some("claude")), pane("p2", "ws_2", None)],
        },
        {
            "workspace_id": "ws_3",
            "label": "web",
            "kind": "partial",
            "panes": [pane("p3", "ws_3", Some("codex"))],
        },
    ]))
}

fn sweep_methods(outcome: &ClientShellInput) -> Vec<&crate::api::schema::WorkspaceSweepParams> {
    outcome
        .actions
        .iter()
        .filter_map(|action| match action {
            ClientShellAction::Endpoint { request, .. } => match &request.method {
                Method::WorkspaceSweep(params) => Some(params),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

/// Presses the sweep binding and answers its dry run with `plan`.
fn press_sweep(plan: ResponseResult) -> (ClientShellState, bool) {
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(snapshot()));
    state.set_pane_surface(surface());
    let mut pressed = ClientShellInput::default();
    state.record_binding(
        crate::input::KeybindMatch::Action(crate::input::KeybindAction::SweepWorkspaces),
        &mut pressed,
    );
    let [params] = sweep_methods(&pressed)[..] else {
        panic!("sweep binding should ask for a dry run");
    };
    assert!(params.dry_run && !params.force && params.workspace_id.is_none());
    let [ClientShellAction::Endpoint { request, .. }] = &pressed.actions[..] else {
        panic!("one endpoint request");
    };
    let request_id = request.id.clone();
    let (repaint, actions) = state.handle_endpoint_result("boot-1", &request_id, Ok(plan));
    assert!(actions.is_empty());
    (state, repaint)
}

#[test]
fn sweep_binding_confirms_the_dry_run_counts_then_sweeps() {
    let (mut state, repaint) = press_sweep(two_workspace_plan());
    assert!(repaint);
    let text = frame_rows(&state.compose(106, 24).unwrap()).join("\n");
    assert!(text.contains("Sweep 2 workspaces: close 3 panes, end 2 agents?"));

    let accepted = state.handle_input_bytes(b"\r");
    let [params] = sweep_methods(&accepted)[..] else {
        panic!("confirming should run the sweep");
    };
    assert!(!params.dry_run && !params.force && params.workspace_id.is_none());
    let confirmed: Vec<_> = params
        .plan
        .iter()
        .map(|target| {
            (
                target.workspace_id.as_str(),
                target.kind,
                target.pane_ids.clone(),
            )
        })
        .collect();
    assert_eq!(
        confirmed,
        vec![
            (
                "ws_2",
                crate::api::schema::WorkspaceSweepKind::Full,
                vec!["p1".to_string(), "p2".to_string()]
            ),
            (
                "ws_3",
                crate::api::schema::WorkspaceSweepKind::Partial,
                vec!["p3".to_string()]
            ),
        ],
        "runs exactly the plan shown"
    );
    assert!(state.overlay.is_none());
}

#[test]
fn workspaces_the_confirmed_sweep_left_alone_are_reported() {
    let (mut state, _) = press_sweep(two_workspace_plan());
    let accepted = state.handle_input_bytes(b"\r");
    let [ClientShellAction::Endpoint { request, .. }] = &accepted.actions[..] else {
        panic!("one endpoint request");
    };
    let mut outcome = two_workspace_plan();
    if let ResponseResult::WorkspaceSweep { workspaces, .. } = &mut outcome {
        workspaces[1].error = Some("changed since it was planned; nothing was closed".into());
    }

    let (repaint, _) = state.handle_endpoint_result("boot-1", &request.id, Ok(outcome));

    assert!(repaint);
    let text = frame_rows(&state.compose(106, 24).unwrap()).join("\n");
    assert!(text.contains("1 workspace not swept"), "{text}");
    assert!(text.contains("web: changed since it was planned"), "{text}");
}

#[test]
fn declining_the_sweep_changes_nothing() {
    let (mut state, _) = press_sweep(two_workspace_plan());
    let cancelled = state.handle_input_bytes(b"\x1b");
    assert!(sweep_methods(&cancelled).is_empty());
    assert!(state.overlay.is_none());
}

#[test]
fn nothing_to_sweep_shows_a_message_instead_of_a_prompt() {
    let (mut state, repaint) = press_sweep(sweep_result(serde_json::json!([])));
    assert!(repaint);
    assert!(state.overlay.is_none());
    let text = frame_rows(&state.compose(106, 24).unwrap()).join("\n");
    assert!(text.contains("Nothing to sweep"));
}

fn restore_methods(outcome: &ClientShellInput) -> Vec<&crate::api::schema::WorkspaceRestoreParams> {
    outcome
        .actions
        .iter()
        .filter_map(|action| match action {
            ClientShellAction::Endpoint { request, .. } => match &request.method {
                Method::WorkspaceRestore(params) => Some(params),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

/// Presses the restore binding and answers its dry run with `plan`.
fn press_restore(
    plan: Result<ResponseResult, ClientShellEndpointError>,
) -> (ClientShellState, bool) {
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(snapshot()));
    state.set_pane_surface(surface());
    let mut pressed = ClientShellInput::default();
    state.record_binding(
        crate::input::KeybindMatch::Action(crate::input::KeybindAction::RestoreWorkspace),
        &mut pressed,
    );
    let [params] = restore_methods(&pressed)[..] else {
        panic!("restore binding should ask for a dry run");
    };
    assert!(params.dry_run && !params.all && params.workspace_id.is_none());
    let [ClientShellAction::Endpoint { request, .. }] = &pressed.actions[..] else {
        panic!("one endpoint request");
    };
    let request_id = request.id.clone();
    let (repaint, actions) = state.handle_endpoint_result("boot-1", &request_id, plan);
    assert!(actions.is_empty());
    (state, repaint)
}

fn restore_plan() -> ResponseResult {
    serde_json::from_value(serde_json::json!({
        "type": "workspace_restore",
        "dry_run": true,
        "workspaces": [{
            "workspace_id": "w_7",
            "label": "api",
            "mode": "rebuild",
            "panes": [
                {"kind": "agent_resume", "cwd": "/src/api", "command": "claude --resume s1"},
                {"kind": "command", "cwd": "/src/api", "command": "npm run dev"},
                {"kind": "shell", "cwd": "/tmp"},
            ],
        }],
    }))
    .expect("restore result")
}

#[test]
fn restore_binding_confirms_the_commands_then_restores_the_previewed_workspace() {
    let (mut state, repaint) = press_restore(Ok(restore_plan()));
    assert!(repaint);
    let text = frame_rows(&state.compose(106, 24).unwrap()).join("\n");
    assert!(text.contains("Restore api: 3 panes?"), "{text}");
    assert!(text.contains("claude --resume s1"), "{text}");
    assert!(text.contains("npm run dev"), "{text}");

    let accepted = state.handle_input_bytes(b"\r");
    let [params] = restore_methods(&accepted)[..] else {
        panic!("confirming should run the restore");
    };
    assert!(!params.dry_run && !params.all);
    assert_eq!(params.workspace_id.as_deref(), Some("w_7"));
    assert!(state.overlay.is_none());
}

#[test]
fn declining_the_restore_changes_nothing() {
    let (mut state, _) = press_restore(Ok(restore_plan()));
    let cancelled = state.handle_input_bytes(b"\x1b");
    assert!(restore_methods(&cancelled).is_empty());
    assert!(state.overlay.is_none());
}

#[test]
fn no_snapshot_shows_a_message_instead_of_a_prompt() {
    let (mut state, repaint) = press_restore(Err(ClientShellEndpointError {
        code: Some("snapshot_not_found".into()),
        message: "workspace w_1 has no sweep snapshot to restore".into(),
    }));
    assert!(repaint);
    assert!(state.overlay.is_none());
    let text = frame_rows(&state.compose(106, 24).unwrap()).join("\n");
    assert!(text.contains("Nothing to restore"), "{text}");
    assert!(!text.contains("Action rejected"), "{text}");
}

#[test]
fn a_long_restore_plan_fits_the_screen_with_a_count_of_the_rest() {
    let panes: Vec<_> = (0..30)
        .map(|n| serde_json::json!({"kind": "command", "cwd": "/src", "command": format!("job-{n}")}))
        .collect();
    let plan: ResponseResult = serde_json::from_value(serde_json::json!({
        "type": "workspace_restore",
        "dry_run": true,
        "workspaces": [{"workspace_id": "w_7", "label": "api", "mode": "append", "panes": panes}],
    }))
    .expect("restore result");
    let (mut state, _) = press_restore(Ok(plan));

    let text = frame_rows(&state.compose(106, 14).unwrap()).join("\n");

    assert!(text.contains("Restore api: 30 panes?"), "{text}");
    assert!(text.contains("job-0"), "{text}");
    assert!(!text.contains("job-29"), "{text}");
    assert!(text.contains("+24 more"), "{text}");
    assert!(text.contains("confirm"), "{text}");

    let small = frame_rows(&state.compose(106, 8).unwrap()).join("\n");
    assert!(small.contains("+30 more"), "{small}");
    assert!(small.contains("confirm"), "{small}");
}

#[test]
fn a_restore_that_rebuilt_nothing_is_reported() {
    let (mut state, _) = press_restore(Ok(restore_plan()));
    let accepted = state.handle_input_bytes(b"\r");
    let [ClientShellAction::Endpoint { request, .. }] = &accepted.actions[..] else {
        panic!("one endpoint request");
    };
    let mut outcome = restore_plan();
    if let ResponseResult::WorkspaceRestore { workspaces, .. } = &mut outcome {
        workspaces[0].error = Some("the workspace could not be rebuilt".into());
    }

    state.handle_endpoint_result("boot-1", &request.id, Ok(outcome));

    let text = frame_rows(&state.compose(106, 24).unwrap()).join("\n");
    assert!(text.contains("1 workspace not restored"), "{text}");
    assert!(
        text.contains("api: the workspace could not be rebuilt"),
        "{text}"
    );
}
