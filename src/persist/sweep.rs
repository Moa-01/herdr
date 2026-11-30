//! Sweep snapshots: what a sweep closed in one workspace, kept on disk until
//! a restore brings it back.
//!
//! Stored as `sweep-<workspace id>.json` next to `session.json`. The file
//! reuses the session shapes: `workspace.tabs` holds every tab the sweep
//! touched with its whole split tree as it was at sweep time, and `panes`
//! holds only the panes the sweep closed. A full sweep closes every leaf; in a
//! partial sweep the leaves missing from `panes` are panes that stayed open.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::io::{clear_path, save_json_to_path};
use super::snapshot::{
    capture_workspace, DirectionSnapshot, LayoutSnapshot, WorkspaceSnapshot, SNAPSHOT_VERSION,
};
use crate::layout::PaneId;
use crate::terminal::{TerminalId, TerminalRuntimeRegistry, TerminalState};
use crate::workspace::Workspace;

#[derive(Serialize, Deserialize)]
pub(crate) struct SweepSnapshot {
    #[serde(default)]
    pub version: u32,
    /// Public number of the fresh pane the last full sweep kept; restore
    /// rebuilds the original tabs in place of it while it is all that is left.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kept_pane: Option<usize>,
    pub workspace: WorkspaceSnapshot,
}

/// A pane in a sweep snapshot: its tab's index and its snapshot pane id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct SnapshotPaneRef {
    pub tab: usize,
    pub pane: u32,
}

/// A pane a sweep closes, with what restore needs to start it again.
pub(crate) struct SweptPane {
    pub pane_id: PaneId,
    /// Foreground command of a non-agent pane.
    pub command: Option<Vec<String>>,
    /// Label of the agent an agent pane holds.
    pub agent: Option<String>,
}

/// Captures the tabs of `ws` that hold a pane in `closing`, keeping only the
/// closing panes, each with its foreground command when it has one and its
/// agent label when it holds an agent.
pub(crate) fn capture_sweep(
    ws: &Workspace,
    terminals: &std::collections::HashMap<TerminalId, TerminalState>,
    terminal_runtimes: &TerminalRuntimeRegistry,
    closing: &[SweptPane],
) -> SweepSnapshot {
    let mut workspace = capture_workspace(ws, terminals, terminal_runtimes);
    let tabs = std::mem::take(&mut workspace.tabs);
    let numbers = std::mem::take(&mut workspace.public_tab_numbers);
    let active = workspace.active_tab;
    workspace.active_tab = 0;
    for (index, (mut tab, number)) in tabs.into_iter().zip(numbers).enumerate() {
        tab.panes.retain(|raw, pane| {
            let Some(swept) = closing.iter().find(|swept| swept.pane_id.raw() == *raw) else {
                return false;
            };
            pane.command_argv = swept.command.clone();
            pane.swept_agent = swept.agent.clone();
            true
        });
        if tab.panes.is_empty() {
            continue;
        }
        if index == active {
            workspace.active_tab = workspace.tabs.len();
        }
        workspace.tabs.push(tab);
        workspace.public_tab_numbers.push(number);
    }
    SweepSnapshot {
        version: SNAPSHOT_VERSION,
        kept_pane: None,
        workspace,
    }
}

pub(crate) fn sweep_snapshot_path(dir: &Path, workspace_id: &str) -> Option<PathBuf> {
    // Ids come from callers; refuse anything that could leave `dir`.
    (!workspace_id.is_empty() && workspace_id.chars().all(|c| c.is_ascii_alphanumeric()))
        .then(|| dir.join(format!("sweep-{workspace_id}.json")))
}

fn bad_id(workspace_id: &str) -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::InvalidInput,
        format!("invalid workspace id {workspace_id:?}"),
    )
}

pub(crate) fn save_sweep_snapshot(
    dir: &Path,
    workspace_id: &str,
    snapshot: &SweepSnapshot,
) -> std::io::Result<()> {
    let path = sweep_snapshot_path(dir, workspace_id).ok_or_else(|| bad_id(workspace_id))?;
    save_json_to_path(&path, snapshot)
}

