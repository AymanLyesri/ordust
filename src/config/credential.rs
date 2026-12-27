use crate::types::{check_cancelled, Config};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const REFRESH_CLIENT_ID: &str = "opencode-console-cli";
const EXPIRY_MARGIN_MS: u64 = 60_000;
const REFRESH_TIMEOUT_S: u64 = 15;

#[derive(Clone, Debug)]
pub struct Credential {
    pub path: PathBuf,
    pub data: Value,
}

impl Credential {
    pub fn from_file(path: &Path) -> Result<Self, String> {
        let label = path.display().to_string();
        let raw = fs::read_to_string(path)
            .map_err(|e| format!("cannot read credential file {}: {}", label, e))?;
        let data: Value = serde_json::from_str(&raw)
            .map_err(|e| format!("invalid credential file {}: {}", label, e))?;
        let obj = data.as_object()
            .ok_or_else(|| format!("invalid credential file {}: expected a JSON object", label))?;
        for field in ["type", "server", "access", "refresh"] {
            if obj.get(field).and_then(Value::as_str).map(str::is_empty).unwrap_or(true) {
                return Err(format!("invalid credential file {}: missing \"{}\"", label, field));
            }
        }
        if obj.get("type").and_then(Value::as_str) != Some("oauth") {
            return Err(format!("invalid credential file {}: expected \"type\": \"oauth\"", label));
        }
        if obj.get("expires").and_then(Value::as_u64).is_none() {
            return Err(format!("invalid credential file {}: missing numeric \"expires\"", label));
        }
        Ok(Self { path: path.to_path_buf(), data })
    }

    pub fn access(&self) -> &str {
        self.data["access"].as_str().unwrap_or("")
    }

    pub fn refresh(&self) -> &str {
        self.data["refresh"].as_str().unwrap_or("")
    }

    pub fn server(&self) -> &str {
        self.data["server"].as_str().unwrap_or("")
    }

    pub fn expires(&self) -> u64 {
        self.data["expires"].as_u64().unwrap_or(0)
    }

    pub fn org_id(&self) -> Option<&str> {
        self.data["orgID"].as_str().filter(|s| !s.is_empty())
    }

    pub fn apply_refresh(&mut self, response: &Value) -> Result<(), String> {
        let access = response["access_token"].as_str().filter(|s| !s.is_empty())
            .ok_or_else(|| "credential refresh: missing access_token".to_string())?;
        let refresh = response["refresh_token"].as_str().filter(|s| !s.is_empty())
            .ok_or_else(|| "credential refresh: missing refresh_token".to_string())?;
        let expires_in = response["expires_in"].as_u64()
            .ok_or_else(|| "credential refresh: missing expires_in".to_string())?;
        let now_ms = now_ms()?;
        let obj = self.data.as_object_mut()
            .ok_or_else(|| "credential refresh: invalid credential data".to_string())?;
        obj.insert("access".into(), json!(access));
        obj.insert("refresh".into(), json!(refresh));
        obj.insert("expires".into(), json!(now_ms.saturating_add(expires_in.saturating_mul(1000))));
        if let Some(org) = response["org_id"].as_str().filter(|s| !s.is_empty()) {
            obj.insert("orgID".into(), json!(org));
        }
        Ok(())
    }

    pub fn save(&self) -> Result<(), String> {
        let label = self.path.display().to_string();
        let name = self.path.file_name().and_then(|n| n.to_str()).unwrap_or("credential");
        let tmp = self.path.with_file_name(format!(".{}.tmp-{}", name, std::process::id()));
        let raw = serde_json::to_string_pretty(&self.data)
            .map_err(|e| format!("cannot serialize credential file {}: {}", label, e))?;
        let mut file = fs::File::create(&tmp)
            .map_err(|e| format!("cannot write credential file {}: {}", label, e))?;
        file.write_all(raw.as_bytes())
            .and_then(|_| file.write_all(b"\n"))
            .and_then(|_| file.flush())
            .map_err(|e| format!("cannot write credential file {}: {}", label, e))?;
        drop(file);
        fs::rename(&tmp, &self.path).map_err(|e| {
            let _ = fs::remove_file(&tmp);
            format!("cannot update credential file {}: {}", label, e)
        })
    }
}

