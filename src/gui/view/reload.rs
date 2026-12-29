use super::GuiView;
use crate::{control, rebuild};
use serde_json::Value;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

impl GuiView {
    pub(super) fn reload_flag() -> Arc<AtomicBool> {
        let flag = Arc::new(AtomicBool::new(false));
        rebuild::start_watcher(Arc::clone(&flag));
        flag
    }

    pub(super) fn handle_reload_control(&mut self, args: &Value) -> Result<Value, String> {
        let force = args.get("force").and_then(Value::as_bool).unwrap_or(false);
        Ok(self.schedule_reload(force))
    }

    pub(super) fn schedule_reload(&mut self, force: bool) -> Value {
        let active = self.any_agent_active();
        let queued = self.engine.queued_counts().values().any(|&n| n > 0);
        self.reload_pending.store(true, Ordering::SeqCst);
        if force {
            self.reload_forced = true;
        }
        let decision = rebuild::reload_decision(force, active, queued);
        self.model.status_line = decision["status"].as_str().unwrap_or("reload scheduled").to_string();
        decision
    }

    pub(super) fn check_reload(&mut self) {
        let pending = self.reload_pending.swap(false, Ordering::SeqCst);
        if !pending && !self.reload_forced {
            return;
        }
        let force = self.reload_forced;
        let active = self.any_agent_active();
        let queued = self.engine.queued_counts().values().any(|&n| n > 0);
        if !rebuild::should_reexec(force, true, active, queued) {
            if pending {
                self.reload_pending.store(true, Ordering::SeqCst);
            }
            return;
        }
        self.reload_forced = false;
        let dir = self.engine.rt.state_dir.clone();
        self.model.sync_ui_prefs();
        let ui = self.model.state.ui.clone();
        let state = {
            let mut guard = self.engine.rt.state.lock().unwrap();
            guard.ui = ui;
            guard.clone()
        };
        if let Err(e) = rebuild::reexec_gui(&dir, &state, None) {
            eprintln!("ordust: {}", e);
            self.control = control::bind(&dir).ok();
        } else {
            std::process::exit(0);
        }
    }

    fn any_agent_active(&self) -> bool {
        let ids: Vec<String> = {
            let guard = self.engine.rt.state.lock().unwrap();
            guard.agents.iter()
                .filter(|a| a.status == "working" || a.status == "blocked")
                .map(|a| a.id.clone())
                .collect()
        };
        ids.iter().any(|id| self.engine.is_active(id))
    }
}
