use ordust::gui::model::{send_notification, Notification, NotificationTracker};
use std::fs;
use std::path::PathBuf;

struct Sandbox(PathBuf);

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn sandbox(name: &str) -> Sandbox {
    let root = PathBuf::from("/tmp/ordust-scratch").join(format!("{}-{}", name, std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    Sandbox(root)
}

fn agent(status: &str, question: Option<&str>, approval: Option<(&str, &str)>) -> ordust::Agent {
    ordust::Agent {
        id: "a1".into(),
        name: "root".into(),
        parent_id: None,
        workspace: "w1".into(),
        cwd: "/work/proj".into(),
        status: status.into(),
        session_file: String::new(),
        created: 1,
        prompt_tokens: 0,
        completion_tokens: 0,
        pending_question: question.map(str::to_string),
        pending_options: Vec::new(),
        pending_approval: approval.map(|(tool, summary)| ordust::PendingApproval {
            tool: tool.into(),
            summary: summary.into(),
        }),
        token_ratio: 1.0, model: None, last_tok_s: 0.0, cached_tokens: 0, reported_cost: 0.0, profile: "angel".into(), parent_notified: false,
    }
}

fn state(a: ordust::Agent) -> ordust::State {
    ordust::State {
        ui: Default::default(),
        agents: vec![a],
        workspaces: vec![ordust::Workspace {
            id: "w1".into(),
            name: "proj".into(),
            path: "/work/proj".into(),
            system_prompt: None,
            acceptance_cmd: None,
            verify: None,
        }],
    }
}

#[test]
fn notification_decision_detects_transitions_and_dedupes() {
    let idle = state(agent("idle", None, None));
    let blocked_q = state(agent("blocked", Some("Which branch?"), None));
    let working = state(agent("working", None, None));
    let blocked_a = state(agent("blocked", None, Some(("bash", "rm -rf tmp"))));
    let error = state(agent("error", None, None));

    let mut tracker = NotificationTracker::default();
    assert!(tracker.decide(&idle, &idle).is_empty());
    let notes = tracker.decide(&idle, &blocked_q);
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].title, "ordust");
    assert!(notes[0].body.contains("root") && notes[0].body.contains("proj") && notes[0].body.contains("Which branch?"), "{}", notes[0].body);
    assert!(tracker.decide(&blocked_q, &blocked_q).is_empty(), "no repeat while still blocked");
    assert!(tracker.decide(&blocked_q, &working).is_empty());
    let notes = tracker.decide(&working, &blocked_a);
    assert_eq!(notes.len(), 1);
    assert!(notes[0].body.contains("bash"), "{}", notes[0].body);
    assert!(tracker.decide(&blocked_a, &blocked_a).is_empty());
    let notes = tracker.decide(&blocked_a, &error);
    assert_eq!(notes.len(), 1);
    assert!(notes[0].body.contains("error"), "{}", notes[0].body);
    assert!(tracker.decide(&error, &error).is_empty());
    assert!(tracker.decide(&error, &idle).is_empty());
    assert_eq!(tracker.decide(&idle, &error).len(), 1, "new transition after recovery fires");

    let mut disabled = NotificationTracker::new(false);
    assert!(disabled.decide(&idle, &blocked_q).is_empty());
}

#[test]
fn fake_notify_send_receives_title_and_body() {
    let sb = sandbox("notify-cmd");
    let bin = sb.0.join("bin");
    let log = sb.0.join("log");
    fs::create_dir_all(&bin).unwrap();
    let script = format!("#!/bin/sh\nprintf '%s|%s\\n' \"$1\" \"$2\" >> '{}'\n", log.display());
    fs::write(bin.join("notify-send"), script).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(bin.join("notify-send"), fs::Permissions::from_mode(0o755)).unwrap();
    }

    let note = Notification { title: "ordust".into(), body: "root · proj · waiting for you".into() };
    assert!(send_notification(&note, Some(bin.to_str().unwrap())));
    let content = fs::read_to_string(&log).unwrap();
    assert_eq!(content, "ordust|root · proj · waiting for you\n");
    assert!(!send_notification(&note, Some(sb.0.to_str().unwrap())), "missing notify-send is silent no-op");
}
