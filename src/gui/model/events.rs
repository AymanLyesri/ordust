use super::{context_tokens_with_ratio, diff_view::push_tool_result, messages_to_lines, shorten, tool_call_display, EngineEvent, GuiState, TranscriptKind, TranscriptLine};
use crate::load_session_history;

impl GuiState {
    pub fn apply_event(&mut self, agent_id: &str, event: &EngineEvent) {
        let mut added = 0usize;
        match event {
            EngineEvent::UserPrompt(text) => {
                added += (text.len() + 3) / 4 + 1;
                self.transcripts.entry(agent_id.to_string()).or_default()
                    .push(TranscriptLine { kind: TranscriptKind::User, text: text.clone() });
            }
            EngineEvent::TextDelta(chunk) => {
                added += (chunk.len() + 3) / 4 + 1;
                let lines = self.transcripts.entry(agent_id.to_string()).or_default();
                if lines.last().is_some_and(|l| l.kind == TranscriptKind::Assistant) {
                    lines.last_mut().unwrap().text.push_str(chunk);
                } else {
                    lines.push(TranscriptLine { kind: TranscriptKind::Assistant, text: chunk.clone() });
                }
            }
            EngineEvent::ToolCall { name, arguments } => {
                added += (name.len() + arguments.len() + 3) / 4 + 1;
                self.transcripts.entry(agent_id.to_string()).or_default()
                    .push(TranscriptLine { kind: TranscriptKind::ToolCall, text: tool_call_display(name, arguments) });
            }
            EngineEvent::ToolResult { name, result } => {
                added += (name.len() + result.len() + 3) / 4 + 1;
                let lines = self.transcripts.entry(agent_id.to_string()).or_default();
                let mut indices = Vec::new();
                push_tool_result(lines, &mut indices, 0, name, result);
            }
            EngineEvent::Status(status) => {
                let name = self.state.agents.iter().find(|a| a.id == agent_id)
                    .map(|a| a.name.as_str()).unwrap_or(agent_id);
                self.status_line = format!("{}: {}", name, status);
            }
            EngineEvent::Notice(text) => {
                self.transcripts.entry(agent_id.to_string()).or_default()
                    .push(TranscriptLine { kind: TranscriptKind::Notice, text: text.clone() });
            }
            EngineEvent::Done(text) => {
                let name = self.state.agents.iter().find(|a| a.id == agent_id)
                    .map(|a| a.name.as_str()).unwrap_or(agent_id);
                self.status_line = format!("{}: done {}", name, shorten(text, 80));
                self.reconcile_transcript(agent_id);
                if self.auto_follow {
                    self.follow_output();
                }
                return;
            }
            EngineEvent::Error(err) => {
                self.transcripts.entry(agent_id.to_string()).or_default()
                    .push(TranscriptLine { kind: TranscriptKind::Error, text: err.clone() });
                let name = self.state.agents.iter().find(|a| a.id == agent_id)
                    .map(|a| a.name.as_str()).unwrap_or(agent_id);
                self.status_line = format!("{}: error {}", name, shorten(err, 80));
            }
            _ => {}
        }
        let ratio = self.state.agents.iter().find(|a| a.id == agent_id)
            .map(|a| a.token_ratio.clamp(0.5, 2.0)).unwrap_or(1.0);
        let added = (added as f32 * ratio).round() as usize;
        let total = self.history_tokens.get(agent_id).copied().unwrap_or(0) + added;
        self.history_tokens.insert(agent_id.to_string(), total);
        if self.auto_follow {
            self.follow_output();
        }
    }

    fn reconcile_transcript(&mut self, agent_id: &str) {
        let history = load_session_history(&self.state_dir, agent_id);
        if history.is_empty() {
            return;
        }
        let ratio = self.state.agents.iter().find(|a| a.id == agent_id)
            .map(|a| a.token_ratio).unwrap_or(1.0);
        self.history_tokens.insert(agent_id.to_string(), context_tokens_with_ratio(&history, ratio));
        self.transcripts.insert(agent_id.to_string(), messages_to_lines(&history));
        self.clear_selection();
        self.close_search();
        self.follow_output();
    }
}
