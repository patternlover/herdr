//! Folder rows for the machines panel (`agent_panel_sort = "folders"`).
//!
//! A client-side view over the endpoint snapshot: the real workspaces stay untouched,
//! the panel just groups every pane of the machine by its working directory and lists
//! one row per folder, in the same order as the folder tree under the Agent panel.
//! The model is pure data so it can be tested without a terminal.

use std::collections::HashMap;

use crate::api::schema::AgentStatus;
use crate::protocol::{ClientShellPane, ClientShellSnapshot, ClientShellWorkspace};

use super::agent_sidebar::display_folder;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct FolderWorkspace {
    /// Display folder, `~/dev/work` or `/srv/data`.
    pub(super) folder: String,
    /// Last path component: `work`, `~` for home, `/` for root.
    pub(super) label: String,
    /// Branch of the workspace that lives in this folder, when there is one.
    pub(super) branch: Option<String>,
    /// Most urgent agent state among the panes of the folder.
    pub(super) status: AgentStatus,
    /// The focused pane sits in this folder (active endpoint only).
    pub(super) focused: bool,
    /// Every pane of the folder, in panel order; the first one is the click fallback.
    pub(super) pane_ids: Vec<String>,
}

/// Whether the machines panel lists folders instead of real workspaces: same condition
/// as the folder tree under the Agent panel, so both panels switch together.
pub(super) fn folders_panel(
    config: &super::ClientShellConfig,
    agent_view_label: Option<&str>,
) -> bool {
    config.agent_panel_sort == crate::config::AgentPanelSortConfig::Folders
        && agent_view_label.is_none()
}

/// Groups every pane of the snapshot by folder, in the order of the folder tree.
pub(super) fn folder_workspaces(
    snapshot: &ClientShellSnapshot,
    endpoint_active: bool,
) -> Vec<FolderWorkspace> {
    let branches = workspace_folder_branches(snapshot);
    let mut order = Vec::new();
    let mut panes_by_folder = HashMap::<String, Vec<&ClientShellPane>>::new();
    for pane in &snapshot.panes {
        let Some(folder) = pane_folder(snapshot, pane) else {
            // No cwd and no workspace cwd to fall back on: the pane has no folder row.
            continue;
        };
        if !panes_by_folder.contains_key(&folder) {
            order.push(folder.clone());
        }
        panes_by_folder.entry(folder).or_default().push(pane);
    }
    let mut rows = order
        .into_iter()
        .map(|folder| {
            let panes = panes_by_folder.remove(&folder).unwrap_or_default();
            let pane_ids = panes
                .iter()
                .map(|pane| pane.pane_id.clone())
                .collect::<Vec<_>>();
            let status = panes
                .iter()
                .filter_map(|pane| {
                    snapshot
                        .agents
                        .iter()
                        .find(|agent| agent.pane_id == pane.pane_id)
                })
                .map(|agent| agent.agent_status)
                .max_by_key(|status| super::status_priority(*status))
                .unwrap_or(AgentStatus::Unknown);
            let focused = endpoint_active
                && snapshot
                    .focused_pane_id
                    .as_deref()
                    .is_some_and(|pane_id| pane_ids.iter().any(|candidate| candidate == pane_id));
            FolderWorkspace {
                label: folder_label(&folder),
                branch: branches
                    .get(&folder)
                    .cloned()
                    .or_else(|| agent_branch_token(snapshot, &pane_ids)),
                folder,
                status,
                focused,
                pane_ids,
            }
        })
        .collect::<Vec<_>>();
    rows.sort_by_cached_key(|row| super::folder_tree::tree_sort_key(&row.folder));
    rows
}

/// Rows of one folder, resolved through the user's `[ui.sidebar.spaces]` config.
pub(super) fn rows(
    folder: &FolderWorkspace,
    config: &crate::config::SpacesSidebarConfig,
) -> Vec<Vec<crate::ui::ResolvedToken>> {
    let tokens = HashMap::new();
    crate::ui::sidebar_space_rows(
        config,
        crate::ui::SpaceTokenContext {
            workspace: &folder.label,
            branch: folder.branch.as_deref(),
            state_text: super::status_text(folder.status),
            ahead_behind: None,
            tokens: &tokens,
            suppress_git_details: false,
        },
    )
}

/// Folder row a pane belongs to, used by clicks to recover the folder of a row.
pub(super) fn pane_folder_of(snapshot: &ClientShellSnapshot, pane_id: &str) -> Option<String> {
    let pane = snapshot.panes.iter().find(|pane| pane.pane_id == pane_id)?;
    pane_folder(snapshot, pane)
}

/// Pane ids sitting in `folder`, in panel order.
pub(super) fn pane_ids_in(snapshot: &ClientShellSnapshot, folder: &str) -> Vec<String> {
    snapshot
        .panes
        .iter()
        .filter(|pane| pane_folder(snapshot, pane).as_deref() == Some(folder))
        .map(|pane| pane.pane_id.clone())
        .collect()
}

