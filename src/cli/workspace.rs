use std::collections::HashMap;

use crate::api::schema::{
    Method, Request, WorkspaceCreateParams, WorkspaceRenameParams, WorkspaceReportMetadataParams,
    WorkspaceRestoreEntry, WorkspaceRestoreMode, WorkspaceRestorePaneKind, WorkspaceRestoreParams,
    WorkspaceSweepEntry, WorkspaceSweepKind, WorkspaceSweepParams, WorkspaceSweepTarget,
};

pub(super) fn run_workspace_command(args: &[String]) -> std::io::Result<i32> {
    let Some(subcommand) = args.first().map(|arg| arg.as_str()) else {
        print_workspace_help();
        return Ok(2);
    };

    match subcommand {
        "list" => workspace_list(&args[1..]),
        "create" => workspace_create(&args[1..]),
        "get" => workspace_get(&args[1..]),
        "focus" => workspace_focus(&args[1..]),
        "rename" => workspace_rename(&args[1..]),
        "report-metadata" => workspace_report_metadata(&args[1..]),
        "close" => workspace_close(&args[1..]),
        "sweep" => workspace_sweep(&args[1..]),
        "restore" => workspace_restore(&args[1..]),
        "help" | "--help" | "-h" => {
            print_workspace_help();
            Ok(0)
        }
        _ => {
            print_workspace_help();
            Ok(2)
        }
    }
}

fn workspace_list(args: &[String]) -> std::io::Result<i32> {
    if !args.is_empty() {
        eprintln!("usage: herdr workspace list");
        return Ok(2);
    }

    super::runtime::workspace_list()
}

fn workspace_create(args: &[String]) -> std::io::Result<i32> {
    let mut cwd = None;
    let mut focus = false;
    let mut label = None;
    let mut env = HashMap::new();

    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--cwd" => {
                let Some(value) = args.get(index + 1) else {
                    eprintln!("missing value for --cwd");
                    return Ok(2);
                };
                cwd = Some(value.clone());
                index += 2;
            }
            "--label" => {
                let Some(value) = args.get(index + 1) else {
                    eprintln!("missing value for --label");
                    return Ok(2);
                };
                label = Some(value.clone());
                index += 2;
            }
            "--focus" => {
                focus = true;
                index += 1;
            }
            "--no-focus" => {
                focus = false;
                index += 1;
            }
            "--env" => {
                let Some(value) = args.get(index + 1) else {
                    eprintln!("missing value for --env");
                    return Ok(2);
                };
                let (key, value) = match super::parse_env_assignment(value) {
                    Ok(pair) => pair,
                    Err(err) => {
                        eprintln!("{err}");
                        return Ok(2);
                    }
                };
                env.insert(key, value);
                index += 2;
            }
            other => {
                eprintln!("unknown option: {other}");
                return Ok(2);
            }
        }
    }

    super::runtime::workspace_create(WorkspaceCreateParams {
        source_workspace_id: None,
        cwd,
        focus,
        label,
        env,
    })
}

fn workspace_get(args: &[String]) -> std::io::Result<i32> {
    let Some(raw_workspace_id) = args.first() else {
        eprintln!("usage: herdr workspace get <workspace_id>");
        return Ok(2);
    };
    if args.len() != 1 {
        eprintln!("usage: herdr workspace get <workspace_id>");
        return Ok(2);
    }

    super::runtime::workspace_get(super::normalize_workspace_id(raw_workspace_id))
}

fn workspace_focus(args: &[String]) -> std::io::Result<i32> {
    let Some(raw_workspace_id) = args.first() else {
        eprintln!("usage: herdr workspace focus <workspace_id>");
        return Ok(2);
    };
    if args.len() != 1 {
        eprintln!("usage: herdr workspace focus <workspace_id>");
        return Ok(2);
    }

    super::runtime::workspace_focus(super::normalize_workspace_id(raw_workspace_id))
}

fn workspace_rename(args: &[String]) -> std::io::Result<i32> {
    if args.len() < 2 {
        eprintln!("usage: herdr workspace rename <workspace_id> <label>");
        return Ok(2);
    }

    super::runtime::workspace_rename(WorkspaceRenameParams {
        workspace_id: super::normalize_workspace_id(&args[0]),
        label: args[1..].join(" "),
    })
}

