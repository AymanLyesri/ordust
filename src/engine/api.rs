use super::compact::compact_history_manual;
use super::{append_session, descendants, load_session_history, record_usage, run_agent_turn_queued, save_state};
use crate::types::{check_cancelled, ChannelEventSink, Config, EngineEvent, Runtime, State, Wait, WaitReply};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use std::path::{Path, PathBuf};

#[derive(Default)]
struct QueueState {
    pending: HashMap<String, VecDeque<String>>,
    active: HashSet<String>,
    removed: HashSet<String>,
    done: Arc<Condvar>,
}

pub struct Engine {
    pub rt: Arc<Runtime>,
    pub(super) tx: mpsc::Sender<(String, EngineEvent)>,
    queue: Arc<Mutex<QueueState>>,
}

impl Engine {
    pub fn new(config: Config, state: State, state_dir: PathBuf) -> (Self, mpsc::Receiver<(String, EngineEvent)>) {
        let (tx, rx) = mpsc::channel();
        let rt = Arc::new(Runtime {
            state: Mutex::new(state), config, state_dir, events: Some(tx.clone()),
            asks: Mutex::new(HashMap::new()), ask_condvar: Condvar::new(),
            cancels: Mutex::new(HashMap::new()), active: Mutex::new(HashSet::new()), active_condvar: Condvar::new(),
            owned_agents: Mutex::new(HashSet::new()),
        });
        (Self { rt, tx, queue: Arc::new(Mutex::new(QueueState::default())) }, rx)
    }

    pub fn submit(&self, agent_id: &str, prompt: &str) -> Result<bool, String> {
        if prompt.trim().is_empty() {
            return Err("prompt must not be empty".into());
        }
        let agent = {
            let state = self.rt.state.lock().unwrap();
            state.agents.iter().find(|a| a.id == agent_id).cloned()
                .ok_or_else(|| format!("unknown agent {}", agent_id))?
        };
        if agent.status == "blocked" && agent.pending_question.is_some() {
            return self.reply(agent_id, prompt);
        }
        if agent.status == "blocked" && agent.pending_approval.is_some() {
            return Err(format!("approval pending for agent {} (use approve)", agent_id));
        }
        if agent.status == "working" && !self.is_active(agent_id) {
            return Err(format!("agent {} is working in an external process", agent_id));
        }
        let started = {
            let mut q = self.queue.lock().unwrap();
            if q.active.contains(agent_id) {
                q.pending.entry(agent_id.to_string()).or_default().push_back(prompt.to_string());
                false
            } else {
                q.active.insert(agent_id.to_string());
                true
            }
        };
        if started {
            let rt = Arc::clone(&self.rt);
            let tx = self.tx.clone();
            let queue = Arc::clone(&self.queue);
            let mut next_prompt = prompt.to_string();
            rt.active.lock().unwrap().insert(agent.id.clone());
            rt.cancel_token(&agent.id).store(false, Ordering::SeqCst);
            thread::spawn(move || {
                loop {
                    rt.active.lock().unwrap().insert(agent.id.clone());
                    let mut sink = ChannelEventSink { agent_id: agent.id.clone(), tx: tx.clone() };
                    let drain_queue = || {
                        let mut q = queue.lock().unwrap();
                        if q.removed.contains(&agent.id) {
                            return None;
                        }
                        q.pending.get_mut(&agent.id).and_then(|d| d.pop_front())
                    };
                    let _ = run_agent_turn_queued(&rt, &agent, &next_prompt, &mut sink, drain_queue);
                    let next = {
                        let mut q = queue.lock().unwrap();
                        let next = q.pending.get_mut(&agent.id).and_then(|d| d.pop_front());
                        if next.is_none() || q.removed.contains(&agent.id) {
                            q.active.remove(&agent.id);
                            q.done.notify_all();
                            None
                        } else {
                            next
                        }
                    };
                    match next {
                        Some(p) => {
                            rt.cancel_token(&agent.id).store(false, Ordering::SeqCst);
                            next_prompt = p;
                        }
                        None => break,
                    }
                }
                let mut active = rt.active.lock().unwrap();
                active.remove(&agent.id);
                rt.active_condvar.notify_all();
            });
        }
        Ok(started)
    }

