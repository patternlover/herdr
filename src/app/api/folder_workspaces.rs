//! Fork: one workspace per folder (`terminal.folder_workspaces = true`).
//!
//! When a pane's shell reports a new cwd (OSC 7) whose folder differs from its
//! workspace's folder, the pane moves to a new tab of the workspace that owns
//! that folder, or to a new workspace when none does. A folder is the Git
//! checkout root when the cwd is inside one, otherwise the cwd itself. Home and
//! `/` never claim a workspace, and Herdr-managed worktree workspaces are left
//! alone.

use std::path::{Path, PathBuf};

use super::App;
use crate::api::schema::{PaneMoveDestination, PaneMoveParams};
use crate::events::AppEvent;
use crate::layout::PaneId;

pub(super) struct FolderWorkspaceMove {
    pane_id: PaneId,
    cwd: PathBuf,
}

/// Folder identity of a path: canonical Git checkout root, else the canonical
/// path. `None` for home and the filesystem root.
pub(crate) fn folder_key(path: &Path) -> Option<PathBuf> {
    let key = crate::workspace::git_space_metadata(path)
        .map(|space| PathBuf::from(space.checkout_key))
        .unwrap_or_else(|| std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf()));
    // The filesystem root has no parent: it never claims a workspace.
    key.parent()?;
    let home = std::env::var_os("HOME").map(PathBuf::from);
    if let Some(home) = home {
        let home = std::fs::canonicalize(&home).unwrap_or(home);
        if key == home {
            return None;
        }
    }
    Some(key)
}

impl App {
    /// Read before `AppState` applies the event: only an actual cwd change counts,
    /// so session restore and fresh panes never move anything.
    pub(super) fn folder_workspace_candidate(&self, ev: &AppEvent) -> Option<FolderWorkspaceMove> {
        if !self.state.folder_workspaces {
            return None;
        }
        let AppEvent::TerminalCwdReported { pane_id, cwd } = ev else {
            return None;
        };
        if !cwd.is_absolute() || !cwd.is_dir() {
            return None;
        }
        let (_, pane) = self.find_pane(*pane_id)?;
        let previous = &self.state.terminals.get(&pane.attached_terminal_id)?.cwd;
        (previous != cwd).then(|| FolderWorkspaceMove {
            pane_id: *pane_id,
            cwd: cwd.clone(),
        })
    }

    pub(super) fn apply_folder_workspace_move(&mut self, candidate: FolderWorkspaceMove) {
        let FolderWorkspaceMove { pane_id, cwd } = candidate;
        let Some(target_key) = folder_key(&cwd) else {
            return;
        };
        let Some((ws_idx, _)) = self.find_pane(pane_id) else {
            return;
        };
        let ws = &self.state.workspaces[ws_idx];
        if ws.worktree_space.is_some() {
            return;
        }
        if folder_key(&ws.identity_cwd).as_ref() == Some(&target_key) {
            return;
        }
        let alone = ws.tabs.len() == 1 && ws.tabs[0].panes.len() == 1;
        let focus = self.state.active == Some(ws_idx) && ws.focused_pane_id() == Some(pane_id);
        let target_ws_idx = self
            .state
            .workspaces
            .iter()
            .enumerate()
            .find(|(idx, other)| {
                *idx != ws_idx
                    && other.worktree_space.is_none()
                    && folder_key(&other.identity_cwd).as_ref() == Some(&target_key)
            })
            .map(|(idx, _)| idx);

        let destination = match target_ws_idx {
            // Lone pane and no workspace for the folder yet: the workspace itself
            // becomes the folder's, keeping its id and sidebar position.
            None if alone => {
                self.state.workspaces[ws_idx].identity_cwd = target_key;
                self.state.mark_session_dirty();
                self.schedule_session_save();
                self.emit_workspace_updated(ws_idx);
                return;
            }
            None => PaneMoveDestination::NewWorkspace {
                label: None,
                tab_label: None,
            },
            Some(target_ws_idx) => PaneMoveDestination::NewTab {
                workspace_id: Some(self.public_workspace_id(target_ws_idx)),
                label: None,
            },
        };
        let Some(public_pane_id) = self.public_pane_id(ws_idx, pane_id) else {
            return;
        };
        let response = self.handle_pane_move(
            "folder-workspaces".into(),
            PaneMoveParams {
                pane_id: public_pane_id,
                destination,
                focus,
            },
        );
        tracing::debug!(cwd = %cwd.display(), %response, "folder workspace move");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{config::Config, workspace::Workspace};
    use ratatui::layout::Direction;

    fn temp_folder(name: &str, git: bool) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("herdr-folder-ws-{}-{name}", std::process::id()));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        if git {
            std::fs::create_dir_all(dir.join(".git/objects")).unwrap();
            std::fs::create_dir_all(dir.join(".git/refs")).unwrap();
            std::fs::write(dir.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
        }
        std::fs::canonicalize(dir).unwrap()
    }