fn pane_folder(snapshot: &ClientShellSnapshot, pane: &ClientShellPane) -> Option<String> {
    pane.cwd
        .as_deref()
        .or(pane.foreground_cwd.as_deref())
        .filter(|cwd| !cwd.trim().is_empty())
        .map(display_folder)
        .or_else(|| {
            // A pane that reports no cwd still gets a row: fall back to the cwd the
            // endpoint would use for a new pane in its workspace.
            snapshot
                .workspaces
                .iter()
                .find(|workspace| workspace.workspace_id == pane.workspace_id)
                .map(|workspace| workspace.new_workspace_cwd.as_str())
                .filter(|cwd| !cwd.trim().is_empty())
                .map(display_folder)
        })
}

/// Branch reported by an agent of the folder in its `branch` metadata token. The
/// endpoint computes `workspace.branch` only for the workspace's own folder, so a tab
/// in another repo of the same workspace has no branch otherwise.
fn agent_branch_token(snapshot: &ClientShellSnapshot, pane_ids: &[String]) -> Option<String> {
    pane_ids.iter().find_map(|pane_id| {
        snapshot
            .agents
            .iter()
            .find(|agent| &agent.pane_id == pane_id)?
            .tokens
            .iter()
            .find(|(key, value)| key == "branch" && !value.trim().is_empty())
            .map(|(_, value)| value.clone())
    })
}

/// Branch per folder, taken from the workspace that lives in it.
fn workspace_folder_branches(snapshot: &ClientShellSnapshot) -> HashMap<String, String> {
    let mut branches = HashMap::new();
    for workspace in &snapshot.workspaces {
        let Some(branch) = workspace.branch.as_deref() else {
            continue;
        };
        let Some(folder) = workspace_folder(snapshot, workspace) else {
            continue;
        };
        branches.entry(folder).or_insert_with(|| branch.to_owned());
    }
    branches
}

/// Folder a workspace itself sits in: its first tab's first pane, the pane the
/// workspace was created with. `new_workspace_cwd` is not usable here because it
/// follows the focused pane, so it moves as soon as the user `cd`s elsewhere.
fn workspace_folder(
    snapshot: &ClientShellSnapshot,
    workspace: &ClientShellWorkspace,
) -> Option<String> {
    let root_tab = snapshot
        .tabs
        .iter()
        .filter(|tab| tab.workspace_id == workspace.workspace_id)
        .min_by_key(|tab| tab.number)?;
    let root_pane = snapshot
        .panes
        .iter()
        .find(|pane| pane.tab_id == root_tab.tab_id)?;
    pane_folder(snapshot, root_pane)
}