    pub fn reply(&self, agent_id: &str, text: &str) -> Result<bool, String> {
        let text = text.trim();
        if text.is_empty() {
            return Err("reply must not be empty".into());
        }
        let mut asks = self.rt.asks.lock().unwrap();
        let wait = asks.get(agent_id).map(|(w, d)| (w.clone(), d.is_some())).unwrap_or((Wait::Question, true));
        if !matches!(wait.0, Wait::Question) || wait.1 {
            return Err(format!("agent {} is not waiting for a reply", agent_id));
        }
        {
            let mut state = self.rt.state.lock().unwrap();
            if let Some(a) = state.agents.iter_mut().find(|a| a.id == agent_id) {
                a.status = "working".into();
                a.pending_question = None;
                a.pending_options.clear();
            }
            let _ = save_state(&self.rt.state_dir, &state);
        }
        asks.insert(agent_id.to_string(), (Wait::Question, Some(WaitReply::Question(text.to_string()))));
        if let Some(tx) = &self.rt.events {
            let _ = tx.send((agent_id.to_string(), EngineEvent::Status("working".into())));
        }
        self.rt.ask_condvar.notify_all();
        Ok(true)
    }

    pub fn approve(&self, agent_id: &str, allow: bool) -> Result<bool, String> {
        let mut asks = self.rt.asks.lock().unwrap();
        let wait = asks.get(agent_id).map(|(w, d)| (w.clone(), d.is_some())).unwrap_or((Wait::Question, true));
        let Wait::Approval(approval) = wait.0 else {
            return Err(format!("agent {} is not waiting for approval", agent_id));
        };
        if wait.1 {
            return Err(format!("agent {} is not waiting for approval", agent_id));
        }
        {
            let mut state = self.rt.state.lock().unwrap();
            if let Some(a) = state.agents.iter_mut().find(|a| a.id == agent_id) {
                a.status = "working".into();
                a.pending_approval = None;
            }
            let _ = save_state(&self.rt.state_dir, &state);
        }
        asks.insert(agent_id.to_string(), (Wait::Approval(approval), Some(WaitReply::Approval(allow))));
        if let Some(tx) = &self.rt.events {
            let _ = tx.send((agent_id.to_string(), EngineEvent::Status("working".into())));
        }
        self.rt.ask_condvar.notify_all();
        Ok(true)
    }

    pub fn set_model(&self, agent_id: &str, model: Option<&str>) -> Result<String, String> {
        if let Some(name) = model {
            if name.trim().is_empty() {
                return Err("model must not be empty".into());
            }
        }
        let effective = {
            let mut state = self.rt.state.lock().unwrap();
            let agent = state.agents.iter_mut().find(|a| a.id == agent_id)
                .ok_or_else(|| format!("unknown agent {}", agent_id))?;
            agent.model = model.map(|m| m.trim().to_string());
            let effective = crate::profiles::agent_model(agent, &self.rt.config.model);
            save_state(&self.rt.state_dir, &state)?;
            effective
        };
        let _ = self.tx.send((agent_id.to_string(), EngineEvent::Notice(format!("model: {}", effective))));
        Ok(effective)
    }

    pub fn set_profile(&self, agent_id: &str, profile: &str) -> Result<(), String> {
        let name = profile.trim().to_ascii_lowercase();
        if !crate::profiles::is_known_profile(&name) {
            return Err(format!("error: unknown profile {}", profile.trim()));
        }
        {
            let mut state = self.rt.state.lock().unwrap();
            let agent = state.agents.iter_mut().find(|a| a.id == agent_id)
                .ok_or_else(|| format!("unknown agent {}", agent_id))?;
            agent.profile = name.clone();
            save_state(&self.rt.state_dir, &state)?;
        }
        let _ = self.tx.send((agent_id.to_string(), EngineEvent::Notice(format!("profile: {}", name))));
        Ok(())
    }