/// The stored snapshot and the file text it was read from; `None` when the
/// workspace has none. A file that cannot be read or parsed, or that comes
/// from a newer herdr, is an error, never "no snapshot".
fn read_sweep_snapshot(
    dir: &Path,
    workspace_id: &str,
) -> std::io::Result<Option<(SweepSnapshot, String)>> {
    let path = sweep_snapshot_path(dir, workspace_id).ok_or_else(|| bad_id(workspace_id))?;
    let content = match std::fs::read_to_string(&path) {
        Ok(content) => content,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err),
    };
    let snapshot = serde_json::from_str::<SweepSnapshot>(&content).map_err(|err| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("unreadable sweep snapshot {}: {err}", path.display()),
        )
    })?;
    if snapshot.version > SNAPSHOT_VERSION {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!(
                "sweep snapshot {} is from a newer herdr version",
                path.display()
            ),
        ));
    }
    Ok(Some((snapshot, content)))
}

pub(crate) fn load_sweep_snapshot(dir: &Path, workspace_id: &str) -> Option<SweepSnapshot> {
    match read_sweep_snapshot(dir, workspace_id) {
        Ok(snapshot) => snapshot.map(|(snapshot, _)| snapshot),
        Err(err) => {
            tracing::warn!(workspace_id, err = %err, "ignoring sweep snapshot");
            None
        }
    }
}

/// The file text a merge replaced (`None`: there was no file), for
/// [`revert_sweep_snapshot`].
pub(crate) struct ReplacedSweepSnapshot(Option<String>);

/// Saves `new`, merged into the workspace's existing snapshot when it has one.
/// A tab already in the snapshot gains the newly closed panes when its stored
/// split tree still holds them; otherwise the tab is added as its own entry.
/// Fails without touching the file when the existing snapshot is unreadable.
pub(crate) fn merge_sweep_snapshot(
    dir: &Path,
    workspace_id: &str,
    new: SweepSnapshot,
) -> std::io::Result<ReplacedSweepSnapshot> {
    let Some((mut merged, previous)) = read_sweep_snapshot(dir, workspace_id)? else {
        save_sweep_snapshot(dir, workspace_id, &new)?;
        return Ok(ReplacedSweepSnapshot(None));
    };
    merged.kept_pane = new.kept_pane;
    let ws = &mut merged.workspace;
    // Raw pane ids restart after a server restart; public pane numbers do not.
    // Move the new ids into the file's id space through the public numbers.
    let stored = ws.raw_pane_ids_by_number();
    let mut next_raw = ws
        .tabs
        .iter()
        .flat_map(|tab| tab.layout.pane_ids())
        .chain(ws.public_pane_numbers.keys().copied())
        .max()
        .unwrap_or(0)
        + 1;
    let mut new_ids = HashMap::new();
    for raw in new
        .workspace
        .tabs
        .iter()
        .flat_map(|tab| tab.layout.pane_ids())
    {
        let number = new.workspace.public_pane_numbers.get(&raw).copied();
        let id = number.and_then(|number| stored.get(&number).copied());
        let id = *new_ids.entry(raw).or_insert_with(|| {
            id.unwrap_or_else(|| {
                if raw >= next_raw {
                    next_raw = raw + 1;
                    return raw;
                }
                next_raw += 1;
                next_raw - 1
            })
        });
        if let Some(number) = number {
            ws.public_pane_numbers.insert(id, number);
        }
    }
    let map = |raw: u32| new_ids.get(&raw).copied().unwrap_or(raw);
    for (mut tab, number) in new
        .workspace
        .tabs
        .into_iter()
        .zip(new.workspace.public_tab_numbers)
    {
        remap_layout(&mut tab.layout, &map);
        tab.panes = tab
            .panes
            .into_iter()
            .map(|(raw, p)| (map(raw), p))
            .collect();
        tab.focused = tab.focused.map(map);
        tab.root_pane = tab.root_pane.map(map);
        let existing = ws
            .public_tab_numbers
            .iter()
            .zip(ws.tabs.iter_mut())
            .find(|(n, old)| {
                **n == number
                    && tab
                        .panes
                        .keys()
                        .all(|id| old.layout.pane_ids().contains(id))
            })
            .map(|(_, old)| old);
        match existing {
            Some(old) => old.panes.extend(tab.panes),
            None => {
                ws.tabs.push(tab);
                ws.public_tab_numbers.push(number);
            }
        }
    }
    save_sweep_snapshot(dir, workspace_id, &merged)?;
    Ok(ReplacedSweepSnapshot(Some(previous)))
}

/// Undoes a merge for a sweep that was abandoned after it saved.
pub(crate) fn revert_sweep_snapshot(
    dir: &Path,
    workspace_id: &str,
    replaced: ReplacedSweepSnapshot,
) -> std::io::Result<()> {
    let path = sweep_snapshot_path(dir, workspace_id).ok_or_else(|| bad_id(workspace_id))?;
    match replaced.0 {
        Some(previous) => std::fs::write(path, previous),
        None => clear_path(&path),
    }
}

