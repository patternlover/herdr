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
    /// Tree depth in folder mode; 0 elsewhere.
    pub(super) depth: u16,
    /// Folder mode only: subagents the pane reports in its `subagents` token.
    pub(super) children: Vec<(crate::api::schema::AgentStatus, String)>,
}

impl AgentRow {
    pub(super) fn height(&self) -> usize {
        self.rows.len().max(1) + self.children.len()
    }
}

/// Parses the `subagents` token: `state:label` entries separated by `|` (Herdr strips
/// control characters from token values, so tabs and newlines cannot be used).
/// States follow Herdr's names (`working`, `blocked`, `done`, `idle`); anything else
/// renders as unknown.
pub(super) fn parse_subagents(value: &str) -> Vec<(crate::api::schema::AgentStatus, String)> {
    use crate::api::schema::AgentStatus;
    value
        .split('|')
        .filter_map(|line| {
            let (state, label) = line.split_once(':')?;
            let label = label.trim();
            if label.is_empty() {
                return None;
            }
            let status = match state.trim() {
                "working" => AgentStatus::Working,
                "blocked" => AgentStatus::Blocked,
                "done" => AgentStatus::Done,
                "idle" => AgentStatus::Idle,
                _ => AgentStatus::Unknown,
            };
            Some((status, label.to_string()))
        })
        .collect()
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
        agents.sort_by_cached_key(|agent| {
            super::folder_tree::tree_sort_key(&agent_folder(snapshot, &agent.pane_id))
        });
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
    collapsed: &std::collections::HashSet<String>,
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
    let items = if config.agent_panel_sort == crate::config::AgentPanelSortConfig::Folders
        && snapshot.agent_view_label.is_none()
    {
        let inputs = rows
            .into_iter()
            .map(|row| {
                let agent = snapshot
                    .agents
                    .iter()
                    .find(|agent| agent.pane_id == row.pane_id);
                let machine = agent
                    .and_then(|agent| agent.tokens.iter().find(|(key, _)| key == "host"))
                    .map(|(_, value)| value.clone())
                    .unwrap_or_else(|| "Local".to_string());
                super::folder_tree::TreeInput {
                    scope_key: "Local".to_string(),
                    scope_label: machine,
                    folder: agent_folder(snapshot, &row.pane_id),
                    status: row.status,
                    agent: row,
                }
            })
            .collect();
        let mut items = super::folder_tree::build_tree(inputs, collapsed, true);
        for item in &mut items {
            if let super::folder_tree::TreeItem::Agent { depth, agent } = item {
                agent.depth = *depth;
            }
        }
        items
    } else {
        rows.into_iter()
            .map(|agent| super::folder_tree::TreeItem::Agent { depth: 0, agent })
            .collect()
    };
    render_agent_list(
        buffer,
        area,
        &items,
        snapshot
            .agent_view_label
            .as_ref()
            .map(|_| " no matching agents"),
        config,
        agent_scroll,
        hits,
        |item| match item {
            super::folder_tree::TreeItem::Header(_) => 1,
            super::folder_tree::TreeItem::Agent { agent, .. } => agent.height(),
        },
        |buffer, rect, item, hits| match item {
            super::folder_tree::TreeItem::Header(header) => {
                render_tree_header(buffer, rect, header, config);
                hits.folder_toggles.push((rect, header.key.clone()));
            }
            super::folder_tree::TreeItem::Agent { agent: row, .. } => {
                hits.agents.push((rect, row.pane_id.clone()));
                render_agent_row(buffer, rect, row, config);
            }
        },
    );
}

/// Machine or folder row of the folder tree: disclosure arrow, name, and when
/// collapsed the hidden agent count in the colour of their most urgent state.
pub(super) fn render_tree_header(
    buffer: &mut Buffer,
    rect: Rect,
    header: &super::folder_tree::TreeHeader,
    config: &ClientShellConfig,
) {
    let palette = &config.palette;
    let indent = 1 + 2 * header.depth;
    let name_style = if header.machine {
        Style::default()
            .fg(palette.accent)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default()
            .fg(palette.text)
            .add_modifier(Modifier::BOLD)
    };
    let mut spans = vec![
        ratatui::text::Span::raw(" ".repeat(indent as usize)),
        ratatui::text::Span::styled(
            if header.collapsed {
                "\u{25b8} "
            } else {
                "\u{25be} "
            },
            Style::default().fg(palette.overlay0),
        ),
        ratatui::text::Span::styled(header.label.clone(), name_style),
    ];
    if header.collapsed && header.count > 0 {
        spans.push(ratatui::text::Span::styled(
            format!(
                " {} {}",
                status_icon(header.status, config.status_indicators),
                header.count
            ),
            Style::default().fg(status_color(header.status, palette)),
        ));
    }
    Paragraph::new(Line::from(spans)).render(Rect::new(rect.x, rect.y, rect.width, 1), buffer);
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
    ordered_agent_pane_ids(snapshot, config.agent_panel_sort)
        .into_iter()
        .filter_map(|pane_id| agent_row(snapshot, &pane_id, config, machine))
        .collect()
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
        depth: 0,
        children: if config.agent_panel_sort == crate::config::AgentPanelSortConfig::Folders {
            tokens
                .get("subagents")
                .map(|value| parse_subagents(value))
                .unwrap_or_default()
        } else {
            Vec::new()
        },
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
    let top = rect.y;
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
    let used = rows.len().min(available as usize) as u16;
    let child_count = row.children.len();
    for (index, (status, label)) in row.children.iter().enumerate() {
        let y = top + used + index as u16;
        if y >= rect.bottom() {
            break;
        }
        let indent = usize::from(3 + 2 * row.depth);
        let branch = if index + 1 == child_count {
            "\u{2514} "
        } else {
            "\u{251c} "
        };
        let spans = vec![
            ratatui::text::Span::raw(" ".repeat(indent)),
            ratatui::text::Span::styled(branch, secondary),
            ratatui::text::Span::styled(
                format!("{} ", status_icon(*status, config.status_indicators)),
                Style::default().fg(status_color(*status, palette)),
            ),
            ratatui::text::Span::styled(label.clone(), secondary),
        ];
        Paragraph::new(Line::from(spans))
            .style(row_style)
            .render(Rect::new(rect.x, y, rect.width, 1), buffer);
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
    use super::{display_folder, parse_subagents};
    use crate::api::schema::AgentStatus;

    #[test]
    fn parse_subagents_reads_state_and_label_lines() {
        assert_eq!(
            parse_subagents("working:explore repo|weird:reviewer|no-colon|idle: |working:a:b"),
            vec![
                (AgentStatus::Working, "explore repo".to_string()),
                (AgentStatus::Unknown, "reviewer".to_string()),
                (AgentStatus::Working, "a:b".to_string()),
            ]
        );
    }

    #[test]
    fn display_folder_abbreviates_home_on_any_machine() {
        assert_eq!(display_folder("/Users/edo/dev/work"), "~/dev/work");
        assert_eq!(display_folder("/home/personal/dev"), "~/dev");
        assert_eq!(display_folder("/Users/edo"), "~");
        assert_eq!(display_folder("/root/x"), "~/x");
        assert_eq!(display_folder("/srv/data/"), "/srv/data");
        assert_eq!(display_folder("/"), "/");
    }
}
