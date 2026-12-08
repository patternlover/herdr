//! Most-recently-used agent switching, like Ctrl+Tab in a browser.
//!
//! The client records which agent pane had focus, across every machine. One press of
//! `next_recent_agent` jumps to the agent used before the current one; pressing again
//! within `CYCLE_WINDOW` walks further back through the history. A terminal cannot
//! report when Ctrl is released, so the pause between presses ends the cycle instead:
//! once it lapses, the agent you landed on becomes the most recent one.

use std::time::{Duration, Instant};

use super::*;

pub(super) const CYCLE_WINDOW: Duration = Duration::from_millis(1200);
const HISTORY_LIMIT: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RecentTarget {
    pub(super) endpoint_id: ClientEndpointId,
    pub(super) pane_id: String,
}

#[derive(Debug, Default)]
pub(crate) struct RecentAgents {
    order: Vec<RecentTarget>,
    cycle: Option<Cycle>,
}

#[derive(Debug)]
struct Cycle {
    targets: Vec<RecentTarget>,
    index: usize,
    last_press: Instant,
}

impl RecentAgents {
    fn cycling(&self, now: Instant) -> bool {
        self.cycle
            .as_ref()
            .is_some_and(|cycle| now.saturating_duration_since(cycle.last_press) < CYCLE_WINDOW)
    }

    /// Records the focused agent. Focus changes caused by an ongoing cycle are not
    /// history yet; the landing agent is recorded once the cycle window lapses.
    pub(super) fn note_focus(&mut self, current: Option<RecentTarget>, now: Instant) {
        if self.cycling(now) {
            return;
        }
        self.cycle = None;
        if let Some(target) = current {
            if self.order.first() != Some(&target) {
                self.order.retain(|entry| entry != &target);
                self.order.insert(0, target);
                self.order.truncate(HISTORY_LIMIT);
            }
        }
    }

    /// The most recent pane of `panes` on `endpoint_id`, when the client remembers one.
    pub(super) fn most_recent_in(
        &self,
        endpoint_id: &ClientEndpointId,
        panes: &[String],
    ) -> Option<String> {
        self.order
            .iter()
            .find(|target| &target.endpoint_id == endpoint_id && panes.contains(&target.pane_id))
            .map(|target| target.pane_id.clone())
    }

    /// The agent to focus for one press. `live` lists the agents that exist now, in
    /// panel order; agents never focused come after the history, in that order.
    pub(super) fn step(
        &mut self,
        current: Option<RecentTarget>,
        live: &[RecentTarget],
        forward: bool,
        now: Instant,
    ) -> Option<RecentTarget> {
        if !self.cycling(now) {
            self.note_focus(current.clone(), now);
            let mut targets = self
                .order
                .iter()
                .filter(|target| live.contains(target))
                .cloned()
                .collect::<Vec<_>>();
            for target in live {
                if !targets.contains(target) {
                    targets.push(target.clone());
                }
            }
            if targets.is_empty() {
                return None;
            }
            // Start "on" the current agent; from a non-agent pane, the first forward
            // press lands on the most recent agent.
            let on_current = current.as_ref() == targets.first();
            let index = match (on_current, forward) {
                (true, _) => 0,
                (false, true) => targets.len() - 1,
                (false, false) => 1 % targets.len(),
            };
            self.cycle = Some(Cycle {
                targets,
                index,
                last_press: now,
            });
        }
        let cycle = self.cycle.as_mut()?;
        let len = cycle.targets.len();
        cycle.index = if forward {
            (cycle.index + 1) % len
        } else {
            (cycle.index + len - 1) % len
        };
        cycle.last_press = now;
        let target = cycle.targets[cycle.index].clone();
        (current.as_ref() != Some(&target)).then_some(target)
    }
}

impl ClientShellState {
    pub(super) fn current_agent_target(&self) -> Option<RecentTarget> {
        let snapshot = self.snapshot.as_deref()?;
        let pane_id = snapshot.focused_pane_id.as_ref()?;
        snapshot
            .agents
            .iter()
            .any(|agent| &agent.pane_id == pane_id)
            .then(|| RecentTarget {
                endpoint_id: self.active_endpoint_id.clone(),
                pane_id: pane_id.clone(),
            })
    }

    pub(super) fn note_agent_focus(&mut self) {
        let current = self.current_agent_target();
        self.recent_agents.note_focus(current, Instant::now());
    }

