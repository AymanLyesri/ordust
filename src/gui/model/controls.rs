use super::{agent_history, context_tokens_with_ratio, format_queue_detail, load_session_history, save_state, Action, Focus, GuiState};
use std::collections::HashMap;

impl GuiState {
    pub fn refresh_context_cap(&mut self, config: &crate::Config) {
        let model = self.effective_model();
        let (cap, fetched) = crate::metadata::model_metadata_cancel(config, &model, &std::sync::atomic::AtomicBool::new(false));
        self.context_cap = cap;
        self.pricing = config.pricing.clone();
        if !self.pricing.contains_key(&model) {
            if let Some(pricing) = fetched {
                self.pricing.insert(model, pricing);
            }
        }
    }

    pub fn sync_queued_prompts(&mut self, prompts: HashMap<String, Vec<String>>) {
        self.queued_prompts = prompts;
    }

    pub fn queue_detail(&self) -> Option<String> {
        format_queue_detail(self.queued_prompts.get(&self.selected_agent()?.id)?.as_slice())
    }

    pub fn start_spawn_child(&mut self) -> Action {
        let Some(agent) = self.selected_agent() else { return Action::Redraw };
        self.prompt_spawn_child = Some(agent.id.clone());
        self.input = "child".into();
        self.focus = Focus::Input;
        self.status_line = "spawn child: enter name".into();
        Action::Redraw
    }

    pub fn set_workspace_prompt(&mut self, workspace_id: &str, prompt: &str) {
        let value = if prompt.trim().is_empty() { None } else { Some(prompt.to_string()) };
        if let Some(ws) = self.state.workspaces.iter_mut().find(|w| w.id == workspace_id) {
            ws.system_prompt = value;
        }
        let _ = save_state(&self.state_dir, &self.state);
    }

    pub fn reload_tokens(&mut self, agent_id: &str) {
        let ratio = self.state.agents.iter().find(|a| a.id == agent_id)
            .map(|a| a.token_ratio).unwrap_or(1.0);
        let history = self.state.agents.iter().find(|a| a.id == agent_id)
            .map(|a| agent_history(&self.state_dir, a))
            .unwrap_or_else(|| load_session_history(&self.state_dir, agent_id));
        self.history_tokens.insert(agent_id.to_string(), context_tokens_with_ratio(&history, ratio));
    }

    pub fn subtree_active(&self) -> bool {
        let Some(root) = self.selected_agent().map(|a| a.id.clone()) else { return false };
        let mut ids = vec![root];
        loop {
            let mut next = Vec::new();
            for a in &self.state.agents {
                if a.parent_id.as_deref().is_some_and(|p| ids.iter().any(|id| id == p)) && !ids.contains(&a.id) {
                    if a.status == "working" || a.status == "blocked" || self.queued.get(&a.id).copied().unwrap_or(0) > 0 {
                        return true;
                    }
                    next.push(a.id.clone());
                }
            }
            if next.is_empty() {
                return false;
            }
            ids.extend(next);
        }
    }
}
