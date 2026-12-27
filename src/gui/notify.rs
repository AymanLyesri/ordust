use crate::State;
use std::collections::HashMap;
use std::process::{Command, Stdio};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notification {
    pub title: String,
    pub body: String,
}

pub struct NotificationTracker {
    seen: HashMap<String, String>,
    enabled: bool,
}

impl Default for NotificationTracker {
    fn default() -> Self {
        Self::new(true)
    }
}

impl NotificationTracker {
    pub fn new(enabled: bool) -> Self {
        Self { seen: HashMap::new(), enabled }
    }

    pub fn decide(&mut self, prev: &State, next: &State) -> Vec<Notification> {
        if !self.enabled {
            return Vec::new();
        }
        let mut out = Vec::new();
        for agent in &next.agents {
            let reason = match agent.status.as_str() {
                "blocked" => {
                    if let Some(a) = &agent.pending_approval {
                        format!("approval: {} {}", a.tool, shorten(&a.summary.replace(['\r', '\n'], " "), 60))
                    } else if let Some(q) = &agent.pending_question {
                        shorten(&q.replace(['\r', '\n'], " "), 80)
                    } else {
                        "waiting for you".into()
                    }
                }
                "error" => "agent error".into(),
                _ => {
                    self.seen.remove(&agent.id);
                    continue;
                }
            };
            if self.seen.get(&agent.id) == Some(&reason) {
                continue;
            }
            let was = prev.agents.iter().find(|a| a.id == agent.id)
                .map(|a| a.status.as_str()).unwrap_or("");
            if was == agent.status {
                continue;
            }
            self.seen.insert(agent.id.clone(), reason.clone());
            let workspace = next.workspaces.iter().find(|w| w.id == agent.workspace)
                .map(|w| w.name.as_str()).unwrap_or(&agent.workspace);
            out.push(Notification {
                title: "ordust".into(),
                body: format!("{} · {} · {}", agent.name, workspace, reason),
            });
        }
        out
    }
}

pub fn notification_target(note: &Notification, state: &State) -> Option<String> {
    state.agents.iter()
        .find(|a| note.body.starts_with(&format!("{} · ", a.name)))
        .map(|a| a.id.clone())
}

fn shorten(s: &str, max: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= max {
        return s.to_string();
    }
    format!("{}…", chars[..max].iter().collect::<String>())
}

pub fn send_notification(notification: &Notification, path: Option<&str>) -> bool {
    let mut cmd = Command::new("notify-send");
    cmd.arg(&notification.title)
        .arg(&notification.body)
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(path) = path {
        cmd.env("PATH", path);
    }
    cmd.status().map(|s| s.success()).unwrap_or(false)
}
