//! Folder tree for the Agent panel (`agent_panel_sort = "folders"`).
//!
//! One row per machine, then the pane working directories as a classic file tree:
//! folders first (alphabetical), then the agents that run directly in that folder.
//! Machines and folders collapse; a collapsed row shows how many agents it hides and
//! the most urgent state among them. The model is pure data so it can be tested
//! without a terminal.

use std::collections::{BTreeMap, HashSet};

use crate::api::schema::AgentStatus;

/// Prefix for keys stored in the shell's `collapsed_groups`, so they never collide
/// with the workspace group paths kept in the same set.
const KEY_PREFIX: &str = "agent-folders";

pub(super) struct TreeInput<A> {
    /// Stable machine identity (endpoint label) used in collapse keys.
    pub(super) scope_key: String,
    /// Name shown on the machine row.
    pub(super) scope_label: String,
    /// Display folder, `~/dev/work` or `/srv/data`.
    pub(super) folder: String,
    pub(super) status: AgentStatus,
    pub(super) agent: A,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct TreeHeader {
    pub(super) key: String,
    pub(super) label: String,
    pub(super) depth: u16,
    pub(super) collapsed: bool,
    pub(super) machine: bool,
    /// Agents below this row, and the most urgent state among them.
    pub(super) count: usize,
    pub(super) status: AgentStatus,
}

pub(super) enum TreeItem<A> {
    Header(TreeHeader),
    Agent { depth: u16, agent: A },
}

pub(super) fn machine_key(scope_key: &str) -> String {
    format!("{KEY_PREFIX}\0{scope_key}")
}

pub(super) fn folder_key(scope_key: &str, folder: &str) -> String {
    format!("{KEY_PREFIX}\0{scope_key}\0{folder}")
}

/// Navigation order that matches the tree: inside a folder, subfolders (alphabetical)
/// come before the agents that run in the folder itself.
pub(super) fn tree_sort_key(folder: &str) -> Vec<(u8, String)> {
    let mut key = components(folder)
        .into_iter()
        .map(|part| (0, part))
        .collect::<Vec<_>>();
    key.push((1, String::new()));
    key
}

fn components(folder: &str) -> Vec<String> {
    folder
        .split('/')
        .filter(|part| !part.is_empty())
        .map(str::to_owned)
        .collect()
}

struct Node<A> {
    children: BTreeMap<String, Node<A>>,
    agents: Vec<(AgentStatus, A)>,
}

impl<A> Node<A> {
    fn new() -> Self {
        Self {
            children: BTreeMap::new(),
            agents: Vec::new(),
        }
    }

    fn visit_statuses(&self, visit: &mut impl FnMut(AgentStatus)) {
        for (status, _) in &self.agents {
            visit(*status);
        }
        for child in self.children.values() {
            child.visit_statuses(visit);
        }
    }