    pub fn spawn_child(&self, parent_id: &str, name: &str, prompt: Option<&str>) -> Result<crate::Agent, String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("child name must not be empty".into());
        }
        let child = {
            let mut state = self.rt.state.lock().unwrap();
            let parent = state.agents.iter().find(|a| a.id == parent_id).cloned()
                .ok_or_else(|| format!("unknown agent {}", parent_id))?;
            let children = state.agents.iter().filter(|a| a.parent_id.as_deref() == Some(parent_id)).count();
            if children >= crate::MAX_CHILDREN {
                return Err(format!("error: max children ({}) exceeded for agent {}", crate::MAX_CHILDREN, parent.name));
            }
            let mut depth = 0;
            let mut cur = parent.clone();
            while let Some(pid) = cur.parent_id.clone() {
                depth += 1;
                cur = state.agents.iter().find(|a| a.id == pid).cloned()
                    .ok_or_else(|| format!("unknown parent {}", pid))?;
            }
            if depth >= crate::MAX_DEPTH {
                return Err(format!("error: max depth ({}) exceeded", crate::MAX_DEPTH));
            }
            let profile = crate::profiles::resolve_child_profile(&parent.profile, Path::new(&parent.cwd), None, name)?;
            let mut child = crate::state::new_agent(&mut state, Some(parent.id.clone()), name, &parent.workspace, Path::new(&parent.cwd), &self.rt.state_dir);
            child.profile = profile;
            child.status = "idle".into();
            state.agents.push(child.clone());
            save_state(&self.rt.state_dir, &state)?;
            child
        };
        if let Some(p) = prompt {
            self.submit(&child.id, p)?;
        }
        Ok(child)
    }

    pub fn cancel_all(&self) -> usize {
        let tokens: Vec<_> = self.rt.cancels.lock().unwrap().values().cloned().collect();
        let mut count = 0;
        for token in tokens {
            if !token.swap(true, Ordering::SeqCst) {
                count += 1;
            }
        }
        self.rt.ask_condvar.notify_all();
        count
    }

    pub fn cancel(&self, agent_id: &str) -> Result<bool, String> {
        let exists = self.rt.state.lock().unwrap().agents.iter().any(|a| a.id == agent_id);
        if !exists {
            return Err(format!("unknown agent {}", agent_id));
        }
        let asked = self.rt.asks.lock().unwrap().contains_key(agent_id);
        let active = self.rt.is_active(agent_id);
        self.rt.cancel_token(agent_id).store(true, Ordering::SeqCst);
        self.rt.ask_condvar.notify_all();
        Ok(active || asked)
    }

    pub fn cancel_subtree(&self, agent_id: &str) -> Result<usize, String> {
        let ids = descendants(&self.rt.state.lock().unwrap(), agent_id);
        if ids.is_empty() {
            return Err(format!("unknown agent {}", agent_id));
        }
        let mut cancelled = 0;
        for id in ids {
            if self.cancel(&id)? {
                cancelled += 1;
            }
        }
        Ok(cancelled)
    }

    pub fn compact(&self, agent_id: &str) -> Result<bool, String> {
        let agent = self.rt.state.lock().unwrap().agents.iter().find(|a| a.id == agent_id).cloned()
            .ok_or_else(|| format!("unknown agent {}", agent_id))?;
        if agent.status != "idle" && agent.status != "done" {
            return Err(format!("agent {} is not idle", agent_id));
        }
        if self.is_active(agent_id) {
            return Err(format!("agent {} is still active", agent_id));
        }
        let history = load_session_history(&self.rt.state_dir, agent_id);
        let cancel = AtomicBool::new(false);
        let model = crate::profiles::agent_model(&agent, &self.rt.config.model);
        let (messages, usage, compacted) = compact_history_manual(&self.rt.config, &model, &history, &cancel, agent.token_ratio.clamp(0.5, 2.0))?;
        check_cancelled(&cancel)?;
        if !compacted {
            return Ok(false);
        }
        let removed = history.len() - messages.len();
        append_session(&self.rt, agent_id, &messages);
        if let Some(u) = usage {
            record_usage(&self.rt, agent_id, &[], "", Some(u), None);
        }
        let _ = self.tx.send((agent_id.to_string(), EngineEvent::Notice(format!("compacted {} messages -> summary", removed))));
        Ok(true)
    }

    pub fn remove(&self, agent_id: &str) -> Result<(), String> {
        if !self.rt.state.lock().unwrap().agents.iter().any(|a| a.id == agent_id) {
            return Err(format!("unknown agent {}", agent_id));
        }
        let deadline = Instant::now() + Duration::from_secs(10);
        let ids = loop {
            let ids = descendants(&self.rt.state.lock().unwrap(), agent_id);
            for id in &ids {
                let _ = self.cancel(id);
            }
            {
                let mut q = self.queue.lock().unwrap();
                for id in &ids {
                    q.pending.remove(id);
                    q.removed.insert(id.clone());
                }
            }
            if self.rt.wait_inactive(&ids, deadline) {
                let current = descendants(&self.rt.state.lock().unwrap(), agent_id);
                if current == ids {
                    break ids;
                }
            } else {
                break descendants(&self.rt.state.lock().unwrap(), agent_id);
            }
        };
        for id in &ids {
            self.rt.cancels.lock().unwrap().remove(id);
            self.rt.asks.lock().unwrap().remove(id);
        }
        self.rt.ask_condvar.notify_all();
        {
            let mut q = self.queue.lock().unwrap();
            for id in &ids {
                q.active.remove(id);
                q.removed.insert(id.clone());
            }
            while ids.iter().any(|id| q.active.contains(id)) {
                let done = Arc::clone(&q.done);
                let (guard, _) = done.wait_timeout(q, Duration::from_millis(50)).unwrap();
                q = guard;
            }
        }
        let mut state = self.rt.state.lock().unwrap();
        state.agents.retain(|a| !ids.contains(&a.id));
        save_state(&self.rt.state_dir, &state)
    }

    pub fn add_workspace(&self, path: &Path) -> Result<crate::Agent, String> {
        let mut state = self.rt.state.lock().unwrap();
        super::super::create_workspace(&self.rt.state_dir, &mut state, path)
    }

    pub fn add_agent(&self, workspace_id: &str) -> Result<crate::Agent, String> {
        let mut state = self.rt.state.lock().unwrap();
        let ws = state.workspaces.iter().find(|w| w.id == workspace_id).cloned()
            .ok_or_else(|| format!("unknown workspace {}", workspace_id))?;
        let profile = crate::profiles::DEFAULT_PROFILE;
        let existing: HashSet<String> = state.agents.iter().map(|a| a.name.clone()).collect();
        let name = if !existing.contains(profile) {
            profile.to_string()
        } else {
            (2..).map(|n| format!("{}-{}", profile, n))
                .find(|candidate| !existing.contains(candidate))
                .unwrap_or_else(|| format!("{}-{}", profile, existing.len() + 1))
        };
        let mut agent = crate::state::new_agent(&mut state, None, &name, &ws.id, Path::new(&ws.path), &self.rt.state_dir);
        agent.profile = profile.to_string();
        agent.status = "idle".into();
        state.agents.push(agent.clone());
        save_state(&self.rt.state_dir, &state)?;
        Ok(agent)
    }

    pub fn rename_workspace(&self, id: &str, name: &str) -> Result<String, String> {
        let mut state = self.rt.state.lock().unwrap();
        let out = super::workspaces::rename_in_state(&mut state, id, name)?;
        save_state(&self.rt.state_dir, &state)?;
        Ok(out)
    }

    pub fn create_worktree_workspace(&self, repo: &str, branch: &str) -> Result<crate::Agent, String> {
        let target = super::workspaces::worktree_target(&self.rt.config, repo, branch)?;
        let mut state = self.rt.state.lock().unwrap();
        super::super::create_workspace(&self.rt.state_dir, &mut state, &target)
    }

    pub fn remove_workspace(&self, id: &str) -> Result<(), String> {
        super::remove_workspace(self, id)
    }

    pub fn is_active(&self, agent_id: &str) -> bool {
        self.queue.lock().unwrap().active.contains(agent_id) || self.rt.is_active(agent_id)
    }

    pub fn deliver_finished_children(&self) -> usize {
        let state = self.rt.state.lock().unwrap().clone();
        let mut delivered = 0usize;
        for child in state.agents.iter().filter(|a| {
            a.parent_id.is_some() && (a.status == "done" || a.status == "error") && !a.parent_notified
        }) {
            let Some(parent) = state.agents.iter().find(|a| Some(a.id.as_str()) == child.parent_id.as_deref()) else {
                self.mark_parent_notified(&child.id);
                continue;
            };
            if parent.status == "blocked" || (parent.status == "working" && !self.is_active(&parent.id)) {
                continue;
            }
            let final_text = crate::load_session_history(&self.rt.state_dir, &child.id).into_iter().rev()
                .find(|m| m.role == "assistant").and_then(|m| m.content).unwrap_or_default();
            let final_text = final_text.trim();
            if already_reported_to_parent(&self.rt.state_dir, &parent.id, child, final_text) {
                self.mark_parent_notified(&child.id);
                continue;
            }
            let body = if final_text.is_empty() {
                format!("(no final response text available; status: {})", child.status)
            } else {
                final_text.to_string()
            };
            let prompt = format!("Child agent {} ({}, {}) finished. Final response:\n\n{}", child.name, child.id, child.status, body);
            if self.submit(&parent.id, &prompt).is_ok() {
                self.mark_parent_notified(&child.id);
                delivered += 1;
            }
        }
        delivered
    }

    fn mark_parent_notified(&self, child_id: &str) {
        let mut state = self.rt.state.lock().unwrap();
        if let Some(child) = state.agents.iter_mut().find(|a| a.id == child_id) {
            child.parent_notified = true;
        }
        let _ = crate::save_state(&self.rt.state_dir, &state);
    }

    pub fn queued_counts(&self) -> HashMap<String, usize> {
        self.queue.lock().unwrap().pending.iter()
            .filter_map(|(id, q)| (!q.is_empty()).then_some((id.clone(), q.len())))
            .collect()
    }

    pub fn queued_prompts(&self) -> HashMap<String, Vec<String>> {
        self.queue.lock().unwrap().pending.iter()
            .map(|(id, q)| (id.clone(), q.iter().cloned().collect()))
            .collect()
    }
}

fn already_reported_to_parent(state_dir: &Path, parent_id: &str, child: &crate::Agent, final_text: &str) -> bool {
    crate::load_session_history(state_dir, parent_id).iter().any(|m| {
        if m.role == "tool" && m.name.as_deref() == Some("spawn_agent") {
            let content = m.content.as_deref().unwrap_or("");
            content.contains(&child.name) || (!final_text.is_empty() && content.contains(final_text))
        } else {
            m.tool_calls.as_ref().is_some_and(|calls| calls.iter().any(|c| {
                c.function.name == "spawn_agent"
                    && serde_json::from_str::<serde_json::Value>(&c.function.arguments).ok()
                        .and_then(|v| v["name"].as_str().map(str::to_string))
                        .as_deref() == Some(child.name.as_str())
            }))
        }
    })
}
