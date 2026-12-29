use crate::control::{self, ControlResponse};
use gpui::Context;
use serde_json::Value;
use std::io;
use std::os::unix::net::UnixStream;
use super::GuiView;

fn op_is_engine_event(op: &str) -> bool {
    op == crate::engine::events_push::EVENT_OP
}

impl GuiView {
    fn flush_responses(&mut self) {
        let pending = std::mem::take(&mut self.pending_responses);
        for (mut stream, mut data) in pending {
            match control::write_response_bytes(&mut stream, &mut data) {
                Ok(true) | Err(_) => {}
                Ok(false) => self.pending_responses.push((stream, data)),
            }
        }
    }

    pub(super) fn drain_control(&mut self, cx: &mut Context<Self>) -> bool {
        self.flush_responses();
        let mut changed = false;
        if let Some(listener) = &self.control {
            loop {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let _ = stream.set_nonblocking(true);
                        self.pending_control.push(stream);
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                    Err(_) => break,
                }
            }
        }
        let pending_streams = std::mem::take(&mut self.pending_control);
        let mut remaining: Vec<UnixStream> = Vec::new();
        for mut stream in pending_streams {
            match control::read_request(&mut stream) {
                Ok(Some(req)) => {
                    let is_event = op_is_engine_event(&req.op);
                    let response = control::dispatch(req, &mut |op, args| {
                        if op == crate::engine::events_push::EVENT_OP {
                            return crate::engine::events_push::parse_event_args(args)
                                .filter(|(agent, _)| self.model.state.agents.iter().any(|a| a.id == *agent))
                                .map(|(agent, event)| {
                                    self.model.apply_event(&agent, &event);
                                    serde_json::json!({"ok": true})
                                })
                                .ok_or_else(|| "invalid agent or event payload".to_string());
                        }
                        if op == crate::rebuild::RELOAD_OP {
                            self.handle_reload_control(args)
                        } else {
                            control::engine::handle(&self.engine, &self.engine.rt.state_dir, op, args)
                        }
                    });
                    if let Ok(mut data) = control::encode_response(&response) {
                        match control::write_response_bytes(&mut stream, &mut data) {
                            Ok(true) | Err(_) => {}
                            Ok(false) => self.pending_responses.push((stream, data)),
                        }
                    }
                    changed = true;
                    if response.ok && is_event {
                        cx.notify();
                    } else if response.ok {
                        self.after_control(&response, cx);
                    }
                }
                Ok(None) => {}
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => remaining.push(stream),
                Err(_) => {
                    let err = ControlResponse { ok: false, data: Value::Null, error: "invalid control request".into() };
                    let _ = control::write_response(&mut stream, &err);
                    changed = true;
                }
            }
        }
        self.pending_control = remaining;
        changed
    }

    fn after_control(&mut self, _response: &ControlResponse, cx: &mut Context<Self>) {
        let selected = self.model.selected_agent().map(|a| a.id.clone());
        self.model.refresh_state(self.engine.rt.state.lock().unwrap().clone());
        self.model.sync_queued(self.engine.queued_counts());
        self.model.sync_queued_prompts(self.engine.queued_prompts());
        self.model.refresh_context_cap(&self.config);
        if let Some(id) = selected {
            self.model.reload_tokens(&id);
        }
        self.apply_scroll_offset();
        self.notify_transitions(cx);
        cx.notify();
    }
}
