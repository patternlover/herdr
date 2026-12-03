use std::collections::HashMap;

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Modifier, Style},
    text::Line,
    widgets::{Paragraph, Widget},
};

use super::*;

pub(super) struct AgentRow {
    pub(super) pane_id: String,
    pub(super) status: crate::api::schema::AgentStatus,
    pub(super) focused: bool,
    pub(super) rows: Vec<Vec<crate::ui::ResolvedToken>>,
    /// Folder header drawn above this agent when it starts a folder group.
    pub(super) header: Option<String>,
    /// Folder nesting depth; agents sit one level below their folder header.
    pub(super) depth: u16,
}

impl AgentRow {
    pub(super) fn height(&self) -> usize {
        self.rows.len().max(1) + usize::from(self.header.is_some())
    }
}

/// Display folder for an agent pane: its working directory with the home prefix as `~`.
pub(super) fn agent_folder(snapshot: &ClientShellSnapshot, pane_id: &str) -> String {
    snapshot
        .panes
        .iter()
        .find(|pane| pane.pane_id == pane_id)
        .and_then(|pane| pane.cwd.as_deref().or(pane.foreground_cwd.as_deref()))
        .map(display_folder)
        .unwrap_or_default()
}

/// Abbreviates `/Users/<name>`, `/home/<name>` and `/root` to `~`. Remote machines have
/// their own home, so this works on the path shape instead of the local `$HOME`.
pub(super) fn display_folder(path: &str) -> String {
    let path = path.trim_end_matches('/');
    for prefix in ["/Users/", "/home/"] {
        if let Some(rest) = path.strip_prefix(prefix) {
            return match rest.find('/') {
                Some(slash) => format!("~{}", &rest[slash..]),
                None => "~".to_string(),
            };
        }
    }
    if path == "/root" {
        return "~".to_string();
    }
    if let Some(rest) = path.strip_prefix("/root/") {
        return format!("~/{rest}");
    }
    if path.is_empty() {
        "/".to_string()
    } else {
        path.to_string()
    }
}

/// Component-wise key, so a folder sorts right before its subfolders.
pub(super) fn folder_sort_key(folder: &str) -> Vec<String> {
    folder
        .split('/')
        .filter(|part| !part.is_empty())
        .map(str::to_owned)
        .collect()
}

fn is_ancestor_folder(ancestor: &str, folder: &str) -> bool {
    if ancestor == "/" {
        return folder.starts_with('/') && folder != "/";
    }
    folder
        .strip_prefix(ancestor)
        .is_some_and(|rest| rest.starts_with('/'))
}

/// Header label and agent depth for rows already ordered by scope then folder.
/// A folder nested under an earlier folder of the same scope gets a relative label
/// one level deeper; `scope_label` prefixes top-level headers (machine names).
pub(super) fn folder_layout(
    keys: &[(usize, String)],
    scope_label: impl Fn(usize) -> Option<String>,
) -> Vec<(Option<String>, u16)> {
    let mut stack: Vec<String> = Vec::new();
    let mut previous: Option<&(usize, String)> = None;
    let mut depth = 1u16;
    keys.iter()
        .map(|key| {
            let (scope, folder) = key;
            if previous.is_some_and(|previous| previous == key) {
                return (None, depth);
            }
            if previous.is_some_and(|previous| previous.0 != *scope) {
                stack.clear();
            }
            previous = Some(key);
            while stack
                .last()
                .is_some_and(|top| !is_ancestor_folder(top, folder))
            {
                stack.pop();
            }
            let label = match stack.last() {
                Some(parent) if parent == "/" => folder[1..].to_string(),
                Some(parent) => folder[parent.len() + 1..].to_string(),
                None => match scope_label(*scope) {
                    Some(machine) => format!("{machine} \u{b7} {folder}"),
                    None => folder.clone(),
                },
            };
            let header_depth = stack.len() as u16;
            stack.push(folder.clone());
            depth = header_depth + 1;
            (Some(label), depth)
        })
        .collect()
}

pub(super) fn apply_folder_layout(
    rows: &mut [AgentRow],
    keys: &[(usize, String)],
    scope_label: impl Fn(usize) -> Option<String>,
) {
    for (row, (header, depth)) in rows.iter_mut().zip(folder_layout(keys, scope_label)) {
        row.header = header;
        row.depth = depth;
    }
}

