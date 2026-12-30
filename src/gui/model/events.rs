use super::{
    context_tokens_with_ratio, diff_view::push_tool_result, messages_to_lines, shorten, tool_call_display,
    EngineEvent, GuiState, TranscriptKind, TranscriptLine, LIVE_TOOL_OUTPUT_CAP,
};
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
            EngineEvent::ThinkingDelta(chunk) => {
                let lines = self.transcripts.entry(agent_id.to_string()).or_default();
                if lines.last().is_some_and(|l| l.kind == TranscriptKind::Thinking) {
                    lines.last_mut().unwrap().text.push_str(chunk);
                } else {
                    lines.push(TranscriptLine { kind: TranscriptKind::Thinking, text: chunk.clone() });
                }
            }
            EngineEvent::ToolCall { name, arguments } => {
                added += (name.len() + arguments.len() + 3) / 4 + 1;
                let text = tool_call_display(name, arguments);
                if !text.is_empty() {
                    self.transcripts.entry(agent_id.to_string()).or_default()
                        .push(TranscriptLine { kind: TranscriptKind::ToolCall, text });
                }
            }
            EngineEvent::ToolOutput { chunk, .. } => {
                let lines = self.transcripts.entry(agent_id.to_string()).or_default();
                if lines.last().is_some_and(|l| l.kind == TranscriptKind::ToolOutput) {
                    let remaining = LIVE_TOOL_OUTPUT_CAP.saturating_sub(lines.last().unwrap().text.len());
                    if remaining > 0 {
                        lines.last_mut().unwrap().text.push_str(&shorten(chunk, remaining));
                    }
                } else {
                    lines.push(TranscriptLine {
                        kind: TranscriptKind::ToolOutput,
                        text: shorten(chunk, LIVE_TOOL_OUTPUT_CAP),
                    });
                }
            }
            EngineEvent::ToolResult { name, result } => {
                added += (name.len() + result.len() + 3) / 4 + 1;
                let lines = self.transcripts.entry(agent_id.to_string()).or_default();
                lines.retain(|l| l.kind != TranscriptKind::ToolOutput);
                let mut indices = Vec::new();
                push_tool_result(lines, &mut indices, 0, name, result);
            }
            EngineEvent::Phase(phase) => {
                self.phases.insert(agent_id.to_string(), *phase);
            }
            EngineEvent::Status(status) => {
                if status == "blocked" || status == "error" {
                    self.clear_ephemeral(agent_id);
                }
                if status == "done" || status == "error" || status == "idle" {
                    self.phases.remove(agent_id);
                }
                let name = self.state.agents.iter().find(|a| a.id == agent_id)
                    .map(|a| a.name.as_str()).unwrap_or(agent_id);
                self.status_line = format!("{}: {}", name, status);
            }
            EngineEvent::Notice(text) => {
                self.transcripts.entry(agent_id.to_string()).or_default()
                    .push(TranscriptLine { kind: TranscriptKind::Notice, text: text.clone() });
            }
            EngineEvent::Done(text) => {
                self.clear_ephemeral(agent_id);
                self.phases.remove(agent_id);
                let name = self.state.agents.iter().find(|a| a.id == agent_id)
                    .map(|a| a.name.as_str()).unwrap_or(agent_id);
                self.status_line = format!("{}: done {}", name, shorten(text, 80));
                self.reconcile_transcript(agent_id);
                return;
            }
            EngineEvent::Error(err) => {
                self.clear_ephemeral(agent_id);
                self.phases.remove(agent_id);
                self.transcripts.entry(agent_id.to_string()).or_default()
                    .push(TranscriptLine { kind: TranscriptKind::Error, text: err.clone() });
                let name = self.state.agents.iter().find(|a| a.id == agent_id)
                    .map(|a| a.name.as_str()).unwrap_or(agent_id);
                self.status_line = format!("{}: error {}", name, shorten(err, 80));
            }
        }
        let ratio = self.state.agents.iter().find(|a| a.id == agent_id)
            .map(|a| a.token_ratio.clamp(0.5, 2.0)).unwrap_or(1.0);
        let added = (added as f32 * ratio).round() as usize;
        let total = self.history_tokens.get(agent_id).copied().unwrap_or(0) + added;
        self.history_tokens.insert(agent_id.to_string(), total);
    }

    fn clear_ephemeral(&mut self, agent_id: &str) {
        if let Some(lines) = self.transcripts.get_mut(agent_id) {
            lines.retain(|l| !matches!(l.kind, TranscriptKind::Thinking | TranscriptKind::ToolOutput));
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
        if self.selected_agent().is_some_and(|a| a.id == agent_id) {
            let following = self.is_following_output();
            self.replace_transcript_list();
            if following {
                self.follow_output();
            }
        }
    }
}