pub fn expand_tilde(s: &str, home: &Path) -> PathBuf {
    if s == "~" {
        home.to_path_buf()
    } else if let Some(rest) = s.strip_prefix("~/") {
        home.join(rest)
    } else {
        PathBuf::from(s)
    }
}

pub fn auth_headers(config: &Config) -> HashMap<String, String> {
    let mut headers = config.headers.clone();
    let guard = config.credential.lock().unwrap();
    if let Some(cred) = guard.as_ref() {
        if !headers.contains_key("Authorization") {
            headers.insert("Authorization".into(), format!("Bearer {}", cred.access()));
        }
        if !headers.contains_key("x-org-id") {
            if let Some(org) = cred.org_id() {
                headers.insert("x-org-id".into(), org.to_string());
            }
        }
        if !headers.contains_key("x-opencode-session") {
            headers.insert("x-opencode-session".into(), "ordust".into());
        }
    }
    headers
}

pub fn ensure_token(config: &Config, cancel: &AtomicBool) -> Result<(), String> {
    let guard = config.credential.lock().unwrap();
    let Some(cred) = guard.as_ref() else { return Ok(()) };
    let expiring = cred.expires() <= now_ms()?.saturating_add(EXPIRY_MARGIN_MS);
    drop(guard);
    if expiring {
        refresh(config, cancel)
    } else {
        Ok(())
    }
}

pub fn force_refresh(config: &Config, cancel: &AtomicBool) -> Result<(), String> {
    if config.credential.lock().unwrap().is_none() {
        return Ok(());
    }
    refresh(config, cancel)
}

fn refresh(config: &Config, cancel: &AtomicBool) -> Result<(), String> {
    check_cancelled(cancel)?;
    let mut guard = config.credential.lock().unwrap();
    let Some(cred) = guard.as_mut() else { return Ok(()) };
    let url = format!("{}/auth/device/token", cred.server().trim_end_matches('/'));
    let body = json!({
        "grant_type": "refresh_token",
        "refresh_token": cred.refresh(),
        "client_id": REFRESH_CLIENT_ID
    });
    let payload = serde_json::to_string(&body)
        .map_err(|e| format!("credential refresh: cannot serialize request: {}", e))?;
    let response = match ureq::post(&url)
        .set("Content-Type", "application/json")
        .timeout(Duration::from_secs(config.request_timeout_s.min(REFRESH_TIMEOUT_S)))
        .send_string(&payload)
    {
        Ok(response) => response,
        Err(ureq::Error::Status(code, r)) => {
            let mut detail = String::new();
            let _ = r.into_reader().take(4096).read_to_string(&mut detail);
            if detail.contains("invalid_grant") {
                return Err(format!(
                    "credential refresh failed (HTTP {}): invalid_grant — re-login with `npx @opencode/console login`",
                    code
                ));
            }
            return Err(format!("credential refresh failed (HTTP {}): {}", code, detail.trim()));
        }
        Err(ureq::Error::Transport(t)) => {
            return Err(format!("credential refresh request failed: {}", t));
        }
    };
    let mut text = String::new();
    response.into_reader().take(65_536).read_to_string(&mut text)
        .map_err(|e| format!("credential refresh read failed: {}", e))?;
    let value: Value = serde_json::from_str(&text)
        .map_err(|e| format!("invalid credential refresh response: {}", e))?;
    cred.apply_refresh(&value)?;
    cred.save()?;
    Ok(())
}

fn now_ms() -> Result<u64, String> {
    SystemTime::now().duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .map_err(|e| format!("system clock error: {}", e))
}
