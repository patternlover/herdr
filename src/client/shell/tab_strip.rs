//! Tabs listed by the tab bar, shared by rendering, mouse and keyboard navigation.
//!
//! Stock modes list the tabs of the focused workspace. With `agent_panel_sort =
//! "folders"` the strip follows the folder rows of the sidebar instead: every tab of
//! the endpoint with a pane in the focused pane's folder, whichever workspace owns it.

use crate::protocol::{ClientShellSnapshot, ClientShellTab};

use super::folder_workspaces::{folders_panel, pane_folder_of, pane_ids_in};
use super::ClientShellConfig;

/// Tabs of the strip, in snapshot order: tabs of one workspace are always adjacent.
pub(super) fn strip_tabs<'a>(
    snapshot: &'a ClientShellSnapshot,
    config: &ClientShellConfig,
) -> Vec<&'a ClientShellTab> {
    if let Some(tab_ids) = folder_tab_ids(snapshot, config) {
        return snapshot
            .tabs
            .iter()
            .filter(|tab| tab_ids.contains(&tab.tab_id.as_str()))
            .collect();
    }
    snapshot
        .tabs
        .iter()
        .filter(|tab| Some(tab.workspace_id.as_str()) == snapshot.focused_workspace_id.as_deref())
        .collect()
}

/// `None` when the strip lists the focused workspace: stock modes, or a focused pane
/// without a known folder.
fn folder_tab_ids<'a>(
    snapshot: &'a ClientShellSnapshot,
    config: &ClientShellConfig,
) -> Option<Vec<&'a str>> {
    if !folders_panel(config, snapshot.agent_view_label.as_deref()) {
        return None;
    }
    let folder = pane_folder_of(snapshot, snapshot.focused_pane_id.as_deref()?)?;
    let pane_ids = pane_ids_in(snapshot, &folder);
    Some(
        snapshot
            .panes
            .iter()
            .filter(|pane| pane_ids.contains(&pane.pane_id))
            .map(|pane| pane.tab_id.as_str())
            .collect(),
    )
}

/// Limits a drop position to the tabs of `workspace_id`: a tab can only be reordered
/// inside its own workspace.
pub(super) fn clamp_to_workspace(
    strip: &[&ClientShellTab],
    workspace_id: &str,
    strip_index: usize,
) -> Option<usize> {
    let first = strip
        .iter()
        .position(|tab| tab.workspace_id == workspace_id)?;
    let last = strip
        .iter()
        .rposition(|tab| tab.workspace_id == workspace_id)?;
    Some(strip_index.clamp(first, last + 1))
}

/// Translates a drop position in the strip into the `insert_index` of `tab.move`, which
/// counts every tab of the workspace, including those the strip does not list.
pub(super) fn workspace_insert_index(
    snapshot: &ClientShellSnapshot,
    strip: &[&ClientShellTab],
    workspace_id: &str,
    strip_index: usize,
) -> Option<usize> {
    let strip_index = clamp_to_workspace(strip, workspace_id, strip_index)?;
    let position = |tab_id: &str| {
        snapshot
            .tabs
            .iter()
            .filter(|tab| tab.workspace_id == workspace_id)
            .position(|tab| tab.tab_id == tab_id)
    };
    match strip
        .get(strip_index)
        .filter(|tab| tab.workspace_id == workspace_id)
    {
        Some(tab) => position(&tab.tab_id),
        None => position(&strip.get(strip_index.checked_sub(1)?)?.tab_id).map(|index| index + 1),
    }
}