/// Records the public number of the fresh pane a full sweep kept, so restore
/// can tell whether the workspace is still just that pane.
pub(crate) fn record_kept_pane(
    dir: &Path,
    workspace_id: &str,
    public_pane_number: usize,
) -> std::io::Result<()> {
    let Some((mut snapshot, _)) = read_sweep_snapshot(dir, workspace_id)? else {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "no sweep snapshot to record the kept pane in",
        ));
    };
    snapshot.kept_pane = Some(public_pane_number);
    save_sweep_snapshot(dir, workspace_id, &snapshot)
}

pub(crate) fn delete_sweep_snapshot(dir: &Path, workspace_id: &str) -> std::io::Result<()> {
    clear_path(&sweep_snapshot_path(dir, workspace_id).ok_or_else(|| bad_id(workspace_id))?)
}

/// Drops the leaves of each tab that the sweep left open, keeping the split
/// positions of the closed panes (the layout of a tab restored as a new tab).
pub(crate) fn keep_closed_panes(ws: &mut WorkspaceSnapshot) {
    for tab in &mut ws.tabs {
        let layout = std::mem::replace(&mut tab.layout, LayoutSnapshot::Pane(0));
        tab.layout = prune_layout(layout, &|id| tab.panes.contains_key(&id)).unwrap_or(
            LayoutSnapshot::Pane(tab.panes.keys().copied().next().unwrap_or(0)),
        );
    }
}

/// Where closed pane `pane` goes back into its tab: one side of its recorded
/// split, beside the panes of the split's other side that are `open` now.
/// When none of them is (the tab changed since the sweep), the next split up
/// is used, and so on; at the top `anchors` is empty, meaning the whole tab.
pub(crate) struct Reinsert {
    pub direction: DirectionSnapshot,
    pub ratio: f32,
    pub pane_first: bool,
    pub anchors: Vec<u32>,
}

pub(crate) fn reinsert_position(
    layout: &LayoutSnapshot,
    pane: u32,
    open: &impl Fn(u32) -> bool,
) -> Reinsert {
    fn path_to<'a>(
        node: &'a LayoutSnapshot,
        pane: u32,
        path: &mut Vec<(&'a LayoutSnapshot, bool)>,
    ) -> bool {
        match node {
            LayoutSnapshot::Pane(id) => *id == pane,
            LayoutSnapshot::Split { first, second, .. } => {
                for (child, is_first) in [(first, true), (second, false)] {
                    path.push((node, is_first));
                    if path_to(child, pane, path) {
                        return true;
                    }
                    path.pop();
                }
                false
            }
        }
    }
    let mut path = Vec::new();
    path_to(layout, pane, &mut path);
    let mut placement = Reinsert {
        direction: DirectionSnapshot::Horizontal,
        ratio: 0.5,
        pane_first: false,
        anchors: Vec::new(),
    };
    for (node, pane_first) in path.into_iter().rev() {
        let LayoutSnapshot::Split {
            direction,
            ratio,
            first,
            second,
        } = node
        else {
            continue;
        };
        let sibling = if pane_first { second } else { first };
        let anchors: Vec<u32> = sibling
            .pane_ids()
            .into_iter()
            .filter(|id| open(*id))
            .collect();
        let found = !anchors.is_empty();
        placement = Reinsert {
            direction: *direction,
            ratio: *ratio,
            pane_first,
            anchors,
        };
        if found {
            break;
        }
    }
    placement
}

fn prune_layout(layout: LayoutSnapshot, keep: &impl Fn(u32) -> bool) -> Option<LayoutSnapshot> {
    match layout {
        LayoutSnapshot::Pane(id) => keep(id).then_some(LayoutSnapshot::Pane(id)),
        LayoutSnapshot::Split {
            direction,
            ratio,
            first,
            second,
        } => match (prune_layout(*first, keep), prune_layout(*second, keep)) {
            (Some(first), Some(second)) => Some(LayoutSnapshot::Split {
                direction,
                ratio,
                first: Box::new(first),
                second: Box::new(second),
            }),
            (Some(one), None) | (None, Some(one)) => Some(one),
            (None, None) => None,
        },
    }
}