pub(super) fn ordered_agent_pane_ids(
    snapshot: &ClientShellSnapshot,
    sort: crate::config::AgentPanelSortConfig,
) -> Vec<String> {
    if snapshot.agent_view_label.is_some() {
        return snapshot
            .agent_order
            .iter()
            .filter(|pane_id| {
                snapshot
                    .agents
                    .iter()
                    .any(|agent| agent.pane_id == pane_id.as_str())
            })
            .cloned()
            .collect();
    }
    let mut agents = snapshot.agents.iter().collect::<Vec<_>>();
    if sort == crate::config::AgentPanelSortConfig::Priority {
        agents.sort_by_key(|agent| {
            (
                std::cmp::Reverse(status_priority(agent.agent_status)),
                std::cmp::Reverse(agent.state_change_seq),
            )
        });
    }
    if sort == crate::config::AgentPanelSortConfig::Folders {
        agents.sort_by_cached_key(|agent| folder_sort_key(&agent_folder(snapshot, &agent.pane_id)));
    }
    agents
        .into_iter()
        .map(|agent| agent.pane_id.clone())
        .collect()
}

pub(super) fn render_agent_panel(
    buffer: &mut Buffer,
    area: Rect,
    snapshot: &ClientShellSnapshot,
    config: &ClientShellConfig,
    agent_scroll: &mut usize,
    hits: &mut ShellHitMap,
) {
    if !render_agent_panel_header(
        buffer,
        area,
        snapshot.agent_view_label.as_deref(),
        config,
        hits,
    ) {
        return;
    }

    let rows = agent_rows(snapshot, config, None);
    render_agent_list(
        buffer,
        area,
        &rows,
        snapshot
            .agent_view_label
            .as_ref()
            .map(|_| " no matching agents"),
        config,
        agent_scroll,
        hits,
        |row| row.height(),
        |buffer, rect, row, hits| {
            hits.agents.push((rect, row.pane_id.clone()));
            render_agent_row(buffer, rect, row, config);
        },
    );
}

pub(super) fn render_agent_panel_header(
    buffer: &mut Buffer,
    area: Rect,
    agent_view_label: Option<&str>,
    config: &ClientShellConfig,
    hits: &mut ShellHitMap,
) -> bool {
    if area.height == 0 {
        return false;
    }
    put_text(
        buffer,
        area.x,
        area.y,
        area.width,
        &"─".repeat(area.width as usize),
        Style::default().fg(config.palette.surface_dim),
    );
    if area.height < 2 {
        return false;
    }
    put_text(
        buffer,
        area.x,
        area.y + 1,
        area.width,
        " agents",
        Style::default()
            .fg(config.palette.overlay0)
            .add_modifier(Modifier::BOLD),
    );
    let sort_label = agent_view_label.unwrap_or(match config.agent_panel_sort {
        crate::config::AgentPanelSortConfig::Spaces => "grouped",
        crate::config::AgentPanelSortConfig::Priority => "priority",
        crate::config::AgentPanelSortConfig::Folders => "folders",
    });
    let sort_width = display_width(sort_label).min(area.width as usize) as u16;
    let sort_rect = Rect::new(
        area.right().saturating_sub(sort_width),
        area.y + 1,
        sort_width,
        1,
    );
    hits.agent_sort_toggle = if config.mouse_capture && agent_view_label.is_none() {
        sort_rect
    } else {
        Rect::default()
    };
    put_text(
        buffer,
        sort_rect.x,
        sort_rect.y,
        sort_rect.width,
        sort_label,
        Style::default()
            .fg(if agent_view_label.is_some() {
                config.palette.accent
            } else {
                config.palette.overlay0
            })
            .add_modifier(Modifier::BOLD),
    );
    true
}

