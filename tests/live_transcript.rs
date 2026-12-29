use crate::common;

use common::{config, sandbox, text_frame, usage_frame, FakeServer};
use ordust::gui::model::{Action, GuiState, InputAction};
use ordust::{load_state, run_root, save_state, Engine, EngineEvent, EventSink, IoEventSink, Message};
use std::fs;
use std::time::{Duration, Instant};

fn seed_session(state_dir: &std::path::Path, agent_id: &str, messages: &[Message]) {
    let path = state_dir.join("sessions").join(format!("{}.jsonl", agent_id));
    fs::write(path, format!("{}\n", serde_json::to_string(messages).unwrap())).unwrap();
}

fn drain(rx: &std::sync::mpsc::Receiver<(String, EngineEvent)>, view: &mut GuiState, agent_id: &str) -> Vec<EngineEvent> {
    let mut events = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        match rx.recv_timeout(remaining.min(Duration::from_millis(100))) {
            Ok((id, ev)) => {
                if id == agent_id {
                    view.apply_event(agent_id, &ev);
                    let done = matches!(ev, EngineEvent::Done(_) | EngineEvent::Error(_));
                    events.push(ev);
                    if done {
                        break;
                    }
                }
            }
            Err(_) => {
                if events.iter().any(|e| matches!(e, EngineEvent::Done(_) | EngineEvent::Error(_))) {
                    break;
                }
            }
        }
    }
    events
}

#[test]
fn live_turn_shows_user_prompt_and_separate_new_assistant_after_prior_assistant_history() {
    let sb = sandbox("live-transcript");
    let srv = FakeServer::start(vec![common::Reply::sse(&[
        text_frame("BRAND NEW", Some("stop")),
        usage_frame(20, 5),
    ])]);
    let mut cfg = config(&srv.url, 60_000);
    cfg.model = "fake-model".into();
    let state = common::state_with(&sb.root, &sb.state);
    let prior = vec![
        common::msg("user", Some("OLD USER")),
        common::msg("assistant", Some("OLD ASSISTANT")),
    ];
    seed_session(&sb.state, "a1", &prior);
    save_state(&sb.state, &state).unwrap();
    let (engine, rx) = Engine::new(cfg, state.clone(), sb.state.clone());
    let mut view = GuiState::with_model(state, &sb.state, "fake-model", 60_000);

    engine.submit("a1", "NEW PROMPT").unwrap();
    let events = drain(&rx, &mut view, "a1");
    assert!(events.contains(&EngineEvent::UserPrompt("NEW PROMPT".into())), "{:?}", events);
    assert!(events.contains(&EngineEvent::Done("BRAND NEW".into())), "{:?}", events);

    let lines = view.transcripts.get("a1").unwrap();
    assert_eq!(lines.len(), 4, "{:?}", lines);
    assert_eq!(lines[0].text, "OLD USER");
    assert_eq!(lines[1].text, "OLD ASSISTANT");
    assert_eq!(lines[2].text, "NEW PROMPT");
    assert_eq!(lines[3].text, "BRAND NEW");
    assert_eq!(lines[2].kind, ordust::gui::model::TranscriptKind::User);
    assert_eq!(lines[3].kind, ordust::gui::model::TranscriptKind::Assistant);
}

#[test]
fn headless_output_unchanged_by_user_prompt_event() {
    let sb = sandbox("live-headless");
    let srv = FakeServer::start(vec![common::Reply::sse(&[
        text_frame("HEADLESS OK", Some("stop")),
        usage_frame(10, 3),
    ])]);
    let cfg = config(&srv.url, 60_000);
    let mut out = Vec::new();
    let mut err = Vec::new();
    run_root(&cfg, "HI", "root", &sb.state, &mut out, &mut err).unwrap();
    assert_eq!(String::from_utf8_lossy(&out), "HEADLESS OK");

    let mut out2 = Vec::new();
    let mut err2 = Vec::new();
    IoEventSink { out: &mut out2, err: &mut err2 }.emit(EngineEvent::UserPrompt("HI".into()));
    assert!(out2.is_empty() && err2.is_empty());
}