    fn app(enabled: bool, workspaces: Vec<(Workspace, &Path)>) -> App {
        let mut config = Config::default();
        config.terminal.folder_workspaces = enabled;
        let (_api_tx, api_rx) = tokio::sync::mpsc::unbounded_channel();
        let mut app = App::new(
            &config,
            crate::app::AppPolicy::TEST,
            None,
            api_rx,
            crate::api::EventHub::default(),
        );
        app.state.workspaces = workspaces
            .into_iter()
            .map(|(mut ws, cwd)| {
                ws.identity_cwd = cwd.to_path_buf();
                ws
            })
            .collect();
        app.state.ensure_test_terminals();
        app.state.active = Some(0);
        app
    }

    fn cd(app: &mut App, pane_id: PaneId, cwd: &Path) {
        app.handle_internal_event(AppEvent::TerminalCwdReported {
            pane_id,
            cwd: cwd.to_path_buf(),
        });
    }

    fn workspace_of(app: &App, pane_id: PaneId) -> usize {
        app.find_pane(pane_id).unwrap().0
    }

    #[tokio::test]
    async fn lone_pane_retargets_its_workspace() {
        let a = temp_folder("lone-a", false);
        let b = temp_folder("lone-b", true);
        let mut app = app(true, vec![(Workspace::test_new("a"), &a)]);
        let id = app.state.workspaces[0].id.clone();
        let pane = app.state.workspaces[0].tabs[0].root_pane;

        cd(&mut app, pane, &b.join("sub"));

        assert_eq!(app.state.workspaces.len(), 1);
        assert_eq!(app.state.workspaces[0].id, id);
        assert_eq!(folder_key(&app.state.workspaces[0].identity_cwd), Some(b));
    }

    #[tokio::test]
    async fn split_pane_moves_to_new_workspace() {
        let a = temp_folder("split-a", false);
        let b = temp_folder("split-b", false);
        let mut ws = Workspace::test_new("a");
        let moving = ws.test_split(Direction::Horizontal);
        let mut app = app(true, vec![(ws, &a)]);

        cd(&mut app, moving, &b);

        assert_eq!(app.state.workspaces.len(), 2);
        let target = workspace_of(&app, moving);
        assert_eq!(target, 1);
        assert_eq!(folder_key(&app.state.workspaces[1].identity_cwd), Some(b));
        assert_eq!(app.state.workspaces[0].tabs[0].panes.len(), 1);
    }

    #[tokio::test]
    async fn pane_joins_existing_folder_workspace_in_new_tab() {
        let a = temp_folder("join-a", false);
        let b = temp_folder("join-b", true);
        let mut ws = Workspace::test_new("a");
        let moving = ws.test_split(Direction::Vertical);
        let mut app = app(true, vec![(ws, &a), (Workspace::test_new("b"), &b)]);

        cd(&mut app, moving, &b.join("sub"));

        assert_eq!(app.state.workspaces.len(), 2);
        assert_eq!(workspace_of(&app, moving), 1);
        assert_eq!(app.state.workspaces[1].tabs.len(), 2);
    }

    #[tokio::test]
    async fn same_repo_subfolder_home_and_disabled_do_nothing() {
        let a = temp_folder("noop-a", true);
        let b = temp_folder("noop-b", false);
        let home = std::fs::canonicalize(std::env::var_os("HOME").unwrap()).unwrap();

        let mut ws = Workspace::test_new("a");
        let pane = ws.test_split(Direction::Horizontal);
        let mut enabled = app(true, vec![(ws, &a)]);
        cd(&mut enabled, pane, &a.join("sub"));
        cd(&mut enabled, pane, &home);
        assert_eq!(enabled.state.workspaces.len(), 1);

        let mut ws = Workspace::test_new("a");
        let pane = ws.test_split(Direction::Horizontal);
        let mut disabled = app(false, vec![(ws, &a)]);
        cd(&mut disabled, pane, &b);
        assert_eq!(disabled.state.workspaces.len(), 1);
    }
}
