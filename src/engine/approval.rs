use serde_json::Value;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, MutexGuard};
use std::time::Duration;
use crate::state::set_blocked_approval;
use crate::tools::{needs_approval, truncate};
use crate::types::{AgentCtx, EngineEvent, PendingApproval, Runtime, Wait, WaitReply};

pub(crate) enum Approval {
    Proceed,
    Result(String),
    Cancelled,
}

pub(crate) fn check_approval(
    name: &str,
    arguments: &str,
    rt: &Arc<Runtime>,
    ctx: &AgentCtx,
    cancel: &AtomicBool,
) -> Approval {
    let args: Value = match serde_json::from_str::<Value>(arguments) {
        Ok(v) if v.is_object() => v,
        _ => return Approval::Proceed,
    };
    if !needs_approval(name, &args, &ctx.cwd, rt.config.permission_mode) {
        return Approval::Proceed;
    }
    if rt.events.is_none() {
        return Approval::Result(format!(
            "approval required (permission_mode={}) and no interactive user",
            rt.config.permission_mode.as_str()
        ));
    }
    let approval = PendingApproval { tool: name.to_string(), summary: truncate(arguments, 200) };
    let mut asks: MutexGuard<_> = rt.asks.lock().unwrap();
    asks.insert(ctx.id.clone(), (Wait::Approval(approval.clone()), None));
    set_blocked_approval(rt, &ctx.id, &approval);
    if let Some(tx) = &rt.events {
        let _ = tx.send((ctx.id.clone(), EngineEvent::Status("blocked".into())));
    }
    loop {
        if cancel.load(Ordering::SeqCst)
            || crate::orchestration::runtime::is_paused(&rt.state_dir, &ctx.id) {
            asks.remove(&ctx.id);
            cancel.store(true, Ordering::SeqCst);
            return Approval::Cancelled;
        }
        if let Some(WaitReply::Approval(allow)) = asks.get(&ctx.id).and_then(|(_, d)| d.clone()) {
            asks.remove(&ctx.id);
            return if allow {
                Approval::Proceed
            } else {
                Approval::Result("denied by user".into())
            };
        }
        asks = rt.ask_condvar.wait_timeout(asks, Duration::from_millis(200)).unwrap().0;
    }
}