fn remap_layout(layout: &mut LayoutSnapshot, map: &impl Fn(u32) -> u32) {
    match layout {
        LayoutSnapshot::Pane(pane) => *pane = map(*pane),
        LayoutSnapshot::Split { first, second, .. } => {
            remap_layout(first, map);
            remap_layout(second, map);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::persist::snapshot::{LayoutSnapshot, PaneSnapshot, TabSnapshot, WorkspaceSnapshot};
    use std::collections::HashMap;
    use std::path::PathBuf;

    fn temp_dir(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "herdr-sweep-tests-{}-{}-{}",
            name,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }

    fn pane(cwd: &str) -> PaneSnapshot {
        PaneSnapshot {
            cwd: cwd.into(),
            label: None,
            agent_name: None,
            managed_agent_kind: None,
            agent_session: None,
            agent_resume: None,
            launch_argv: None,
            command_argv: Some(vec!["npm".into(), "run".into(), "dev".into()]),
            swept_agent: None,
        }
    }

    /// One tab with a two-pane split; `closed` lists the panes the sweep closed.
    fn tab(closed: &[u32]) -> TabSnapshot {
        TabSnapshot {
            custom_name: Some("work".into()),
            layout: LayoutSnapshot::Split {
                direction: DirectionSnapshot::Horizontal,
                ratio: 0.3,
                first: Box::new(LayoutSnapshot::Pane(1)),
                second: Box::new(LayoutSnapshot::Pane(2)),
            },
            panes: closed
                .iter()
                .map(|id| (*id, pane(&format!("/src/{id}"))))
                .collect(),
            zoomed: false,
            focused: Some(1),
            root_pane: Some(1),
        }
    }

    fn snapshot(tabs: Vec<(usize, TabSnapshot)>) -> SweepSnapshot {
        let (numbers, tabs) = tabs.into_iter().unzip();
        SweepSnapshot {
            version: SNAPSHOT_VERSION,
            kept_pane: None,
            workspace: WorkspaceSnapshot {
                id: Some("w1".into()),
                custom_name: None,
                identity_cwd: "/src".into(),
                worktree_space: None,
                public_pane_numbers: HashMap::from([(1, 1), (2, 2)]),
                next_public_pane_number: 3,
                public_tab_numbers: numbers,
                next_public_tab_number: 3,
                tabs,
                active_tab: 0,
            },
        }
    }

    fn closed_panes(snapshot: &SweepSnapshot) -> Vec<(usize, Vec<u32>)> {
        let ws = &snapshot.workspace;
        ws.public_tab_numbers
            .iter()
            .zip(&ws.tabs)
            .map(|(number, tab)| {
                let mut ids: Vec<_> = tab.panes.keys().copied().collect();
                ids.sort();
                (*number, ids)
            })
            .collect()
    }

    #[test]
    fn saved_snapshot_loads_back() {
        let dir = temp_dir("round-trip");
        save_sweep_snapshot(&dir, "w1", &snapshot(vec![(1, tab(&[1, 2]))])).unwrap();

        let loaded = load_sweep_snapshot(&dir, "w1").expect("snapshot");

        assert_eq!(closed_panes(&loaded), vec![(1, vec![1, 2])]);
        let tab = &loaded.workspace.tabs[0];
        assert_eq!(tab.custom_name.as_deref(), Some("work"));
        assert!(matches!(tab.layout, LayoutSnapshot::Split { ratio, .. } if ratio == 0.3));
        assert_eq!(
            tab.panes[&2].command_argv,
            Some(vec!["npm".into(), "run".into(), "dev".into()])
        );
        assert!(dir.join("sweep-w1.json").exists(), "next to session.json");
        assert!(load_sweep_snapshot(&dir, "w2").is_none());
    }

    #[test]
    fn merge_adds_new_closures_to_the_existing_snapshot() {
        let dir = temp_dir("merge");
        merge_sweep_snapshot(&dir, "w1", snapshot(vec![(1, tab(&[2]))])).unwrap();

        merge_sweep_snapshot(
            &dir,
            "w1",
            snapshot(vec![(1, tab(&[1])), (2, tab(&[1, 2]))]),
        )
        .unwrap();

        let loaded = load_sweep_snapshot(&dir, "w1").unwrap();
        assert_eq!(
            closed_panes(&loaded),
            vec![(1, vec![1, 2]), (2, vec![1, 2])]
        );
    }

    #[test]
    fn merge_keeps_a_changed_tab_as_its_own_entry() {
        let dir = temp_dir("merge-changed");
        merge_sweep_snapshot(&dir, "w1", snapshot(vec![(1, tab(&[2]))])).unwrap();
        let mut changed = tab(&[]);
        changed.layout = LayoutSnapshot::Pane(7);
        changed.panes.insert(7, pane("/src/7"));

        merge_sweep_snapshot(&dir, "w1", snapshot(vec![(1, changed)])).unwrap();

        let loaded = load_sweep_snapshot(&dir, "w1").unwrap();
        assert_eq!(closed_panes(&loaded), vec![(1, vec![2]), (1, vec![7])]);
    }

    #[test]
    fn merge_tells_apart_panes_that_reuse_a_raw_id_after_a_restart() {
        let dir = temp_dir("merge-restart");
        merge_sweep_snapshot(&dir, "w1", snapshot(vec![(1, tab(&[2]))])).unwrap();
        let mut reused = tab(&[]);
        reused.layout = LayoutSnapshot::Pane(2);
        reused.panes.insert(2, pane("/src/other"));
        let mut after_restart = snapshot(vec![(1, reused)]);
        after_restart.workspace.public_pane_numbers = HashMap::from([(2, 5)]);

        merge_sweep_snapshot(&dir, "w1", after_restart).unwrap();

        let ws = load_sweep_snapshot(&dir, "w1").unwrap().workspace;
        let mut closed: Vec<_> = ws
            .tabs
            .iter()
            .flat_map(|tab| tab.panes.iter())
            .map(|(raw, pane)| (ws.public_pane_numbers[raw], pane.cwd.clone()))
            .collect();
        closed.sort();
        assert_eq!(
            closed,
            vec![
                (2, PathBuf::from("/src/2")),
                (5, PathBuf::from("/src/other"))
            ]
        );
    }

    #[test]
    fn merge_refuses_to_replace_a_snapshot_it_cannot_read() {
        let dir = temp_dir("merge-unreadable");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("sweep-w1.json");
        std::fs::write(&path, "not json").unwrap();

        assert!(merge_sweep_snapshot(&dir, "w1", snapshot(vec![(1, tab(&[1]))])).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "not json");

        let mut newer = snapshot(vec![(1, tab(&[2]))]);
        newer.version = SNAPSHOT_VERSION + 1;
        save_sweep_snapshot(&dir, "w1", &newer).unwrap();
        let stored = std::fs::read_to_string(&path).unwrap();
        assert!(merge_sweep_snapshot(&dir, "w1", snapshot(vec![(1, tab(&[1]))])).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), stored);
    }

    #[test]
    fn revert_puts_back_what_a_merge_replaced() {
        let dir = temp_dir("revert");
        let first = merge_sweep_snapshot(&dir, "w1", snapshot(vec![(1, tab(&[2]))])).unwrap();
        let second = merge_sweep_snapshot(&dir, "w1", snapshot(vec![(1, tab(&[1]))])).unwrap();

        revert_sweep_snapshot(&dir, "w1", second).unwrap();
        assert_eq!(
            closed_panes(&load_sweep_snapshot(&dir, "w1").unwrap()),
            vec![(1, vec![2])]
        );
        revert_sweep_snapshot(&dir, "w1", first).unwrap();
        assert!(load_sweep_snapshot(&dir, "w1").is_none());
    }

    #[test]
    fn a_new_sweep_replaces_the_recorded_kept_pane() {
        let dir = temp_dir("kept");
        merge_sweep_snapshot(&dir, "w1", snapshot(vec![(1, tab(&[1, 2]))])).unwrap();
        record_kept_pane(&dir, "w1", 7).unwrap();
        assert_eq!(load_sweep_snapshot(&dir, "w1").unwrap().kept_pane, Some(7));

        merge_sweep_snapshot(&dir, "w1", snapshot(vec![(2, tab(&[1]))])).unwrap();

        assert_eq!(load_sweep_snapshot(&dir, "w1").unwrap().kept_pane, None);
    }

    #[test]
    fn delete_removes_the_snapshot() {
        let dir = temp_dir("delete");
        save_sweep_snapshot(&dir, "w1", &snapshot(vec![(1, tab(&[1]))])).unwrap();

        delete_sweep_snapshot(&dir, "w1").unwrap();

        assert!(load_sweep_snapshot(&dir, "w1").is_none());
        delete_sweep_snapshot(&dir, "w1").unwrap();
    }

    #[test]
    fn workspace_ids_that_are_not_plain_names_are_refused() {
        let dir = temp_dir("bad-id");
        let snap = snapshot(vec![(1, tab(&[1]))]);

        assert!(save_sweep_snapshot(&dir, "../w1", &snap).is_err());
        assert!(load_sweep_snapshot(&dir, "../w1").is_none());
    }
}