fn workspace_report_metadata(args: &[String]) -> std::io::Result<i32> {
    let Some(raw_workspace_id) = args.first() else {
        eprintln!("usage: herdr workspace report-metadata <workspace_id> --source ID [--token NAME=VALUE] [--clear-token NAME] [--seq N] [--ttl-ms N]");
        return Ok(2);
    };
    let workspace_id = super::normalize_workspace_id(raw_workspace_id);
    let mut source = None;
    let mut tokens = HashMap::new();
    let mut seq = None;
    let mut ttl_ms = None;
    let mut index = 1;
    while index < args.len() {
        match args[index].as_str() {
            "--source" => {
                let Some(value) = args.get(index + 1) else {
                    eprintln!("missing value for --source");
                    return Ok(2);
                };
                source = Some(value.clone());
                index += 2;
            }
            "--token" => {
                let Some(value) = args.get(index + 1) else {
                    eprintln!("missing value for --token");
                    return Ok(2);
                };
                let (key, value) = match super::parse_token_assignment(value) {
                    Ok(token) => token,
                    Err(message) => {
                        eprintln!("{message}");
                        return Ok(2);
                    }
                };
                tokens.insert(key, value);
                index += 2;
            }
            "--clear-token" => {
                let Some(key) = args.get(index + 1) else {
                    eprintln!("missing value for --clear-token");
                    return Ok(2);
                };
                tokens.insert(key.clone(), None);
                index += 2;
            }
            "--seq" => {
                let Some(value) = args.get(index + 1) else {
                    eprintln!("missing value for --seq");
                    return Ok(2);
                };
                seq = Some(super::parse_u64_flag("--seq", value)?);
                index += 2;
            }
            "--ttl-ms" => {
                let Some(value) = args.get(index + 1) else {
                    eprintln!("missing value for --ttl-ms");
                    return Ok(2);
                };
                ttl_ms = Some(super::parse_u64_flag("--ttl-ms", value)?);
                index += 2;
            }
            other => {
                eprintln!("unknown option: {other}");
                return Ok(2);
            }
        }
    }
    let Some(source) = source.filter(|source| !source.trim().is_empty()) else {
        eprintln!("missing required --source");
        return Ok(2);
    };
    if tokens.is_empty() {
        eprintln!("missing token to set or clear");
        return Ok(2);
    }
    super::send_ok_request(Method::WorkspaceReportMetadata(
        WorkspaceReportMetadataParams {
            workspace_id,
            source,
            tokens,
            seq,
            ttl_ms,
        },
    ))
}

fn workspace_close(args: &[String]) -> std::io::Result<i32> {
    let (raw_workspace_id, close_group) = match args {
        [workspace_id] => (workspace_id, false),
        [workspace_id, flag] if flag == "--group" => (workspace_id, true),
        _ => {
            eprintln!("usage: herdr workspace close <workspace_id> [--group]");
            return Ok(2);
        }
    };

    super::runtime::workspace_close(crate::api::schema::WorkspaceCloseParams {
        workspace_id: super::normalize_workspace_id(raw_workspace_id),
        close_group,
    })
}

fn print_workspace_help() {
    eprintln!("herdr workspace commands:");
    eprintln!("  herdr workspace list");
    eprintln!("  herdr workspace create [--cwd PATH] [--label TEXT] [--env KEY=VALUE] [--focus] [--no-focus]");
    eprintln!("  herdr workspace get <workspace_id>");
    eprintln!("  herdr workspace focus <workspace_id>");
    eprintln!("  herdr workspace rename <workspace_id> <label>");
    eprintln!("  herdr workspace report-metadata <workspace_id> --source ID [--token NAME=VALUE] [--clear-token NAME] [--seq N] [--ttl-ms N]");
    eprintln!("  herdr workspace close <workspace_id> [--group]");
    eprintln!("  {WORKSPACE_SWEEP_USAGE}");
    eprintln!("  {WORKSPACE_RESTORE_USAGE}");
}

const WORKSPACE_SWEEP_USAGE: &str =
    "herdr workspace sweep [--workspace <workspace_id>] [--force] [--yes]";

#[derive(Debug, PartialEq, Eq)]
struct SweepArgs {
    workspace_id: Option<String>,
    force: bool,
    yes: bool,
}

fn parse_sweep_args(args: &[String]) -> Result<SweepArgs, String> {
    let mut parsed = SweepArgs {
        workspace_id: None,
        force: false,
        yes: false,
    };
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--workspace" => {
                let Some(value) = args.get(index + 1) else {
                    return Err("missing value for --workspace".into());
                };
                parsed.workspace_id = Some(super::normalize_workspace_id(value));
                index += 2;
            }
            "--force" => {
                parsed.force = true;
                index += 1;
            }
            "--yes" | "-y" => {
                parsed.yes = true;
                index += 1;
            }
            other => {
                return Err(format!(
                    "unknown option: {other}\nusage: {WORKSPACE_SWEEP_USAGE}"
                ))
            }
        }
    }
    Ok(parsed)
}