#[test]
fn engine_set_model_persists_and_overrides_stream_and_summary_requests() {
    let sb = sandbox("model-override");
    let srv = FakeServer::start(vec![
        common::Reply::sse(&[text_frame("FIRST", Some("stop")), usage_frame(10, 2)]),
        common::Reply::sse(&[text_frame("SECOND", Some("stop")), usage_frame(10, 2)]),
    ]);
    let cfg = config(&srv.url, 60_000);
    let state = common::state_with(&sb.root, &sb.state);
    save_state(&sb.state, &state).unwrap();
    let (engine, rx) = Engine::new(cfg, state.clone(), sb.state.clone());

    assert_eq!(engine.set_model("a1", Some("special-model")).unwrap(), "special-model");
    assert_eq!(load_state(&sb.state).unwrap().agents[0].model.as_deref(), Some("special-model"));
    engine.submit("a1", "one").unwrap();
    let mut view = GuiState::with_model(state.clone(), &sb.state, "fake-model", 60_000);
    let events = drain(&rx, &mut view, "a1");
    assert!(events.iter().any(|e| matches!(e, EngineEvent::Done(_))));
    assert_eq!(srv.stream_requests()[0]["model"], "special-model");

    assert_eq!(engine.set_model("a1", None).unwrap(), "deepseek-v4.1-flash");
    assert_eq!(load_state(&sb.state).unwrap().agents[0].model, None);
    engine.submit("a1", "two").unwrap();
    let events = drain(&rx, &mut view, "a1");
    assert!(events.iter().any(|e| matches!(e, EngineEvent::Done(_))));
    assert_eq!(srv.stream_requests()[1]["model"], "deepseek-v4.1-flash");

    let compact_srv = FakeServer::start(vec![common::Reply::sse(&[
        text_frame("COMPACTED", Some("stop")),
        usage_frame(10, 2),
    ])]);
    let mut compact_cfg = config(&compact_srv.url, 100);
    compact_cfg.model = "fake-model".into();
    let mut compact_state = state.clone();
    compact_state.agents[0].model = Some("summary-model".into());
    let mut long = Vec::new();
    for i in 0..20 {
        long.push(common::msg(if i % 2 == 0 { "user" } else { "assistant" },
            Some(&format!("message number {} with some words {}", i, "x".repeat(60)))));
    }
    seed_session(&sb.state, "a1", &long);
    save_state(&sb.state, &compact_state).unwrap();
    let (compact_engine, crx) = Engine::new(compact_cfg, compact_state, sb.state.clone());
    compact_engine.submit("a1", "finish").unwrap();
    let mut compact_view = GuiState::with_model(long_state(&sb.state), &sb.state, "fake-model", 100);
    let events = drain(&crx, &mut compact_view, "a1");
    assert!(events.iter().any(|e| matches!(e, EngineEvent::Done(_))));
    assert!(!compact_srv.summary_requests().is_empty());
    assert_eq!(compact_srv.summary_requests()[0]["model"], "summary-model");
    assert_eq!(compact_srv.stream_requests()[0]["model"], "summary-model");
}

fn long_state(state_dir: &std::path::Path) -> ordust::State {
    load_state(state_dir).unwrap()
}

#[test]
fn slash_model_alone_and_unknown_do_not_hit_server() {
    let sb = sandbox("slash-no-server");
    let srv = FakeServer::start(vec![common::Reply::sse(&[
        text_frame("unused", Some("stop")),
        usage_frame(1, 1),
    ])]);
    let state = common::state_with(&sb.root, &sb.state);
    let mut view = GuiState::with_model(state, &sb.state, "fake-model", 60_000);

    view.set_input("/model".into());
    let action = view.handle_input_enter();
    assert_eq!(action, Some(InputAction::Slash(Action::Redraw)));
    assert!(view.status_line.contains("deepseek-v4.1-flash"), "{}", view.status_line);
    assert!(view.status_line.contains("/model default"), "{}", view.status_line);

    view.set_input("/bogus".into());
    let action = view.handle_input_enter();
    assert_eq!(action, Some(InputAction::Slash(Action::Redraw)));
    assert!(view.status_line.contains("unknown command /bogus"), "{}", view.status_line);
    assert!(srv.requests().is_empty(), "slash commands must not hit server: {:?}", srv.requests());
}
