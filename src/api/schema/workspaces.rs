use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::common::AgentStatus;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct WorkspaceCreateParams {
    /// Workspace whose focused pane supplies the `follow` cwd policy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_workspace_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default)]
    pub focus: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub env: HashMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct WorkspaceCloseParams {
    pub workspace_id: String,
    #[serde(default, skip_serializing_if = "super::is_false")]
    pub close_group: bool,
}

/// Parameters for `workspace.sweep`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct WorkspaceSweepParams {
    /// Limit the sweep to this workspace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_id: Option<String>,
    /// Treat working agents as sweepable.
    #[serde(default, skip_serializing_if = "super::is_false")]
    pub force: bool,
    /// Return the plan without changing anything.
    #[serde(default, skip_serializing_if = "super::is_false")]
    pub dry_run: bool,
    /// Sweep exactly these workspaces of an earlier dry run instead of planning
    /// again. A workspace whose plan has changed since is skipped with an error.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub plan: Vec<WorkspaceSweepTarget>,
}

/// One workspace of a confirmed sweep plan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct WorkspaceSweepTarget {
    pub workspace_id: String,
    pub kind: WorkspaceSweepKind,
    /// The panes the plan closes.
    pub pane_ids: Vec<String>,
}

impl WorkspaceSweepTarget {
    /// The confirmable part of a planned workspace.
    pub fn of(entry: &WorkspaceSweepEntry) -> Self {
        Self {
            workspace_id: entry.workspace_id.clone(),
            kind: entry.kind,
            pane_ids: entry
                .panes
                .iter()
                .map(|pane| pane.pane_id.clone())
                .collect(),
        }
    }
}

/// How a sweep treats one workspace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceSweepKind {
    /// Every agent is sweepable: all panes close and one fresh shell pane opens.
    Full,
    /// A working agent stays: only the sweepable agent panes close.
    Partial,
}

/// One workspace in a sweep plan or outcome.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct WorkspaceSweepEntry {
    pub workspace_id: String,
    pub label: String,
    pub kind: WorkspaceSweepKind,
    /// Panes the sweep closes; panes with `agent` set are the agents it ends.
    pub panes: Vec<super::panes::PaneInfo>,
    /// Folder of the fresh shell pane a full sweep opens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fresh_pane_cwd: Option<String>,
    /// The fresh pane a full sweep opened; absent in a dry run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fresh_pane_id: Option<String>,
    /// Why this workspace was not swept; nothing in it was closed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Parameters for `workspace.restore`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct WorkspaceRestoreParams {
    /// Workspace to restore; defaults to the current workspace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_id: Option<String>,
    /// Restore every workspace that has a sweep snapshot.
    #[serde(default, skip_serializing_if = "super::is_false")]
    pub all: bool,
    /// Return the plan without changing anything.
    #[serde(default, skip_serializing_if = "super::is_false")]
    pub dry_run: bool,
}

/// Where restored tabs go.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceRestoreMode {
    /// The workspace holds only the fresh pane its full sweep kept: the
    /// original tabs come back exactly, in their original order, and replace
    /// that pane.
    Rebuild,
    /// The workspace was used since its sweep: panes go back into their tab
    /// when it is still open, other restored tabs go after the existing ones.
    Append,
}

/// What a restored pane starts with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceRestorePaneKind {
    /// An agent resumed from its saved session.
    AgentResume,
    /// An agent without a session reference, started fresh with its launch command.
    AgentFresh,
    /// A pane that re-runs its captured command.
    Command,
    /// A plain shell.
    Shell,
}

/// One pane in a restore plan or outcome.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct WorkspaceRestorePane {
    pub kind: WorkspaceRestorePaneKind,
    pub cwd: String,
    /// Command the pane runs in its shell; absent for a plain shell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// One-line note shown in the pane.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// The restored pane; absent in a dry run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane_id: Option<String>,
    /// Why the pane could not be restored; the pane shows it with `command`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// One workspace in a restore plan or outcome.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct WorkspaceRestoreEntry {
    pub workspace_id: String,
    pub label: String,
    pub mode: WorkspaceRestoreMode,
    pub panes: Vec<WorkspaceRestorePane>,
    /// Why the workspace could not be rebuilt; its snapshot is kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct WorkspaceRenameParams {
    pub workspace_id: String,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct WorkspaceMoveParams {
    pub workspace_id: String,
    pub insert_index: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct WorkspaceMoveBlockParams {
    pub workspace_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before_workspace_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct WorkspaceReportMetadataParams {
    pub workspace_id: String,
    pub source: String,
    #[schemars(schema_with = "super::common::metadata_token_patch_schema")]
    pub tokens: HashMap<String, Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seq: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1, max = 86_400_000))]
    pub ttl_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct WorkspaceInfo {
    pub workspace_id: String,
    pub number: usize,
    pub label: String,
    pub focused: bool,
    pub pane_count: usize,
    pub tab_count: usize,
    pub active_tab_id: String,
    pub agent_status: AgentStatus,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    #[schemars(schema_with = "super::common::metadata_token_values_schema")]
    pub tokens: HashMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<WorkspaceWorktreeInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct WorkspaceWorktreeInfo {
    pub repo_key: String,
    pub repo_name: String,
    pub repo_root: String,
    pub checkout_path: String,
    pub is_linked_worktree: bool,
}
