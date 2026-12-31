//! Tab bar in folders mode: tabs grouped by folder across workspaces.

use super::*;
use crate::api::schema::Method;
use crate::input::KeybindAction;

/// (tab, workspace, folder), focus on the first tab. Workspace `ws_2` also owns a tab in
/// another folder, between its two `dev` tabs.
const TABS: [(&str, &str, &str); 5] = [
    ("backup", "ws_1", "/Users/edo/dev"),
    ("airpods", "ws_2", "/Users/edo/dev"),
    ("herdr", "ws_2", "/Users/edo/dev/herdr-fork"),
    ("gmail", "ws_2", "/Users/edo/dev"),
    ("fix", "ws_3", "/Users/edo/dev"),
];

fn three_workspaces(focused: &str) -> ClientShellSnapshot {
    let mut projected = snapshot();
    let workspace = projected.workspaces[0].clone();
    let tab = projected.tabs[0].clone();
    let pane = projected.panes[0].clone();
    projected.workspaces = ["ws_1", "ws_2", "ws_3"]
        .iter()
        .map(|id| {
            let mut workspace = workspace.clone();
            workspace.workspace_id = (*id).into();
            workspace.label = "dev".into();
            workspace
        })
        .collect();
    projected.agents.clear();
    projected.tabs.clear();
    projected.panes.clear();
    for (id, workspace_id, cwd) in TABS {
        let mut tab = tab.clone();
        tab.tab_id = id.into();
        tab.workspace_id = workspace_id.into();
        tab.label = id.into();
        tab.focused = id == focused;
        projected.tabs.push(tab);
        let mut pane = pane.clone();
        // The focused pane keeps the id of the `surface()` fixture.
        pane.pane_id = if id == focused {
            "pane_1".into()
        } else {
            format!("pane_{id}")
        };
        pane.workspace_id = workspace_id.into();
        pane.tab_id = id.into();
        pane.cwd = Some(cwd.into());
        pane.focused = id == focused;
        projected.panes.push(pane);
        if id == focused {
            projected.focused_workspace_id = Some(workspace_id.into());
            projected.focused_tab_id = Some(id.into());
            projected.focused_pane_id = Some("pane_1".into());
        }
    }
    projected
}

fn state(sort: &str, focused: &str) -> ClientShellState {
    let config =
        toml::from_str::<Config>(&format!("[ui]\nagent_panel_sort = \"{sort}\"\n")).unwrap();
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&config));
    state.set_snapshot(Box::new(three_workspaces(focused)));
    state.set_pane_surface(surface());
    state.compose(140, 20).expect("tab bar");
    state
}

fn shown(state: &ClientShellState) -> Vec<&str> {
    state.hits.tabs.iter().map(|(_, id)| id.as_str()).collect()
}

fn mouse(state: &mut ClientShellState, kind: MouseEventKind, x: u16, y: u16) -> ClientShellInput {
    state.handle_raw_events(vec![RawInputEvent::Mouse(MouseEvent {
        kind,
        column: x,
        row: y,
        modifiers: KeyModifiers::empty(),
    })])
}

fn method(outcome: &ClientShellInput) -> &Method {
    let [ClientShellAction::Endpoint { request, .. }] = &outcome.actions[..] else {
        panic!("expected one endpoint action");
    };
    &request.method
}

fn key(state: &mut ClientShellState, action: KeybindAction) -> Method {
    let mut outcome = ClientShellInput::default();
    state.record_binding(crate::input::KeybindMatch::Action(action), &mut outcome);
    method(&outcome).clone()
}

#[test]
fn folders_mode_lists_the_tabs_of_the_folder_from_every_workspace() {
    for focused in ["backup", "gmail", "fix"] {
        let state = state("folders", focused);
        assert_eq!(shown(&state), ["backup", "airpods", "gmail", "fix"]);
        assert_eq!(state.focused_tab_count(), 4);
    }
    assert_eq!(shown(&state("folders", "herdr")), ["herdr"]);
}

#[test]
fn stock_modes_list_the_focused_workspace() {
    assert_eq!(shown(&state("spaces", "backup")), ["backup"]);
    assert_eq!(
        shown(&state("spaces", "airpods")),
        ["airpods", "herdr", "gmail"]
    );
}

#[test]
fn a_split_tab_is_listed_once_and_follows_the_focused_pane() {
    let mut projected = three_workspaces("backup");
    let mut split = projected.panes[0].clone();
    split.pane_id = "pane_split".into();
    split.focused = false;
    projected.panes.push(split.clone());
    split.pane_id = "pane_other".into();
    split.cwd = Some("/Users/edo/dev/herdr-fork".into());
    projected.panes.push(split);
    let mut state = state("folders", "backup");
    state.set_snapshot(Box::new(projected.clone()));
    assert_eq!(state.focused_tab_count(), 4);
    projected.focused_pane_id = Some("pane_other".into());
    state.set_snapshot(Box::new(projected));
    assert_eq!(state.focused_tab_count(), 2);
}

#[test]
fn tab_navigation_crosses_workspaces() {
    let focus = |focused, action| match key(&mut state("folders", focused), action) {
        Method::TabFocus(target) => target.tab_id,
        other => panic!("unexpected {other:?}"),
    };
    assert_eq!(focus("backup", KeybindAction::NextTab), "airpods");
    assert_eq!(focus("airpods", KeybindAction::NextTab), "gmail");
    assert_eq!(focus("backup", KeybindAction::PreviousTab), "fix");
    assert_eq!(focus("backup", KeybindAction::SwitchTab(3)), "fix");

    let state = state("folders", "backup");
    for (index, exists) in [(3, true), (4, false)] {
        assert_eq!(
            state.indexed_navigation_target_exists(&crate::input::KeybindMatch::Action(
                KeybindAction::SwitchTab(index)
            )),
            exists
        );
    }
}

#[test]
fn clicking_a_tab_of_another_workspace_focuses_it() {
    let mut state = state("folders", "backup");
    let rect = state.hits.tabs[2].0;
    let left = MouseButton::Left;
    mouse(&mut state, MouseEventKind::Down(left), rect.x + 1, rect.y);
    let up = mouse(&mut state, MouseEventKind::Up(left), rect.x + 1, rect.y);
    assert!(matches!(method(&up), Method::TabFocus(target) if target.tab_id == "gmail"));
}

#[test]
fn moves_stay_in_the_workspace_and_count_its_hidden_tabs() {
    // `airpods` goes after `gmail`: position 3 in `ws_2`, which also owns `herdr`.
    assert!(matches!(
        key(&mut state("folders", "airpods"), KeybindAction::MoveTabNext),
        Method::TabMove(params) if params.tab_id == "airpods" && params.insert_index == 3
    ));

    // Dropping past the last tab of the strip stops at the end of `ws_2`.
    let mut state = state("folders", "backup");
    let airpods = state.hits.tabs[1].0;
    let last = state.hits.tabs[3].0;
    let left = MouseButton::Left;
    mouse(
        &mut state,
        MouseEventKind::Down(left),
        airpods.x + 1,
        airpods.y,
    );
    mouse(
        &mut state,
        MouseEventKind::Drag(left),
        last.right() - 1,
        last.y,
    );
    assert!(matches!(
        state.chrome_drag,
        Some(ClientChromeDrag::Tab {
            insert_index: Some(3),
            ..
        })
    ));
    let up = mouse(
        &mut state,
        MouseEventKind::Up(left),
        last.right() - 1,
        last.y,
    );
    assert!(matches!(
        method(&up),
        Method::TabMove(params) if params.tab_id == "airpods" && params.insert_index == 3
    ));
}