pub(super) fn render_agent_list<T>(
    buffer: &mut Buffer,
    area: Rect,
    rows: &[T],
    empty_message: Option<&str>,
    config: &ClientShellConfig,
    agent_scroll: &mut usize,
    hits: &mut ShellHitMap,
    row_lines: impl Fn(&T) -> usize,
    mut render_row: impl FnMut(&mut Buffer, Rect, &T, &mut ShellHitMap),
) {
    let body = Rect::new(
        area.x,
        area.y.saturating_add(3),
        area.width,
        area.height.saturating_sub(3),
    );
    hits.agent_body = body;
    if body.is_empty() || rows.is_empty() {
        *agent_scroll = 0;
        if let Some(message) = empty_message.filter(|_| !body.is_empty()) {
            put_text(
                buffer,
                body.x,
                body.y,
                body.width,
                message,
                Style::default()
                    .fg(config.palette.overlay0)
                    .add_modifier(Modifier::DIM),
            );
        }
        return;
    }

    let row_heights = rows
        .iter()
        .map(|row| row_lines(row).max(1).min(u16::MAX as usize) as u16)
        .collect::<Vec<_>>();
    let gaps = rows
        .iter()
        .enumerate()
        .map(|(index, _)| {
            if index + 1 < rows.len() {
                config.agents.row_gap
            } else {
                0
            }
        })
        .collect::<Vec<_>>();
    let metrics =
        super::scroll::list_scroll_metrics(&row_heights, &gaps, body.height, *agent_scroll);
    hits.agent_max_scroll = metrics.max_offset_from_bottom;
    hits.agent_scroll_metrics = Some(metrics);
    *agent_scroll = metrics
        .max_offset_from_bottom
        .saturating_sub(metrics.offset_from_bottom);
    let show_scrollbar = metrics.max_offset_from_bottom > 0 && body.width > 1;
    let content_width = body.width.saturating_sub(u16::from(show_scrollbar));
    let mut y = body.y;
    for (index, row) in rows.iter().enumerate().skip(*agent_scroll) {
        let height = row_heights[index].min(body.height);
        if y.saturating_add(height) > body.bottom() {
            break;
        }
        let rect = Rect::new(body.x, y, content_width, height);
        render_row(buffer, rect, row, hits);
        y = y
            .saturating_add(height)
            .saturating_add(if index + 1 < rows.len() {
                config.agents.row_gap
            } else {
                0
            });
    }

    if show_scrollbar {
        let track = Rect::new(body.right().saturating_sub(1), body.y, 1, body.height);
        hits.agent_scrollbar = track;
        super::scroll::render_list_scrollbar(buffer, track, metrics, &config.palette);
    }
}

pub(super) fn agent_rows(
    snapshot: &ClientShellSnapshot,
    config: &ClientShellConfig,
    machine: Option<&str>,
) -> Vec<AgentRow> {
    let mut rows = ordered_agent_pane_ids(snapshot, config.agent_panel_sort)
        .into_iter()
        .filter_map(|pane_id| agent_row(snapshot, &pane_id, config, machine))
        .collect::<Vec<_>>();
    if config.agent_panel_sort == crate::config::AgentPanelSortConfig::Folders
        && snapshot.agent_view_label.is_none()
    {
        let keys = rows
            .iter()
            .map(|row| (0, agent_folder(snapshot, &row.pane_id)))
            .collect::<Vec<_>>();
        apply_folder_layout(&mut rows, &keys, |_| None);
    }
    rows
}

pub(super) fn agent_row(
    snapshot: &ClientShellSnapshot,
    pane_id: &str,
    config: &ClientShellConfig,
    machine: Option<&str>,
) -> Option<AgentRow> {
    let agent = snapshot
        .agents
        .iter()
        .find(|agent| agent.pane_id == pane_id)?;
    let workspace = snapshot
        .workspaces
        .iter()
        .find(|workspace| workspace.workspace_id == agent.workspace_id)?;
    let tab = snapshot.tabs.iter().find(|tab| tab.tab_id == agent.tab_id);
    let pane = snapshot
        .panes
        .iter()
        .find(|pane| pane.pane_id == agent.pane_id);
    let tab_count = snapshot
        .tabs
        .iter()
        .filter(|candidate| candidate.workspace_id == agent.workspace_id)
        .count();
    let tab_label = tab
        .filter(|tab| tab_count > 1 || tab.custom_label)
        .map(|tab| tab.label.as_str());
    let agent_label = agent
        .display_agent
        .as_deref()
        .or(agent.name.as_deref())
        .or(agent.agent.as_deref())
        .or(agent.title.as_deref());
    let labels = agent
        .state_labels
        .iter()
        .cloned()
        .collect::<HashMap<_, _>>();
    let tokens = agent.tokens.iter().cloned().collect::<HashMap<_, _>>();
    let state_text = labels
        .get(status_text(agent.agent_status))
        .map(String::as_str)
        .unwrap_or_else(|| sidebar_status_text(agent.agent_status));
    let canonical_agent = agent
        .agent
        .as_deref()
        .and_then(crate::detect::parse_agent_label);
    let rows = crate::ui::sidebar_agent_rows(
        &config.agents,
        crate::ui::AgentTokenContext {
            machine,
            workspace: &workspace.label,
            tab: tab_label,
            pane: agent
                .title
                .as_deref()
                .or_else(|| pane.and_then(|pane| pane.label.as_deref())),
            agent_label,
            terminal_title: agent.terminal_title.as_deref(),
            terminal_title_stripped: agent.terminal_title_stripped.as_deref(),
            canonical_agent,
            tokens: &tokens,
        },
        state_text,
    );
    Some(AgentRow {
        pane_id: agent.pane_id.clone(),
        status: agent.agent_status,
        focused: agent.focused,
        rows,
        header: None,
        depth: 0,
    })
}

