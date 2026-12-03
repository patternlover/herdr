use super::render::put_text;
use super::*;

pub(super) fn render_collapsed(
    buffer: &mut Buffer,
    area: Rect,
    endpoints: &[ClientShellEndpoint],
    active_endpoint_id: &ClientEndpointId,
    config: &ClientShellConfig,
    hits: &mut ShellHitMap,
) {
    let rows = agent_rows(endpoints, active_endpoint_id, config);
    for (index, (row, _)) in rows.into_iter().take(area.height as usize).enumerate() {
        let rect = Rect::new(area.x, area.y + index as u16, area.width, 1);
        if row.agent.focused {
            buffer.set_style(rect, Style::default().bg(config.palette.active_row_bg));
        }
        let initial = row.machine_label.chars().next().unwrap_or('?');
        put_text(
            buffer,
            rect.x,
            rect.y,
            rect.width,
            &format!(
                "{initial}{}",
                status_icon(row.agent.status, config.status_indicators)
            ),
            Style::default()
                .fg(if row.stale {
                    config.palette.overlay0
                } else {
                    status_color(row.agent.status, &config.palette)
                })
                .add_modifier(if row.stale {
                    Modifier::DIM
                } else {
                    Modifier::empty()
                }),
        );
        hits.endpoint_agents
            .push((rect, row.endpoint_id, row.agent.pane_id));
    }
}

pub(super) fn render_expanded(
    buffer: &mut Buffer,
    area: Rect,
    agent_view_label: Option<&str>,
    endpoints: &[ClientShellEndpoint],
    active_endpoint_id: &ClientEndpointId,
    config: &ClientShellConfig,
    agent_scroll: &mut usize,
    collapsed: &HashSet<String>,
    hits: &mut ShellHitMap,
) {
    if !super::agent_sidebar::render_agent_panel_header(
        buffer,
        area,
        agent_view_label,
        config,
        hits,
    ) {
        return;
    }
    let items = display_items(endpoints, active_endpoint_id, config, collapsed);
    super::agent_sidebar::render_agent_list(
        buffer,
        area,
        &items,
        agent_view_label.map(|_| " no matching agents"),
        config,
        agent_scroll,
        hits,
        item_height,
        |buffer, rect, item, hits| match item {
            TreeItem::Header(header) => {
                super::agent_sidebar::render_tree_header(buffer, rect, header, config);
                hits.folder_toggles.push((rect, header.key.clone()));
            }
            TreeItem::Agent { agent: row, .. } => {
                super::agent_sidebar::render_agent_row(buffer, rect, &row.agent, config);
                if row.stale {
                    buffer.set_style(
                        rect,
                        Style::default()
                            .fg(config.palette.overlay0)
                            .add_modifier(Modifier::DIM),
                    );
                }
                hits.endpoint_agents.push((
                    rect,
                    row.endpoint_id.clone(),
                    row.agent.pane_id.clone(),
                ));
            }
        },
    );
}

use super::folder_tree::{TreeInput, TreeItem};

fn item_height(item: &TreeItem<EndpointAgentRow>) -> usize {
    match item {
        TreeItem::Header(_) => 1,
        TreeItem::Agent { agent, .. } => agent.agent.height(),
    }
}

/// Agent panel entries: the flat agent list, or the machine/folder tree in folder mode.
fn display_items(
    endpoints: &[ClientShellEndpoint],
    active_endpoint_id: &ClientEndpointId,
    config: &ClientShellConfig,
    collapsed: &HashSet<String>,
) -> Vec<TreeItem<EndpointAgentRow>> {
    let rows = agent_rows(endpoints, active_endpoint_id, config);
    let filtered = endpoints
        .iter()
        .filter_map(|endpoint| endpoint.snapshot.as_deref())
        .any(|snapshot| snapshot.agent_view_label.is_some());
    if config.agent_panel_sort != crate::config::AgentPanelSortConfig::Folders || filtered {
        return rows
            .into_iter()
            .map(|(row, _)| TreeItem::Agent {
                depth: 0,
                agent: row,
            })
            .collect();
    }
    let inputs = rows
        .into_iter()
        .map(|(row, info)| TreeInput {
            scope_key: row.machine_label.clone(),
            scope_label: info.machine,
            folder: info.folder,
            status: row.agent.status,
            agent: row,
        })
        .collect();
    let mut items = super::folder_tree::build_tree(inputs, collapsed, true);
    for item in &mut items {
        if let TreeItem::Agent { depth, agent } = item {
            agent.agent.depth = *depth;
        }
    }
    items
}

