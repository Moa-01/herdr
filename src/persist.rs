//! Session persistence — save/restore workspaces, layouts, and working directories.
//!
//! Stored at `~/.config/herdr/session.json`.
//! Optional pane screen history is stored separately at `session-history.json`.
//! Installed plugins are persisted separately at `plugins.json`.

mod io;
pub mod plugin_registry;
mod restore;
mod snapshot;
mod sweep;
mod writer;

pub use self::io::{clear_history, load, load_history};
pub use self::restore::restore;
pub(crate) use self::restore::restored_worktree_space_membership;
#[cfg(unix)]
pub use self::restore::{handoff_pane_aliases, restore_handoff};
pub(crate) use self::restore::{
    restore_sweep_workspace, sweep_pane_resume_plan, RestoreRuntimeContext,
};
pub(crate) use self::snapshot::PaneSnapshot;
pub use self::snapshot::{
    capture, capture_history, LayoutSnapshot, SessionHistorySnapshot, SessionSnapshot, TabSnapshot,
    WorkspaceSnapshot,
};
pub(crate) use self::sweep::{
    capture_sweep, delete_sweep_snapshot, keep_closed_panes, load_sweep_snapshot,
    merge_sweep_snapshot, record_kept_pane, reinsert_position, revert_sweep_snapshot,
    SnapshotPaneRef, SweepSnapshot, SweptPane,
};
pub(crate) use self::writer::SessionWriter;