/// Last path component, with `~` for home and `/` for root.
pub(super) fn folder_label(folder: &str) -> String {
    if folder == "~" || folder == "/" {
        return folder.to_owned();
    }
    folder
        .trim_end_matches('/')
        .rsplit('/')
        .find(|part| !part.is_empty())
        .map_or_else(|| folder.to_owned(), str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::schema::AgentStatus;
    use crate::client::shell::tests::snapshot;
    use crate::protocol::{ClientShellAgent, ClientShellTab};

    fn pane(id: &str, tab: &str, cwd: &str) -> ClientShellPane {
        ClientShellPane {
            pane_id: id.into(),
            workspace_id: "ws_1".into(),
            tab_id: tab.into(),
            label: None,
            cwd: Some(cwd.into()),
            foreground_cwd: None,
            focused: false,
            right_click_passthrough: false,
        }
    }

    fn tab(number: usize, id: &str) -> ClientShellTab {
        let mut tab = snapshot().tabs[0].clone();
        tab.tab_id = id.into();
        tab.number = number;
        tab.focused = number == 1;
        tab
    }

    fn agent(pane_id: &str, tab_id: &str, status: AgentStatus) -> ClientShellAgent {
        ClientShellAgent {
            pane_id: pane_id.into(),
            workspace_id: "ws_1".into(),
            tab_id: tab_id.into(),
            name: Some(pane_id.into()),
            display_agent: None,
            agent: Some("pi".into()),
            title: None,
            terminal_title: None,
            terminal_title_stripped: None,
            agent_status: status,
            state_change_seq: 0,
            state_labels: Vec::new(),
            tokens: Vec::new(),
            focused: false,
        }
    }

    /// One workspace labelled `ambient-harness` with three tabs: two panes under
    /// `~/dev/ambient-harness`, one under `~/dev/serverlover`.
    fn real_case() -> ClientShellSnapshot {
        let mut snapshot = snapshot();
        let home = "/Users/edo";
        snapshot.workspaces[0].label = "ambient-harness".into();
        snapshot.workspaces[0].new_workspace_cwd = format!("{home}/dev/ambient-harness");
        snapshot.workspaces[0].branch = Some("folder-sidebar".into());
        let workspace_id = snapshot.workspaces[0].workspace_id.clone();
        snapshot.tabs = vec![tab(1, "tab_1"), tab(2, "tab_2"), tab(3, "tab_3")];
        for tab in &mut snapshot.tabs {
            tab.workspace_id = workspace_id.clone();
        }
        snapshot.panes = vec![
            pane("pane_1", "tab_1", &format!("{home}/dev/ambient-harness")),
            pane("pane_2", "tab_2", &format!("{home}/dev/ambient-harness")),
            pane("pane_3", "tab_3", &format!("{home}/dev/serverlover")),
        ];
        snapshot.focused_pane_id = Some("pane_1".into());
        snapshot.focused_tab_id = Some("tab_1".into());
        snapshot.agents = vec![
            agent("pane_1", "tab_1", AgentStatus::Idle),
            agent("pane_3", "tab_3", AgentStatus::Working),
        ];
        snapshot
    }

    fn summary(rows: &[FolderWorkspace]) -> Vec<(String, String, Option<String>, AgentStatus)> {
        rows.iter()
            .map(|row| {
                (
                    row.folder.clone(),
                    row.label.clone(),
                    row.branch.clone(),
                    row.status,
                )
            })
            .collect()
    }

    #[test]
    fn one_row_per_pane_folder_in_tree_order() {
        let rows = folder_workspaces(&real_case(), true);
        assert_eq!(
            summary(&rows),
            [
                (
                    "~/dev/ambient-harness".to_string(),
                    "ambient-harness".to_string(),
                    Some("folder-sidebar".to_string()),
                    AgentStatus::Idle,
                ),
                (
                    "~/dev/serverlover".to_string(),
                    "serverlover".to_string(),
                    None,
                    AgentStatus::Working,
                ),
            ]
        );
        assert_eq!(rows[0].pane_ids, ["pane_1", "pane_2"]);
        assert_eq!(rows[1].pane_ids, ["pane_3"]);
        assert!(rows[0].focused);
        assert!(!rows[1].focused);
    }

    #[test]
    fn an_agent_branch_token_fills_folders_the_workspace_does_not_cover() {
        let mut snapshot = real_case();
        snapshot.agents[1].tokens = vec![("branch".into(), "main".into())];
        // The workspace's own branch wins over a token in its own folder.
        snapshot.agents[0].tokens = vec![("branch".into(), "other".into())];
        let rows = folder_workspaces(&snapshot, true);
        assert_eq!(rows[0].branch.as_deref(), Some("folder-sidebar"));
        assert_eq!(rows[1].branch.as_deref(), Some("main"));
    }

    #[test]
    fn focus_only_counts_on_the_active_endpoint() {
        let rows = folder_workspaces(&real_case(), false);
        assert!(rows.iter().all(|row| !row.focused));
    }

    #[test]
    fn folder_order_matches_the_agent_tree() {
        let mut snapshot = snapshot();
        snapshot.panes = vec![
            pane("pane_1", "tab_1", "/srv/data"),
            pane("pane_2", "tab_1", "/Users/edo/dev"),
            pane("pane_3", "tab_1", "/Users/edo/dev/ambient"),
        ];
        let folders = folder_workspaces(&snapshot, true)
            .into_iter()
            .map(|row| row.folder)
            .collect::<Vec<_>>();
        let mut expected = vec!["~/dev/ambient", "~/dev", "/srv/data"];
        expected.sort_by_key(|folder| super::super::folder_tree::tree_sort_key(folder));
        assert_eq!(folders, expected);
    }

    #[test]
    fn a_pane_without_cwd_uses_the_workspace_cwd() {
        let mut snapshot = snapshot();
        snapshot.workspaces[0].new_workspace_cwd = "/Users/edo/dev/serverlover".into();
        snapshot.panes[0].cwd = None;
        snapshot.panes[0].foreground_cwd = None;
        let rows = folder_workspaces(&snapshot, true);
        // The workspace sits in this folder itself, so its branch is shown.
        assert_eq!(
            summary(&rows),
            [(
                "~/dev/serverlover".to_string(),
                "serverlover".to_string(),
                Some("main".to_string()),
                AgentStatus::Unknown,
            )]
        );
    }

    #[test]
    fn labels_are_the_last_path_component() {
        assert_eq!(folder_label("~/dev/ambient-harness"), "ambient-harness");
        assert_eq!(folder_label("~/dev/ambient-harness/"), "ambient-harness");
        assert_eq!(folder_label("~/dev"), "dev");
        assert_eq!(folder_label("~"), "~");
        assert_eq!(folder_label("/"), "/");
        assert_eq!(folder_label("/srv/data"), "data");
    }
}