impl ClientShellState {
    pub(super) fn reveal_endpoint_agent(
        &mut self,
        endpoint_id: &ClientEndpointId,
        pane_id: &str,
        body_height: u16,
    ) {
        if body_height == 0 {
            return;
        }
        let items = display_items(
            &self.endpoints,
            &self.active_endpoint_id,
            &self.config,
            &self.collapsed_groups,
        );
        let Some(target) = items.iter().position(|item| {
            matches!(item, TreeItem::Agent { agent: row, .. }
                if &row.endpoint_id == endpoint_id && row.agent.pane_id == pane_id)
        }) else {
            return;
        };
        let heights = items
            .iter()
            .map(|item| item_height(item).min(u16::MAX as usize) as u16)
            .collect::<Vec<_>>();
        let mut gaps = vec![self.config.agents.row_gap; items.len()];
        if let Some(last) = gaps.last_mut() {
            *last = 0;
        }
        self.agent_scroll = super::scroll::list_scroll_start_to_reveal(
            &heights,
            &gaps,
            body_height,
            self.agent_scroll,
            target,
        );
    }
}

struct TreeInfo {
    folder: String,
    machine: String,
}

struct EndpointAgentRow {
    endpoint_id: ClientEndpointId,
    machine_label: String,
    stale: bool,
    agent: super::agent_sidebar::AgentRow,
}

fn agent_rows(
    endpoints: &[ClientShellEndpoint],
    active_endpoint_id: &ClientEndpointId,
    config: &ClientShellConfig,
) -> Vec<(EndpointAgentRow, TreeInfo)> {
    let mut rendered_rows = endpoints
        .iter()
        .filter_map(|endpoint| {
            endpoint.snapshot.as_deref().map(|snapshot| {
                snapshot
                    .agents
                    .iter()
                    .filter_map(|agent| {
                        super::agent_sidebar::agent_row(
                            snapshot,
                            &agent.pane_id,
                            config,
                            Some(&endpoint.label),
                        )
                    })
                    .map(|agent| ((endpoint.endpoint_id.clone(), agent.pane_id.clone()), agent))
                    .collect::<Vec<_>>()
            })
        })
        .flatten()
        .collect::<HashMap<_, _>>();

    super::aggregate_navigation::aggregate_agent_rows(
        endpoints,
        active_endpoint_id,
        config.agent_panel_sort,
    )
    .into_iter()
    .filter_map(|row| {
        let key = (row.endpoint.endpoint_id.clone(), row.agent.pane_id.clone());
        let mut agent = rendered_rows.remove(&key)?;
        agent.focused &= row.endpoint.endpoint_id == active_endpoint_id;
        // Herdr names the local machine "Local"; a pane-reported `host` token is the
        // name the user actually knows the machine by.
        let machine = row
            .agent
            .tokens
            .iter()
            .find(|(key, _)| key == "host")
            .map(|(_, value)| value.clone())
            .unwrap_or_else(|| row.endpoint.label.to_owned());
        let info = TreeInfo {
            folder: super::agent_sidebar::agent_folder(row.endpoint.snapshot, &row.agent.pane_id),
            machine,
        };
        Some((
            EndpointAgentRow {
                endpoint_id: row.endpoint.endpoint_id.clone(),
                machine_label: row.endpoint.label.to_owned(),
                stale: row.endpoint.stale(),
                agent,
            },
            info,
        ))
    })
    .collect()
}
