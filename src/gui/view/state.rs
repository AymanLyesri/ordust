use super::GuiView;
use crate::state::merge_external_state;
use gpui::Context;
use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::time::SystemTime;

pub(super) fn state_file_stamp(state_dir: &Path) -> Option<(SystemTime, u64)> {
    let meta = fs::metadata(state_dir.join("state.json")).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

impl GuiView {
    pub(super) fn sync_external_state(&mut self, cx: &mut Context<Self>) {
        let dir = self.engine.rt.state_dir.clone();
        let stamp = state_file_stamp(&dir);
        if stamp == self.state_stamp {
            return;
        }
        self.state_stamp = stamp;
        let Ok(disk) = crate::load_state(&dir) else { return; };
        let (candidates, all_ids): (Vec<String>, Vec<String>) = {
            let guard = self.engine.rt.state.lock().unwrap();
            let candidates = guard.agents.iter()
                .filter(|a| a.status == "working" || a.status == "blocked")
                .map(|a| a.id.clone())
                .collect();
            let all_ids = guard.agents.iter().map(|a| a.id.clone()).collect();
            (candidates, all_ids)
        };
        let mut local_active: HashSet<String> = candidates.into_iter().collect();
        local_active.extend(all_ids.into_iter().filter(|id| self.engine.is_active(id)));
        let changed = {
            let mut guard = self.engine.rt.state.lock().unwrap();
            let ui = guard.ui.clone();
            let changed = merge_external_state(&mut guard, &disk, &local_active);
            guard.ui = ui;
            changed
        };
        if !changed {
            return;
        }
        self.model.refresh_state(self.engine.rt.state.lock().unwrap().clone());
        self.model.sync_queued(self.engine.queued_counts());
        self.model.sync_queued_prompts(self.engine.queued_prompts());
        self.notify_transitions(cx);
        cx.notify();
    }
}
