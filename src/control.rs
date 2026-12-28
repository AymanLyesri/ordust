pub mod engine;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const SOCKET_FILE: &str = "control.sock";
pub const INSTANCE_FILE: &str = "instance.json";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct InstanceInfo {
    pub pid: u32,
    pub exe: String,
    pub args: Vec<String>,
    pub socket: String,
    pub started: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ControlRequest {
    pub op: String,
    #[serde(default)]
    pub args: Value,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ControlResponse {
    pub ok: bool,
    #[serde(default)]
    pub data: Value,
    #[serde(default)]
    pub error: String,
}

pub fn socket_path(state_dir: &Path) -> PathBuf {
    state_dir.join(SOCKET_FILE)
}

pub fn instance_path(state_dir: &Path) -> PathBuf {
    state_dir.join(INSTANCE_FILE)
}

pub fn pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    let Ok(raw) = fs::read_to_string(format!("/proc/{}/stat", pid)) else {
        return false;
    };
    let Some(end) = raw.rfind(')') else {
        return false;
    };
    let state = raw[end + 1..].split_whitespace().next().unwrap_or("");
    state != "Z" && state != "X"
}

pub fn instance_info(state_dir: &Path) -> Option<InstanceInfo> {
    let raw = fs::read_to_string(instance_path(state_dir)).ok()?;
    let info: InstanceInfo = serde_json::from_str(&raw).ok()?;
    pid_alive(info.pid).then_some(info)
}

pub fn bind(state_dir: &Path) -> Result<UnixListener, String> {
    if let Some(info) = instance_info(state_dir) {
        return Err(format!(
            "ordust GUI already running for {} (pid {})",
            state_dir.display(),
            info.pid
        ));
    }
    fs::create_dir_all(state_dir)
        .map_err(|e| format!("cannot create state dir {}: {}", state_dir.display(), e))?;
    let path = socket_path(state_dir);
    if path.exists() {
        let _ = fs::remove_file(&path);
    }
    let listener = UnixListener::bind(&path)
        .map_err(|e| format!("cannot bind {}: {}", path.display(), e))?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let info = InstanceInfo {
        pid: std::process::id(),
        exe: std::env::current_exe()
            .map(|p| p.display().to_string())
            .unwrap_or_default(),
        args: std::env::args().collect(),
        socket: path.display().to_string(),
        started: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64,
    };
    let meta = serde_json::to_string_pretty(&info).map_err(|e| e.to_string())?;
    fs::write(instance_path(state_dir), meta)
        .map_err(|e| format!("cannot write instance metadata: {}", e))?;
    Ok(listener)
}

pub fn cleanup(state_dir: &Path) {
    if instance_info(state_dir).is_some_and(|i| i.pid == std::process::id()) {
        let _ = fs::remove_file(instance_path(state_dir));
    }
    let _ = fs::remove_file(socket_path(state_dir));
}

pub fn read_request(stream: &mut UnixStream) -> io::Result<Option<ControlRequest>> {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    if reader.read_line(&mut line)? == 0 {
        return Ok(None);
    }
    let req = serde_json::from_str(&line)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    Ok(Some(req))
}

pub fn encode_response(resp: &ControlResponse) -> io::Result<Vec<u8>> {
    let mut line = serde_json::to_string(resp)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    line.push('\n');
    Ok(line.into_bytes())
}

pub fn write_response_bytes(stream: &mut UnixStream, data: &mut Vec<u8>) -> io::Result<bool> {
    while !data.is_empty() {
        match stream.write(data) {
            Ok(0) => return Err(io::Error::new(io::ErrorKind::WriteZero, "write zero")),
            Ok(n) => { data.drain(..n); }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(false),
            Err(e) => return Err(e),
        }
    }
    Ok(true)
}

pub fn write_response(stream: &mut UnixStream, resp: &ControlResponse) -> io::Result<()> {
    let mut data = encode_response(resp)?;
    if write_response_bytes(stream, &mut data)? {
        Ok(())
    } else {
        Err(io::Error::new(io::ErrorKind::WouldBlock, "control response would block"))
    }
}

pub fn dispatch<F>(req: ControlRequest, handler: &mut F) -> ControlResponse
where
    F: FnMut(&str, &Value) -> Result<Value, String>,
{
    let result = if req.op == "ping" {
        Ok(json!({"pong": true}))
    } else {
        handler(&req.op, &req.args)
    };
    match result {
        Ok(data) => ControlResponse { ok: true, data, error: String::new() },
        Err(error) => ControlResponse { ok: false, data: Value::Null, error },
    }
}

pub fn request(state_dir: &Path, op: &str, args: Value) -> Result<Value, String> {
    let path = instance_info(state_dir)
        .map(|i| PathBuf::from(i.socket))
        .unwrap_or_else(|| socket_path(state_dir));
    let mut stream = UnixStream::connect(&path).map_err(|e| {
        format!(
            "requires a running ordust GUI for {} (start `ordust` first): {}",
            state_dir.display(),
            e
        )
    })?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let line = serde_json::to_string(&ControlRequest { op: op.into(), args })
        .map_err(|e| format!("serialize request: {}", e))?;
    stream
        .write_all(line.as_bytes())
        .and_then(|_| stream.write_all(b"\n"))
        .map_err(|e| format!("cannot send control request: {}", e))?;
    let mut response = String::new();
    BufReader::new(&mut stream)
        .read_line(&mut response)
        .map_err(|e| format!("cannot read control response: {}", e))?;
    let resp: ControlResponse = serde_json::from_str(&response)
        .map_err(|e| format!("invalid control response: {}", e))?;
    if resp.ok {
        Ok(resp.data)
    } else {
        Err(resp.error)
    }
}