/// Runs the dry run, shows the plan, asks for confirmation, then sweeps.
fn workspace_sweep(args: &[String]) -> std::io::Result<i32> {
    use std::io::IsTerminal;

    let args = match parse_sweep_args(args) {
        Ok(args) => args,
        Err(err) => {
            eprintln!("{err}");
            return Ok(2);
        }
    };
    let plan = super::send_request(&Request {
        id: "cli:workspace:sweep:plan".into(),
        method: Method::WorkspaceSweep(WorkspaceSweepParams {
            workspace_id: args.workspace_id.clone(),
            force: args.force,
            dry_run: true,
            plan: Vec::new(),
        }),
    })?;
    if plan.get("error").is_some() {
        return super::print_response(&plan);
    }
    let workspaces: Vec<WorkspaceSweepEntry> = plan
        .pointer("/result/workspaces")
        .cloned()
        .map(serde_json::from_value)
        .transpose()
        .map_err(std::io::Error::other)?
        .unwrap_or_default();
    if workspaces.is_empty() {
        eprintln!("nothing to sweep");
        return Ok(0);
    }
    eprint!("{}", describe_sweep_plan(&workspaces));
    if !args.yes {
        if !std::io::stdin().is_terminal() {
            eprintln!("workspace sweep requires --yes when stdin is not interactive");
            return Ok(2);
        }
        if !super::plugin::confirm("sweep these workspaces?")? {
            eprintln!("sweep aborted");
            return Ok(1);
        }
    }
    // Run exactly the plan that was shown; anything that changed since is skipped.
    let response = super::send_request(&Request {
        id: "cli:workspace:sweep".into(),
        method: Method::WorkspaceSweep(WorkspaceSweepParams {
            workspace_id: None,
            force: args.force,
            dry_run: false,
            plan: workspaces.iter().map(WorkspaceSweepTarget::of).collect(),
        }),
    })?;
    let code = super::print_response(&response)?;
    let failed = report_sweep_errors(&response);
    Ok(if code == 0 && failed { 1 } else { code })
}

/// Prints why each workspace that was not swept was left alone; true when any was.
fn report_sweep_errors(response: &serde_json::Value) -> bool {
    let workspaces: Vec<WorkspaceSweepEntry> = response
        .pointer("/result/workspaces")
        .cloned()
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default();
    let mut failed = false;
    for entry in &workspaces {
        if let Some(error) = &entry.error {
            eprintln!(
                "not swept: {} ({}): {error}",
                entry.label, entry.workspace_id
            );
            failed = true;
        }
    }
    failed
}

fn describe_sweep_plan(workspaces: &[WorkspaceSweepEntry]) -> String {
    let count_agents = |entry: &WorkspaceSweepEntry| {
        entry
            .panes
            .iter()
            .filter(|pane| pane.agent.is_some())
            .count()
    };
    let panes: usize = workspaces.iter().map(|entry| entry.panes.len()).sum();
    let agents: usize = workspaces.iter().map(count_agents).sum();
    let mut text = format!(
        "sweep will close {panes} pane(s) and end {agents} agent(s) in {} workspace(s):\n",
        workspaces.len()
    );
    for entry in workspaces {
        let kind = match entry.kind {
            WorkspaceSweepKind::Full => "full",
            WorkspaceSweepKind::Partial => "partial",
        };
        text.push_str(&format!(
            "  {} ({}): {kind} sweep, {} pane(s), {} agent(s)",
            entry.label,
            entry.workspace_id,
            entry.panes.len(),
            count_agents(entry)
        ));
        if let Some(cwd) = &entry.fresh_pane_cwd {
            text.push_str(&format!(", fresh shell in {cwd}"));
        }
        text.push('\n');
    }
    text
}

const WORKSPACE_RESTORE_USAGE: &str = "herdr workspace restore [--all] [--yes]";

/// `(all, yes)`.
fn parse_restore_args(args: &[String]) -> Result<(bool, bool), String> {
    let (mut all, mut yes) = (false, false);
    for arg in args {
        match arg.as_str() {
            "--all" => all = true,
            "--yes" | "-y" => yes = true,
            other => {
                return Err(format!(
                    "unknown option: {other}\nusage: {WORKSPACE_RESTORE_USAGE}"
                ))
            }
        }
    }
    Ok((all, yes))
}

