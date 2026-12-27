use super::{Action, Focus, GuiState};

pub const MODEL_ROW_HEIGHT: f32 = 28.0;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelChoice {
    pub provider: String,
    pub model: String,
    pub primary: bool,
}

impl ModelChoice {
    pub fn label(&self) -> String {
        format!("{}/{}", self.provider, self.model)
    }

    pub fn badge(&self) -> &'static str {
        if self.primary { "default" } else { "fallback" }
    }
}

impl GuiState {
    pub fn set_model_choices(&mut self, choices: Vec<ModelChoice>) {
        self.model_choices = choices;
    }

    pub fn model_picker_items(&self) -> Vec<ModelChoice> {
        let q = self.model_picker_query.trim().to_ascii_lowercase();
        self.model_choices.iter().filter(|c| {
            q.is_empty()
                || c.provider.to_ascii_lowercase().contains(&q)
                || c.model.to_ascii_lowercase().contains(&q)
                || c.label().to_ascii_lowercase().contains(&q)
        }).cloned().collect()
    }

    pub fn open_model_picker(&mut self) -> bool {
        if self.model_choices.is_empty() {
            return false;
        }
        self.close_slash();
        self.model_picker_open = true;
        self.model_picker_query.clear();
        self.model_picker_selected = 0;
        self.focus = Focus::Input;
        self.input.clear();
        true
    }

    pub fn close_model_picker(&mut self) {
        self.model_picker_open = false;
        self.model_picker_query.clear();
        self.model_picker_selected = 0;
        self.refresh_slash();
    }

    pub fn move_model_picker(&mut self, delta: isize) {
        let len = self.model_picker_items().len();
        if len == 0 {
            self.model_picker_selected = 0;
            return;
        }
        self.model_picker_selected = (self.model_picker_selected as isize + delta).rem_euclid(len as isize) as usize;
    }

    pub fn model_picker_push(&mut self, text: &str) {
        self.model_picker_query.push_str(text);
        self.model_picker_selected = 0;
    }

    pub fn model_picker_backspace(&mut self) {
        self.model_picker_query.pop();
        self.model_picker_selected = 0;
    }

    pub fn model_picker_choose(&mut self, index: usize) -> Action {
        let items = self.model_picker_items();
        let Some(choice) = items.get(index).cloned() else { return Action::Redraw };
        let Some(agent_id) = self.selected_agent().map(|a| a.id.clone()) else {
            self.close_model_picker();
            return Action::Redraw;
        };
        self.close_model_picker();
        let model = if choice.primary { None } else { Some(choice.model) };
        Action::SetModel { agent_id, model }
    }

    pub fn model_picker_choose_selected(&mut self) -> Action {
        let items = self.model_picker_items();
        if items.is_empty() {
            return Action::Redraw;
        }
        let idx = self.model_picker_selected.min(items.len() - 1);
        self.model_picker_choose(idx)
    }

    pub fn model_picker_visible(&self) -> bool {
        self.model_picker_open
    }
}