    fn summary(&self) -> (usize, AgentStatus) {
        let mut count = 0;
        let mut best: Option<AgentStatus> = None;
        self.visit_statuses(&mut |status| {
            count += 1;
            if best.is_none_or(|best| super::status_priority(status) > super::status_priority(best))
            {
                best = Some(status);
            }
        });
        (count, best.unwrap_or(AgentStatus::Unknown))
    }
}

/// Builds the visible rows. `show_machines` adds one collapsible row per machine.
pub(super) fn build_tree<A>(
    inputs: Vec<TreeInput<A>>,
    collapsed: &HashSet<String>,
    show_machines: bool,
) -> Vec<TreeItem<A>> {
    // Machines keep their first-appearance order (endpoint order).
    let mut scopes: Vec<(String, String, Node<A>)> = Vec::new();
    for input in inputs {
        let index = match scopes
            .iter()
            .position(|(key, _, _)| *key == input.scope_key)
        {
            Some(index) => index,
            None => {
                scopes.push((
                    input.scope_key.clone(),
                    input.scope_label.clone(),
                    Node::new(),
                ));
                scopes.len() - 1
            }
        };
        let mut node = &mut scopes[index].2;
        for part in components(&input.folder) {
            node = node.children.entry(part).or_insert_with(Node::new);
        }
        node.agents.push((input.status, input.agent));
    }

    let mut items = Vec::new();
    for (scope_key, scope_label, root) in scopes {
        let depth = if show_machines {
            let key = machine_key(&scope_key);
            let is_collapsed = collapsed.contains(&key);
            let (count, status) = root.summary();
            items.push(TreeItem::Header(TreeHeader {
                key,
                label: scope_label,
                depth: 0,
                collapsed: is_collapsed,
                machine: true,
                count,
                status,
            }));
            if is_collapsed {
                continue;
            }
            1
        } else {
            0
        };
        emit_children(&scope_key, root, "", depth, collapsed, &mut items);
    }
    items
}

fn emit_children<A>(
    scope_key: &str,
    node: Node<A>,
    path: &str,
    depth: u16,
    collapsed: &HashSet<String>,
    items: &mut Vec<TreeItem<A>>,
) {
    for (name, mut child) in node.children {
        // Fold chains without agents into one row: `~` + `dev` becomes `~/dev`.
        let mut label = name.clone();
        let mut child_path = join(path, &name);
        while child.agents.is_empty() && child.children.len() == 1 {
            let (next_name, next) = child.children.pop_first().expect("one child");
            label = format!("{label}/{next_name}");
            child_path = join(&child_path, &next_name);
            child = next;
        }
        // Top level shows the full root (`~/dev`, `/srv`); nested folders read as a
        // path continuation (`/ambient-harness`).
        if !label.starts_with('~') {
            label = format!("/{label}");
        }
        let key = folder_key(scope_key, &child_path);
        let is_collapsed = collapsed.contains(&key);
        let (count, status) = child.summary();
        items.push(TreeItem::Header(TreeHeader {
            key,
            label,
            depth,
            collapsed: is_collapsed,
            machine: false,
            count,
            status,
        }));
        if !is_collapsed {
            emit_children(scope_key, child, &child_path, depth + 1, collapsed, items);
        }
    }
    for (_, agent) in node.agents {
        items.push(TreeItem::Agent { depth, agent });
    }
}

fn join(path: &str, name: &str) -> String {
    if path.is_empty() {
        if name == "~" {
            name.to_string()
        } else {
            format!("/{name}")
        }
    } else {
        format!("{path}/{name}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(scope: &str, folder: &str, status: AgentStatus, name: &str) -> TreeInput<String> {
        TreeInput {
            scope_key: scope.to_string(),
            scope_label: scope.to_lowercase(),
            folder: folder.to_string(),
            status,
            agent: name.to_string(),
        }
    }

    fn lines(items: &[TreeItem<String>]) -> Vec<String> {
        items
            .iter()
            .map(|item| match item {
                TreeItem::Header(header) => format!(
                    "{}{} {}{}",
                    "  ".repeat(header.depth as usize),
                    if header.collapsed { "+" } else { "-" },
                    header.label,
                    if header.collapsed {
                        format!(" ({})", header.count)
                    } else {
                        String::new()
                    }
                ),
                TreeItem::Agent { depth, agent } => {
                    format!("{}{agent}", "  ".repeat(*depth as usize))
                }
            })
            .collect()
    }

    fn sample() -> Vec<TreeInput<String>> {
        vec![
            input("Local", "~/dev", AgentStatus::Idle, "gift"),
            input(
                "Local",
                "~/dev/ambient-harness",
                AgentStatus::Working,
                "harness",
            ),
            input("Local", "~/dev", AgentStatus::Idle, "sto"),
            input("Local", "~/dev/work", AgentStatus::Idle, "pm"),
            input("serverlover", "~/dev/work", AgentStatus::Blocked, "brain"),
        ]
    }

    #[test]
    fn machines_then_folders_first_then_agents() {
        let items = build_tree(sample(), &HashSet::new(), true);
        assert_eq!(
            lines(&items),
            [
                "- local",
                "  - ~/dev",
                "    - /ambient-harness",
                "      harness",
                "    - /work",
                "      pm",
                "    gift",
                "    sto",
                "- serverlover",
                "  - ~/dev/work",
                "    brain",
            ]
        );
    }

    #[test]
    fn collapsed_rows_hide_descendants_and_count_them() {
        let collapsed = HashSet::from([
            folder_key("Local", "~/dev/ambient-harness"),
            machine_key("serverlover"),
        ]);
        let items = build_tree(sample(), &collapsed, true);
        assert_eq!(
            lines(&items),
            [
                "- local",
                "  - ~/dev",
                "    + /ambient-harness (1)",
                "    - /work",
                "      pm",
                "    gift",
                "    sto",
                "+ serverlover (1)",
            ]
        );
        let TreeItem::Header(dev) = &items[1] else {
            panic!("header")
        };
        assert_eq!(dev.count, 4);
        assert_eq!(dev.status, AgentStatus::Working);
    }

    #[test]
    fn absolute_paths_keep_their_slash_and_sort_like_the_tree() {
        let items = build_tree(
            vec![input("Local", "/srv/data", AgentStatus::Idle, "a")],
            &HashSet::new(),
            false,
        );
        assert_eq!(lines(&items), ["- /srv/data", "  a"]);

        let mut folders = vec!["~/dev", "~/dev/work", "~/dev/ambient", "~/dev-x"];
        folders.sort_by_key(|folder| tree_sort_key(folder));
        assert_eq!(folders, ["~/dev/ambient", "~/dev/work", "~/dev", "~/dev-x"]);
    }
}