/// Runs the dry run, lists the commands it will run, asks, then restores.
fn workspace_restore(args: &[String]) -> std::io::Result<i32> {
    use std::io::IsTerminal;

    let (all, yes) = match parse_restore_args(args) {
        Ok(parsed) => parsed,
        Err(err) => {
            eprintln!("{err}");
            return Ok(2);
        }
    };
    let params = |dry_run| WorkspaceRestoreParams {
        workspace_id: None,
        all,
        dry_run,
    };
    let plan = super::send_request(&Request {
        id: "cli:workspace:restore:plan".into(),
        method: Method::WorkspaceRestore(params(true)),
    })?;
    if plan.get("error").is_some() {
        return super::print_response(&plan);
    }
    let workspaces: Vec<WorkspaceRestoreEntry> = plan
        .pointer("/result/workspaces")
        .cloned()
        .map(serde_json::from_value)
        .transpose()
        .map_err(std::io::Error::other)?
        .unwrap_or_default();
    if workspaces.is_empty() {
        eprintln!("nothing to restore");
        return Ok(0);
    }
    eprint!("{}", describe_restore_plan(&workspaces));
    if !yes {
        if !std::io::stdin().is_terminal() {
            eprintln!("workspace restore requires --yes when stdin is not interactive");
            return Ok(2);
        }
        if !super::plugin::confirm("restore and run these commands?")? {
            eprintln!("restore aborted");
            return Ok(1);
        }
    }
    // Without --all, restore the workspace the plan showed even if focus moved.
    let pinned = WorkspaceRestoreParams {
        workspace_id: (!all).then(|| workspaces[0].workspace_id.clone()),
        ..params(false)
    };
    let response = super::send_request(&Request {
        id: "cli:workspace:restore".into(),
        method: Method::WorkspaceRestore(pinned),
    })?;
    let code = super::print_response(&response)?;
    let restored: Vec<WorkspaceRestoreEntry> = response
        .pointer("/result/workspaces")
        .cloned()
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default();
    let mut failed = false;
    for entry in &restored {
        if let Some(error) = &entry.error {
            eprintln!(
                "not restored: {} ({}): {error}",
                entry.label, entry.workspace_id
            );
            failed = true;
        }
    }
    Ok(if code == 0 && failed { 1 } else { code })
}

fn describe_restore_plan(workspaces: &[WorkspaceRestoreEntry]) -> String {
    let mut text = String::new();
    for entry in workspaces {
        let mode = match entry.mode {
            WorkspaceRestoreMode::Rebuild => "rebuild its tabs in place of the fresh pane",
            WorkspaceRestoreMode::Append => "add its tabs after the current ones",
        };
        text.push_str(&format!(
            "restore {} ({}): {mode}, {} pane(s)\n",
            entry.label,
            entry.workspace_id,
            entry.panes.len()
        ));
        for pane in &entry.panes {
            let what = match pane.kind {
                WorkspaceRestorePaneKind::AgentResume => "resume agent",
                WorkspaceRestorePaneKind::AgentFresh => "start agent fresh (no saved session)",
                WorkspaceRestorePaneKind::Command => "run",
                WorkspaceRestorePaneKind::Shell => "shell",
            };
            text.push_str(&format!("  {}: {what}", pane.cwd));
            if let Some(command) = &pane.command {
                text.push_str(&format!(": {command}"));
            }
            text.push('\n');
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::schema::WorkspaceRestorePane;

    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| value.to_string()).collect()
    }

    #[test]
    fn restore_args_parse_flags_and_reject_unknown_options() {
        assert_eq!(
            parse_restore_args(&args(&["--all", "-y"])),
            Ok((true, true))
        );
        assert_eq!(parse_restore_args(&args(&[])), Ok((false, false)));
        assert!(parse_restore_args(&args(&["--force"])).is_err());
    }

    #[test]
    fn restore_plan_lists_every_command_it_will_run() {
        let pane = |kind, command: Option<&str>| WorkspaceRestorePane {
            kind,
            cwd: "/src".into(),
            command: command.map(str::to_string),
            note: None,
            pane_id: None,
            error: None,
        };
        let text = describe_restore_plan(&[WorkspaceRestoreEntry {
            workspace_id: "w1".into(),
            label: "api".into(),
            mode: WorkspaceRestoreMode::Rebuild,
            panes: vec![
                pane(
                    WorkspaceRestorePaneKind::AgentResume,
                    Some("claude --resume s1"),
                ),
                pane(WorkspaceRestorePaneKind::Command, Some("npm run dev")),
                pane(WorkspaceRestorePaneKind::Shell, None),
            ],
            error: None,
        }]);

        assert!(text.contains("api (w1)"), "{text}");
        assert!(
            text.contains("/src: resume agent: claude --resume s1"),
            "{text}"
        );
        assert!(text.contains("/src: run: npm run dev"), "{text}");
        assert!(text.contains("/src: shell\n"), "{text}");
    }

    #[test]
    fn sweep_args_parse_flags_and_reject_unknown_options() {
        assert_eq!(
            parse_sweep_args(&args(&["--force", "-y"])),
            Ok(SweepArgs {
                workspace_id: None,
                force: true,
                yes: true,
            })
        );
        assert!(parse_sweep_args(&args(&["--workspace"])).is_err());
        assert!(parse_sweep_args(&args(&["--all"])).is_err());
    }
}