    pub(super) fn cycle_recent_agent(&mut self, forward: bool, outcome: &mut ClientShellInput) {
        let live = super::aggregate_navigation::online_agent_targets(
            &self.endpoints,
            &self.active_endpoint_id,
            self.config.agent_panel_sort,
        )
        .into_iter()
        .map(|target| RecentTarget {
            endpoint_id: target.endpoint_id,
            pane_id: target.pane_id,
        })
        .collect::<Vec<_>>();
        let current = self.current_agent_target();
        if let Some(target) = self
            .recent_agents
            .step(current, &live, forward, Instant::now())
        {
            self.focus_or_activate(
                target.endpoint_id,
                ClientEndpointFocusTarget::Pane(target.pane_id),
                outcome,
            );
            outcome.repaint = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(name: &str) -> RecentTarget {
        RecentTarget {
            endpoint_id: ClientEndpointId::Local,
            pane_id: name.to_string(),
        }
    }

    fn names(targets: &[&str]) -> Vec<RecentTarget> {
        targets.iter().map(|name| target(name)).collect()
    }

    #[test]
    fn most_recent_in_reports_the_first_history_entry_of_that_endpoint() {
        let start = Instant::now();
        let mut recent = RecentAgents::default();
        recent.note_focus(Some(target("a")), start);
        recent.note_focus(Some(target("b")), start);
        recent.note_focus(Some(target("c")), start);
        let panes = ["a".to_string(), "c".to_string()];
        assert_eq!(
            recent.most_recent_in(&ClientEndpointId::Local, &panes),
            Some("c".to_string())
        );
        assert_eq!(
            recent.most_recent_in(&ClientEndpointId::Local, &["b".to_string()]),
            Some("b".to_string())
        );
        assert_eq!(
            recent.most_recent_in(&ClientEndpointId::Local, &["z".to_string()]),
            None
        );
    }

    #[test]
    fn single_press_toggles_between_the_two_most_recent_agents() {
        let start = Instant::now();
        let live = names(&["a", "b", "c"]);
        let mut recent = RecentAgents::default();
        recent.note_focus(Some(target("c")), start);
        recent.note_focus(Some(target("b")), start);
        recent.note_focus(Some(target("a")), start);

        let later = start + CYCLE_WINDOW * 2;
        assert_eq!(
            recent.step(Some(target("a")), &live, true, later),
            Some(target("b"))
        );
        let after = later + CYCLE_WINDOW * 2;
        assert_eq!(
            recent.step(Some(target("b")), &live, true, after),
            Some(target("a"))
        );
    }

    #[test]
    fn quick_presses_walk_back_and_the_landing_agent_becomes_most_recent() {
        let t0 = Instant::now();
        let live = names(&["a", "b", "c"]);
        let mut recent = RecentAgents::default();
        for name in ["c", "b", "a"] {
            recent.note_focus(Some(target(name)), t0);
        }
        let t1 = t0 + CYCLE_WINDOW * 2;
        assert_eq!(
            recent.step(Some(target("a")), &live, true, t1),
            Some(target("b"))
        );
        // Focus updates during the cycle do not reorder the history.
        recent.note_focus(Some(target("b")), t1 + Duration::from_millis(100));
        let t2 = t1 + Duration::from_millis(400);
        assert_eq!(
            recent.step(Some(target("b")), &live, true, t2),
            Some(target("c"))
        );

        // After the pause, c is the most recent and a single press returns to a.
        let t3 = t2 + CYCLE_WINDOW * 2;
        assert_eq!(
            recent.step(Some(target("c")), &live, true, t3),
            Some(target("a"))
        );
    }

    #[test]
    fn backward_unknown_and_closed_agents() {
        let t0 = Instant::now();
        let mut recent = RecentAgents::default();
        for name in ["gone", "b", "a"] {
            recent.note_focus(Some(target(name)), t0);
        }
        let live = names(&["a", "b", "new"]);
        let t1 = t0 + CYCLE_WINDOW * 2;
        // Backward from a goes to the oldest entry; never-focused agents follow history.
        assert_eq!(
            recent.step(Some(target("a")), &live, false, t1),
            Some(target("new"))
        );

        // From a non-agent pane the first press lands on the most recent agent.
        let mut fresh = RecentAgents::default();
        fresh.note_focus(Some(target("b")), t0);
        assert_eq!(fresh.step(None, &live, true, t1), Some(target("b")));
        assert_eq!(RecentAgents::default().step(None, &[], true, t1), None);
    }
}