pub(super) fn render_agent_row(
    buffer: &mut Buffer,
    rect: Rect,
    row: &AgentRow,
    config: &ClientShellConfig,
) {
    let palette = &config.palette;
    let row_style = if row.focused {
        Style::default().bg(palette.active_row_bg)
    } else {
        Style::default()
    };
    let name_style = if row.focused {
        Style::default()
            .fg(palette.text)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default()
            .fg(palette.subtext0)
            .add_modifier(Modifier::BOLD)
    };
    let status_style = Style::default().fg(status_color(row.status, palette));
    let secondary = Style::default().fg(palette.overlay0);
    let icon = (
        status_icon(row.status, config.status_indicators),
        Style::default().fg(status_color(row.status, palette)),
    );
    let rows = if row.rows.is_empty() {
        vec![vec![crate::ui::ResolvedToken {
            kind: crate::ui::ResolvedTokenKind::StateIcon,
            style: Default::default(),
        }]]
    } else {
        row.rows.clone()
    };
    let mut top = rect.y;
    if let Some(header) = row.header.as_deref() {
        // Folder header: no focus background, it belongs to the group, not to this agent.
        let indent = 1 + 2 * row.depth.saturating_sub(1);
        put_text(
            buffer,
            rect.x + indent.min(rect.width),
            top,
            rect.width.saturating_sub(indent),
            header,
            Style::default()
                .fg(palette.accent)
                .add_modifier(Modifier::BOLD),
        );
        top += 1;
    }
    let available = rect.height.saturating_sub(top - rect.y);
    for (index, tokens) in rows.iter().take(available as usize).enumerate() {
        let indent = usize::from(if index == 0 { 1u16 } else { 3 } + 2 * row.depth);
        let mut spans = vec![ratatui::text::Span::raw(" ".repeat(indent))];
        spans.extend(crate::ui::resolved_token_spans(
            tokens,
            icon,
            status_style,
            name_style,
            secondary,
            secondary,
            palette,
            rect.width.saturating_sub(indent as u16) as usize,
        ));
        Paragraph::new(Line::from(spans))
            .style(row_style)
            .render(Rect::new(rect.x, top + index as u16, rect.width, 1), buffer);
    }
}

fn put_text(buffer: &mut Buffer, x: u16, y: u16, width: u16, text: &str, style: Style) {
    for (offset, character) in text.chars().take(width as usize).enumerate() {
        if let Some(cell) = buffer.cell_mut((x + offset as u16, y)) {
            cell.set_char(character).set_style(style);
        }
    }
}

fn display_width(text: &str) -> usize {
    unicode_width::UnicodeWidthStr::width(text)
}

fn sidebar_status_text(status: crate::api::schema::AgentStatus) -> &'static str {
    use crate::api::schema::AgentStatus;
    match status {
        AgentStatus::Blocked => "blocked",
        AgentStatus::Done => "done",
        AgentStatus::Working => "working",
        AgentStatus::Idle | AgentStatus::Unknown => "idle",
    }
}

#[cfg(test)]
mod folder_tests {
    use super::{display_folder, folder_layout, folder_sort_key};

    #[test]
    fn display_folder_abbreviates_home_on_any_machine() {
        assert_eq!(display_folder("/Users/edo/dev/work"), "~/dev/work");
        assert_eq!(display_folder("/home/personal/dev"), "~/dev");
        assert_eq!(display_folder("/Users/edo"), "~");
        assert_eq!(display_folder("/root/x"), "~/x");
        assert_eq!(display_folder("/srv/data/"), "/srv/data");
        assert_eq!(display_folder("/"), "/");
    }

    #[test]
    fn folder_sort_key_puts_parents_before_children() {
        let mut folders = vec!["~/dev/work", "~/dev-x", "~/dev", "~/dev/ambient"];
        folders.sort_by_key(|folder| folder_sort_key(folder));
        assert_eq!(folders, ["~/dev", "~/dev/ambient", "~/dev/work", "~/dev-x"]);
    }

    #[test]
    fn folder_layout_nests_subfolders_and_skips_repeated_headers() {
        let keys = [
            (0, "~/dev".to_string()),
            (0, "~/dev".to_string()),
            (0, "~/dev/ambient".to_string()),
            (0, "~/dev/work".to_string()),
            (0, "~/dev-x".to_string()),
            (1, "~/dev/work".to_string()),
        ];
        let layout = folder_layout(&keys, |scope| Some(["mac", "server"][scope].to_string()));
        assert_eq!(
            layout,
            vec![
                (Some("mac · ~/dev".to_string()), 1),
                (None, 1),
                (Some("ambient".to_string()), 2),
                (Some("work".to_string()), 2),
                (Some("mac · ~/dev-x".to_string()), 1),
                (Some("server · ~/dev/work".to_string()), 1),
            ]
        );
    }
}
