use super::GuiView;
use crate::state::merge_external_state;
use crate::State;
use gpui::Context;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::time::SystemTime;

pub(super) fn state_file_stamp(state_dir: &Path) -> Option<(SystemTime, u64)> {
    let meta = fs::metadata(state_dir.join("state.json")).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

fn file_stamp(path: &str) -> Option<(SystemTime, u64)> {
    let meta = fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

pub fn external_session_changes(
    state: &State,
    local_active: &HashSet<String>,
    stamps: &mut HashMap<String, Option<(SystemTime, u64)>>,
) -> Vec<String> {
    let mut changed = Vec::new();
    for agent in &state.agents {
        if local_active.contains(&agent.id) {
            continue;
        }
        let stamp = if agent.session_file.is_empty() {
            None
        } else {
            file_stamp(&agent.session_file)
        };
        if stamps.get(&agent.id) != Some(&stamp) {
            stamps.insert(agent.id.clone(), stamp);
            changed.push(agent.id.clone());
        }
    }
    changed
}

impl GuiView {
    fn locally_active(&self) -> HashSet<String> {
        let ids: Vec<String> = self.engine.rt.state.lock().unwrap().agents.iter()
            .map(|a| a.id.clone()).collect();
        ids.into_iter().filter(|id| self.engine.is_active(id)).collect()
    }

    pub(super) fn sync_external_state(&mut self, cx: &mut Context<Self>) {
        let dir = self.engine.rt.state_dir.clone();
        let stamp = state_file_stamp(&dir);
        if stamp != self.state_stamp {
            self.state_stamp = stamp;
            let Ok(disk) = crate::load_state(&dir) else { return; };
            let local_active = self.locally_active();
            let changed = {
                let mut guard = self.engine.rt.state.lock().unwrap();
                let ui = guard.ui.clone();
                let changed = merge_external_state(&mut guard, &disk, &local_active);
                guard.ui = ui;
                changed
            };
            if changed {
                self.model.refresh_state(self.engine.rt.state.lock().unwrap().clone());
                self.model.sync_queued(self.engine.queued_counts());
                self.model.sync_queued_prompts(self.engine.queued_prompts());
                self.notify_transitions(cx);
                cx.notify();
            }
        }
        let state = self.engine.rt.state.lock().unwrap().clone();
        let reload = external_session_changes(&state, &self.locally_active(), &mut self.session_stamps);
        if !reload.is_empty() {
            for id in reload {
                self.model.reload_transcript(&id);
            }
            self.apply_scroll_offset();
            cx.notify();
        }
    }

    pub(super) fn deliver_finished_children(&mut self, cx: &mut Context<Self>) {
        if self.engine.deliver_finished_children() > 0 {
            self.model.refresh_state(self.engine.rt.state.lock().unwrap().clone());
            self.model.sync_queued(self.engine.queued_counts());
            self.model.sync_queued_prompts(self.engine.queued_prompts());
            cx.notify();
        }
    }
}
