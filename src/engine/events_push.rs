use crate::control::{self, ControlRequest};
use crate::types::{EngineEvent, EventSink, Phase};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc};
use std::thread;

const QUEUE_CAP: usize = 256;

pub const EVENT_OP: &str = "event";

fn droppable(event: &EngineEvent) -> bool {
    matches!(
        event,
        EngineEvent::Phase(Phase::Sending | Phase::Sent | Phase::Thinking | Phase::Replying | Phase::Executing)
    )
}

pub struct EventPushSink<'a, S: EventSink + ?Sized> {
    inner: &'a mut S,
    tx: Option<mpsc::SyncSender<EngineEvent>>,
    pending: Option<Arc<AtomicUsize>>,
}

impl<'a, S: EventSink + ?Sized> EventPushSink<'a, S> {
    pub fn new(inner: &'a mut S, state_dir: &Path, agent_id: &str) -> Self {
        let (tx, pending) = match control::instance_info(state_dir) {
            Some(_) => {
                let (tx, rx) = mpsc::sync_channel::<EngineEvent>(QUEUE_CAP);
                let pending = Arc::new(AtomicUsize::new(0));
                let socket = control::socket_path(state_dir);
                let agent = agent_id.to_string();
                let counter = Arc::clone(&pending);
                thread::spawn(move || writer_loop(socket, agent, rx, counter));
                (Some(tx), Some(pending))
            }
            None => (None, None),
        };
        Self { inner, tx, pending }
    }
}

impl<S: EventSink + ?Sized> EventSink for EventPushSink<'_, S> {
    fn emit(&mut self, event: EngineEvent) {
        if let (Some(mirror), Some(pending)) = (self.tx.as_ref(), self.pending.as_ref()) {
            let full = pending.load(Ordering::Relaxed) >= QUEUE_CAP;
            if !(full && droppable(&event)) && mirror.try_send(event.clone()).is_ok() {
                pending.fetch_add(1, Ordering::Relaxed);
            }
        }
        self.inner.emit(event);
    }
}

fn writer_loop(socket: PathBuf, agent: String, rx: mpsc::Receiver<EngineEvent>, pending: Arc<AtomicUsize>) {
    let mut stream = None;
    while let Ok(event) = rx.recv() {
        pending.fetch_sub(1, Ordering::Relaxed);
        let mut queue: VecDeque<EngineEvent> = VecDeque::from([event]);
        while let Ok(follow) = rx.try_recv() {
            pending.fetch_sub(1, Ordering::Relaxed);
            queue.push_back(follow);
        }
        while let Some(event) = queue.pop_front() {
            if stream.is_none() {
                stream = connect(&socket);
            }
            let result = stream.as_mut()
                .ok_or(())
                .and_then(|conn| send_event(conn, &agent, &event, &mut queue));
            if result.is_err() {
                stream = None;
                if queue.is_empty() {
                    break;
                }
            }
        }
    }
}

fn connect(socket: &Path) -> Option<UnixStream> {
    UnixStream::connect(socket).ok()
}

fn send_event(
    conn: &mut UnixStream,
    agent: &str,
    event: &EngineEvent,
    queue: &mut VecDeque<EngineEvent>,
) -> Result<(), ()> {
    let req = ControlRequest {
        op: EVENT_OP.into(),
        args: json!({"agent": agent, "event": event}),
    };
    let mut data = serde_json::to_vec(&req).map_err(|_| ())?;
    data.push(b'\n');
    let mut written = 0usize;
    while written < data.len() {
        match conn.write(&data[written..]) {
            Ok(0) => return Err(()),
            Ok(n) => written += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return Err(()),
        }
    }
    let mut response = String::new();
    let mut reader = BufReader::new(&mut *conn);
    match reader.read_line(&mut response) {
        Ok(0) => return Err(()),
        Ok(_) => {}
        Err(_) => return Err(()),
    }
    let resp: control::ControlResponse = serde_json::from_str(&response).map_err(|_| ())?;
    if !resp.ok {
        return Err(());
    }
    coalesce(queue);
    Ok(())
}

fn coalesce(queue: &mut VecDeque<EngineEvent>) {
    let mut out: VecDeque<EngineEvent> = VecDeque::new();
    for event in queue.drain(..) {
        match (&event, out.back_mut()) {
            (EngineEvent::ThinkingDelta(a), Some(EngineEvent::ThinkingDelta(b))) => b.push_str(a),
            (EngineEvent::TextDelta(a), Some(EngineEvent::TextDelta(b))) => b.push_str(a),
            (EngineEvent::ToolOutput { name: a, chunk: ca }, Some(EngineEvent::ToolOutput { name: b, chunk: cb })) if a == b => cb.push_str(ca),
            (EngineEvent::Phase(a), Some(EngineEvent::Phase(b))) if a == b => {}
            _ => out.push_back(event),
        }
    }
    std::mem::swap(queue, &mut out);
}

pub fn parse_event_args(args: &Value) -> Option<(String, EngineEvent)> {
    let agent = args.get("agent")?.as_str()?.to_string();
    if agent.is_empty() {
        return None;
    }
    let event: EngineEvent = serde_json::from_value(args.get("event")?.clone()).ok()?;
    Some((agent, event))
}
