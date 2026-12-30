use serde_json::{json, Value};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

fn scratch(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ordust-backtest-{}-{}", tag, std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_ordust")
}

fn cli(args: &[&str], envs: &[(&str, &str)]) -> (i32, String, String) {
    let mut cmd = Command::new(bin());
    cmd.args(args).env_remove("OPENAI_API_KEY").env("ORDUST_CONFIG", "/tmp/ordust-backtest-no-config.json");
    for (k, v) in envs {
        cmd.env(k, v);
    }
    let out = cmd.output().unwrap();
    (out.status.code().unwrap_or(-1), String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned())
}

fn write_exec(path: &Path, body: &str) {
    fs::write(path, body).unwrap();
    let mut perm = fs::metadata(path).unwrap().permissions();
    perm.set_mode(0o755);
    fs::set_permissions(path, perm).unwrap();
}

fn write_task(dir: &Path, name: &str, objective: Option<&str>) -> PathBuf {
    let path = dir.join(name);
    let body = match objective {
        Some(cmd) => format!("Task text for {name}.\n\n## Objective\n\n```sh\n{cmd}\n```\n"),
        None => format!("Task text for {name}.\n"),
    };
    fs::write(&path, body).unwrap();
    path
}

#[test]
fn bundled_task_and_objective() {
    let (name, text, objective) = ordust::backtest::load_task(None).unwrap();
    assert!(name.ends_with("assets/benchmark/page.md"));
    assert!(text.contains("Deliver `index.html`, `styles.css`, `app.js`"));
    assert!(!text.contains("four independent"));
    let objective = objective.expect("bundled objective");
    assert!(objective.contains("node --check app.js"));
    assert!(objective.contains("! grep -Eq"));
    assert!(objective.contains("@media"));
    let cmd = ordust::backtest::objective_cmd("/tmp/plain", Some(&objective));
    assert!(cmd.contains("ORQ_BENCH_OBJECTIVE_EOF"));
    assert!(cmd.contains("eval \"$line\""));
    let fallback = ordust::backtest::objective_cmd("/tmp/plain", None);
    assert!(fallback.contains("test -s index.html"));
}

#[test]
fn multitask_bundled_task_and_objective() {
    let text = include_str!("../../assets/benchmark/multitask-pages.md");
    assert!(text.contains("four independent, self-contained websites"));
    let objective = ordust::backtest::task::objective_block(text).unwrap().expect("multitask objective");
    assert!(objective.contains("node --check notes/notes.js"));
    assert!(objective.contains("pulse/status.js"));
    let cmd = ordust::backtest::objective_cmd("/tmp/plain", Some(&objective));
    assert!(cmd.contains("ORQ_BENCH_OBJECTIVE_EOF"));
}

#[test]
fn task_validation_errors() {
    let dir = scratch("task-errors");
    assert!(ordust::backtest::load_task(Some(dir.join("missing.md").to_str().unwrap())).is_err());
    assert!(ordust::backtest::load_task(Some(dir.to_str().unwrap())).is_err());
    let empty = write_task(&dir, "empty.md", None);
    fs::write(&empty, "   \n").unwrap();
    assert!(ordust::backtest::load_task(Some(empty.to_str().unwrap())).is_err());
    let no_fence = write_task(&dir, "nofence.md", None);
    fs::write(&no_fence, "Body\n\n## Objective\n\necho ok\n").unwrap();
    let err = ordust::backtest::load_task(Some(no_fence.to_str().unwrap())).unwrap_err();
    assert!(err.contains("fenced"));
    let empty_fence = write_task(&dir, "emptyfence.md", None);
    fs::write(&empty_fence, "Body\n\n## Objective\n\n```sh\n\n```\n").unwrap();
    assert!(ordust::backtest::load_task(Some(empty_fence.to_str().unwrap())).unwrap_err().contains("empty"));
}

#[test]
fn dry_run_prints_both_arms_without_files() {
    let dir = scratch("dry-run");
    let task = write_task(&dir, "task.md", Some("test -s ok.txt"));
    let untouched = dir.join("never-created");
    let (code, out, err) = cli(&["backtest", task.to_str().unwrap(), "--dry-run", "--json",
        "--scratch", untouched.to_str().unwrap()], &[]);
    assert_eq!(code, 0, "stderr={err}");
    assert!(!untouched.exists());
    let parsed: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(parsed["dry_run"], true);
    let plain = &parsed["plain"];
    let ordust = &parsed["ordust"];
    assert!(plain["argv"].as_array().unwrap().iter().any(|v| v == "--no-extensions"));
    assert!(plain["argv"].as_array().unwrap().iter().any(|v| v == "--no-skills"));
    assert!(plain["objective_cmd"].as_str().unwrap().contains("test -s ok.txt"));
    assert!(ordust["argv"].as_array().unwrap().iter().any(|v| v == "angel-bench"));
    assert!(parsed["prompt"].as_str().unwrap().contains("Task text"));
    assert!(parsed["ordust_prompt"].as_str().unwrap().contains("Follow the orchestration procedure (ORCHESTRATION.md is already loaded)"));
    let (code, human, _) = cli(&["--state-dir", "/tmp/ordust-backtest-state", "backtest",
        "--dry-run", task.to_str().unwrap(), "--state-dir", "/tmp/ordust-backtest-state"], &[]);
    assert_eq!(code, 0);
    assert!(human.contains("plain arm plan:") && human.contains("ordust arm plan:"));
}

#[test]
fn objective_runner_pass_fail_timeout() {
    let dir = scratch("objective-runner");
    fs::write(dir.join("ok.txt"), "hi").unwrap();
    let (exit, _, timed_out) = ordust::backtest::run_objective("test -s ok.txt", dir.to_str().unwrap(), 5);
    assert_eq!(exit, Some(0));
    assert!(!timed_out);
    let (exit, _, timed_out) = ordust::backtest::run_objective("test -s missing.txt", dir.to_str().unwrap(), 5);
    assert_ne!(exit, Some(0));
    assert!(!timed_out);
    let (exit, output, timed_out) = ordust::backtest::run_objective("sleep 3", dir.to_str().unwrap(), 1);
    assert_eq!(exit, None);
    assert!(timed_out);
    assert!(output.contains("timed out"));
}

fn price_fixture(dir: &Path) -> PathBuf {
    let prices = dir.join("prices");
    fs::create_dir_all(&prices).unwrap();
    fs::write(prices.join("opencode-go.json"), json!({
        "chat": {
            "deepseek-v4.1-flash": {"id": "deepseek-v4.1-flash", "provider": "opencode-go",
                "cost": {"input": 1.0, "output": 2.0, "cacheRead": 0.5, "cacheWrite": 0.0}},
            "hy4-flash": {"id": "hy4-flash", "provider": "opencode-go",
                "cost": {"input": 0.07, "output": 0.281, "cacheRead": 0.003, "cacheWrite": 0.0}}
        }
    }).to_string()).unwrap();
    prices
}

fn empty_price_fixture(dir: &Path) -> PathBuf {
    let prices = dir.join("empty-prices");
    fs::create_dir_all(&prices).unwrap();
    prices
}

#[test]
fn metrics_plain_fixture() {
    let dir = scratch("plain-metrics");
    let sessions = dir.join("sessions");
    fs::create_dir_all(&sessions).unwrap();
    let line1 = json!({"type":"session_info","timestamp":"2025-01-01T00:00:00Z","name":"bench-plain"});
    let line2 = json!({"type":"message","timestamp":"2025-01-01T00:00:02Z","message":{
        "role":"assistant","provider":"opencode-go","model":"deepseek-v4.1-flash",
        "usage":{"input":100,"cacheRead":40,"cacheWrite":10,"output":20,"reasoning":5,"totalTokens":175}}});
    let line3 = json!({"type":"message","timestamp":"2025-01-01T00:00:05Z","message":{
        "role":"assistant","provider":"opencode-go","model":"deepseek-v4.1-flash",
        "usage":{"input":50,"cacheRead":60,"cacheWrite":0,"output":10,"reasoning":3,"totalTokens":123}}});
    fs::write(sessions.join("bench-plain.jsonl"), format!("{line1}\nnot json\n{line2}\n{line3}\n")).unwrap();
    let prices = price_fixture(&dir);
    let rows = ordust::backtest::collect_plain_sessions(&sessions, Some(&prices));
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].name, "bench-plain");
    assert_eq!(rows[0].turns, 2);
    assert_eq!(rows[0].usage.input, 150);
    assert_eq!(rows[0].usage.cache_read, 100);
    assert_eq!(rows[0].usage.output, 30);
    assert_eq!(rows[0].usage.reasoning, Some(8));
    assert_eq!(rows[0].usage.prompt(), 250);
    assert!((rows[0].hit_rate - 0.4).abs() < 1e-6);
    assert!((rows[0].cost.total - (150.0 * 1.0 + 30.0 * 2.0 + 100.0 * 0.5 + 10.0 * 0.0) / 1e6).abs() < 1e-9);
    assert_eq!(rows[0].wall_s, 5.0);
    let fallback = ordust::backtest::collect_plain_sessions(&sessions, None);
    assert_eq!(fallback.len(), 1);
}

#[test]
fn metrics_ordust_fixture() {
    let dir = scratch("ordust-metrics");
    let state = dir.join("state");
    fs::create_dir_all(state.join("sessions")).unwrap();
    let now_ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64;
    let created = now_ms - 6000;
    fs::write(state.join("state.json"), json!({
        "agents": [{"id":"a1","name":"angel-bench","parent_id":null,"workspace":"w1","cwd":"/tmp/x",
            "status":"done","session_file":"a1.jsonl","created":created,
            "prompt_tokens":240,"completion_tokens":35,"cached_tokens":80,"reported_cost":0.0015,
            "profile":"angel","model":"opencode-go/deepseek-v4.1-flash"}]
    }).to_string()).unwrap();
    let partial = json!([{"role":"user","content":"hi"}]);
    let final_snap = json!([
        {"role":"user","content":"hi"},
        {"role":"assistant","content":"a"},
        {"role":"assistant","content":"b"}
    ]);
    fs::write(state.join("sessions/a1.jsonl"), format!("{partial}\n{final_snap}\n")).unwrap();
    let prices = empty_price_fixture(&dir);
    let rows = ordust::backtest::collect_ordust_sessions(&state, Some(&prices), None);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].name, "angel-bench");
    assert_eq!(rows[0].role, "angel");
    assert_eq!(rows[0].turns, 2);
    assert_eq!(rows[0].usage.prompt(), 240);
    assert_eq!(rows[0].usage.cache_read, 80);
    assert_eq!(rows[0].usage.output, 35);
    assert_eq!(rows[0].usage.reasoning, None);
    assert!((rows[0].cost.total - 0.0015).abs() < 1e-9);
    assert!(rows[0].wall_s >= 5.0 && rows[0].wall_s < 10.0);
    let agg = ordust::backtest::aggregate(&rows);
    assert!(!agg.reasoning_available);
    assert_eq!(agg.turns, 2);
    assert!((agg.hit_rate - 80.0 / 240.0).abs() < 1e-6);
}

#[test]
fn metrics_ordust_resolves_profile_models_and_prefers_price() {
    let dir = scratch("ordust-profile-models");
    let state = dir.join("state");
    fs::create_dir_all(state.join("sessions")).unwrap();
    let now_ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64;
    let created = now_ms - 2000;
    fs::write(state.join("state.json"), json!({
        "agents": [
            {"id":"a1","name":"angel-bench","parent_id":null,"workspace":"w1","cwd":"/tmp/x",
             "status":"done","session_file":"a1.jsonl","created":created,
             "prompt_tokens":240,"completion_tokens":35,"cached_tokens":80,"reported_cost":0.0015,
             "profile":"angel","model":null},
            {"id":"a2","name":"worker-landing","parent_id":null,"workspace":"w1","cwd":"/tmp/x",
             "status":"done","session_file":"a2.jsonl","created":created,
             "prompt_tokens":240,"completion_tokens":35,"cached_tokens":80,"reported_cost":0.0015,
             "profile":"worker","model":null}
        ]
    }).to_string()).unwrap();
    fs::write(state.join("sessions/a1.jsonl"), "[[\"hi\"]]\n").unwrap();
    fs::write(state.join("sessions/a2.jsonl"), "[[\"hi\"]]\n").unwrap();
    let prices = price_fixture(&dir);
    let rows = ordust::backtest::collect_ordust_sessions(&state, Some(&prices),
        Some("opencode-go/deepseek-v4.1-flash"));
    assert_eq!(rows.len(), 2);
    assert!(rows[0].models.contains_key("opencode-go/deepseek-v4.1-flash"));
    assert!(rows[1].models.contains_key("opencode-go/hy4-flash"));
    let angel_expected = (160.0 * 1.0 + 35.0 * 2.0 + 80.0 * 0.5) / 1e6;
    let worker_expected = (160.0 * 0.07 + 35.0 * 0.281 + 80.0 * 0.003) / 1e6;
    assert!((rows[0].cost.total - angel_expected).abs() < 1e-9);
    assert!((rows[1].cost.total - worker_expected).abs() < 1e-9);
    assert_ne!(rows[0].cost.total, rows[1].cost.total);
}

#[test]
fn metrics_plain_prefers_price_over_reported_cost() {
    let dir = scratch("plain-price-precedence");
    let sessions = dir.join("sessions");
    fs::create_dir_all(&sessions).unwrap();
    let line = json!({"type":"message","timestamp":"2025-01-01T00:00:02Z","message":{
        "role":"assistant","provider":"opencode-go","model":"hy4-flash",
        "cost":{"total":0.5},
        "usage":{"input":100,"cacheRead":40,"cacheWrite":10,"output":20,"totalTokens":170}}});
    fs::write(sessions.join("bench-plain.jsonl"), format!("{line}\n")).unwrap();
    let prices = price_fixture(&dir);
    let rows = ordust::backtest::collect_plain_sessions(&sessions, Some(&prices));
    let expected = (100.0 * 0.07 + 20.0 * 0.281 + 40.0 * 0.003) / 1e6;
    assert!((rows[0].cost.total - expected).abs() < 1e-9);
}

#[test]
fn metrics_ordust_price_fallback() {
    let dir = scratch("ordust-price-fallback");
    let state = dir.join("state");
    fs::create_dir_all(state.join("sessions")).unwrap();
    let now_ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64;
    fs::write(state.join("state.json"), json!({
        "agents": [{"id":"a1","name":"angel-bench","parent_id":null,"workspace":"w1","cwd":"/tmp/x",
            "status":"done","session_file":"a1.jsonl","created":now_ms - 2000,
            "prompt_tokens":240,"completion_tokens":35,"cached_tokens":80,"reported_cost":0.0,
            "profile":"angel","model":null}]
    }).to_string()).unwrap();
    fs::write(state.join("sessions/a1.jsonl"), "[[\"hi\"]]\n").unwrap();
    let prices = price_fixture(&dir);
    let rows = ordust::backtest::collect_ordust_sessions(&state, Some(&prices), Some("opencode-go/deepseek-v4.1-flash"));
    assert_eq!(rows.len(), 1);
    assert!(rows[0].models.contains_key("opencode-go/deepseek-v4.1-flash"));
    assert!(rows[0].models["opencode-go/deepseek-v4.1-flash"].price.is_some());
    let expected = (160.0 * 1.0 + 35.0 * 2.0 + 80.0 * 0.5) / 1e6;
    assert!((rows[0].cost.total - expected).abs() < 1e-9);
    let no_prices = ordust::backtest::collect_ordust_sessions(&state, Some(&empty_price_fixture(&dir)), None);
    assert_eq!(no_prices[0].cost.total, 0.0);
}

fn fake_pi_script(path: &Path, pass: bool) {
    let body = if pass {
        r#"#!/bin/bash
sess=""
prev=""
for a in "$@"; do
  if [ "$prev" = "--session-dir" ]; then sess="$a"; fi
  prev="$a"
done
mkdir -p "$sess"
cat > "$sess/bench-plain.jsonl" <<'EOF'
{"type":"session_info","timestamp":"2025-01-01T00:00:00Z","name":"bench-plain"}
{"type":"message","timestamp":"2025-01-01T00:00:04Z","message":{"role":"assistant","provider":"opencode-go","model":"deepseek-v4.1-flash","usage":{"input":100,"cacheRead":20,"cacheWrite":0,"output":15,"reasoning":2,"totalTokens":137,"cost":{"total":0.0002}},"content":"done"}}
EOF
echo pass > ok.txt
"#
    } else {
        "#!/bin/bash\necho nothing\n"
    };
    write_exec(path, body);
}

fn fake_ordust_script(path: &Path, pass: bool, leftover: bool) {
    let body = format!(r#"#!/bin/bash
state=""
prev=""
for a in "$@"; do
  if [ "$prev" = "--state-dir" ]; then state="$a"; fi
  prev="$a"
done
cat > /dev/null
mkdir -p "$state/sessions"
created=$(( $(date +%s) * 1000 - 4000 ))
cat > "$state/state.json" <<EOF
{{"agents":[{{"id":"a1","name":"angel-bench","parent_id":null,"workspace":"w1","cwd":"$PWD","status":"done","session_file":"a1.jsonl","created":$created,"prompt_tokens":180,"completion_tokens":25,"cached_tokens":60,"reported_cost":0.0009,"profile":"angel","model":"opencode-go/deepseek-v4.1-flash"}}]}}
EOF
cat > "$state/sessions/a1.jsonl" <<'EOF'
[{{"role":"user","content":"hi"}},{{"role":"assistant","content":"done"}}]
EOF
{spawn}
{ok}
"#,
        spawn = if leftover { "ORDUST_STATE_DIR=\"$state\" bash -c 'sleep 20; true' --state-dir \"$state\" < /dev/null > /dev/null 2>&1 &" } else { "" },
        ok = if pass { "echo pass > ok.txt" } else { "echo nothing" });
    write_exec(path, &body);
}

fn leftover_pids(state: &str) -> Vec<u32> {
    let mut out = Vec::new();
    if let Ok(entries) = fs::read_dir("/proc") {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !name.chars().all(|c| c.is_ascii_digit()) { continue; }
            let cmdline = match fs::read(entry.path().join("cmdline")) { Ok(b) => b, Err(_) => continue };
            let args: Vec<String> = cmdline.split(|b| *b == 0)
                .filter(|s| !s.is_empty()).map(|s| String::from_utf8_lossy(s).into_owned()).collect();
            for pair in args.windows(2) {
                if pair[0] == "--state-dir" && pair[1] == state { out.push(name.parse().unwrap()); break; }
            }
        }
    }
    out
}

#[test]
fn full_two_arms_with_fake_bins() {
    let dir = scratch("full");
    let task = write_task(&dir, "task.md", Some("test -s ok.txt"));
    let prices = price_fixture(&dir);
    let pi = dir.join("fake-pi.sh");
    let ordust = dir.join("fake-ordust.sh");
    fake_pi_script(&pi, true);
    fake_ordust_script(&ordust, true, true);
    let scratch = dir.join("bench");
    let pi_s = pi.to_str().unwrap();
    let ordust_s = ordust.to_str().unwrap();
    let (code, out, err) = cli(&["backtest", task.to_str().unwrap(), "--scratch", scratch.to_str().unwrap(),
        "--json", "--pi-bin", pi_s, "--ordust-bin", ordust_s, "--timeout", "20"],
        &[("ORDUST_BACKTEST_PRICE_DIR", prices.to_str().unwrap())]);
    assert_eq!(code, 0, "stderr={err} stdout={out}");
    let parsed: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(parsed["plain"]["status"], "pass");
    assert_eq!(parsed["ordust"]["status"], "pass");
    assert_eq!(parsed["plain"]["objective_pass"], true);
    assert_eq!(parsed["ordust"]["objective_pass"], true);
    assert_eq!(parsed["plain"]["aggregate"]["turns"], 1);
    assert_eq!(parsed["ordust"]["aggregate"]["turns"], 1);
    assert_eq!(parsed["ordust"]["aggregate"]["reasoning_available"], false);
    assert!(parsed["ratios"]["cost"].is_number());
    assert!(scratch.join("plain/ok.txt").exists());
    assert!(scratch.join("ordust/ok.txt").exists());
    assert!(scratch.join("plain.log").is_file());
    assert!(scratch.join("ordust.log").is_file());
    assert!(leftover_pids(scratch.join("ordust-state").to_str().unwrap()).is_empty());
    let (code, human, err) = cli(&["backtest", task.to_str().unwrap(), "--scratch", scratch.to_str().unwrap(),
        "--pi-bin", pi_s, "--ordust-bin", ordust_s, "--timeout", "20"],
        &[("ORDUST_BACKTEST_PRICE_DIR", prices.to_str().unwrap())]);
    assert_eq!(code, 0, "stderr={err}");
    assert!(human.contains("plain arm usage:") && human.contains("ordust arm usage:"));
    assert!(human.contains("cost ratio:") && human.contains("per-model summary:"));
    assert!(human.contains("reasoning") && human.contains("scratch root kept:"));
}

fn fake_ordust_delegating_script(path: &Path) {
    let body = r#"#!/bin/bash
state=""
prev=""
for a in "$@"; do
  if [ "$prev" = "--state-dir" ]; then state="$a"; fi
  prev="$a"
done
cat > /dev/null
setsid bash -c 'sleep 0.3; setsid env ORDUST_STATE_DIR="$0" bash -c "sleep 1; echo pass > ok.txt" --state-dir "$0" < /dev/null > /dev/null 2>&1 &' "$state" < /dev/null > /dev/null 2>&1 &
"#;
    write_exec(path, body);
}

#[test]
fn ordust_arm_waits_for_delegated_child_after_root_exits() {
    let dir = scratch("delegated-child");
    let task = write_task(&dir, "task.md", Some("test -s ok.txt"));
    let pi = dir.join("fake-pi.sh");
    let ordust = dir.join("fake-ordust.sh");
    fake_pi_script(&pi, false);
    fake_ordust_delegating_script(&ordust);
    let scratch = dir.join("bench");
    let (code, out, err) = cli(&["backtest", task.to_str().unwrap(), "--scratch", scratch.to_str().unwrap(),
        "--json", "--pi-bin", pi.to_str().unwrap(), "--ordust-bin", ordust.to_str().unwrap(), "--timeout", "20"],
        &[]);
    assert_eq!(code, 0, "stderr={err} stdout={out}");
    let parsed: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(parsed["ordust"]["status"], "pass");
    assert_eq!(parsed["ordust"]["objective_pass"], true);
    assert!(scratch.join("ordust/ok.txt").exists());
    assert!(leftover_pids(scratch.join("ordust-state").to_str().unwrap()).is_empty());
}

#[test]
fn both_arms_fail_and_invalid_args() {
    let dir = scratch("fail");
    let task = write_task(&dir, "task.md", Some("test -s ok.txt"));
    let pi = dir.join("fake-pi.sh");
    let ordust = dir.join("fake-ordust.sh");
    fake_pi_script(&pi, false);
    fake_ordust_script(&ordust, false, false);
    let scratch = dir.join("bench");
    let (code, out, _) = cli(&["backtest", task.to_str().unwrap(), "--scratch", scratch.to_str().unwrap(),
        "--json", "--pi-bin", pi.to_str().unwrap(), "--ordust-bin", ordust.to_str().unwrap(), "--timeout", "15"],
        &[]);
    assert_eq!(code, 1);
    let parsed: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(parsed["plain"]["objective_pass"], false);
    assert_eq!(parsed["ordust"]["objective_pass"], false);
    let (code, _, err) = cli(&["backtest", "--timeout", "0"], &[]);
    assert_eq!(code, 2);
    assert!(err.contains("timeout"));
    let (code, _, err) = cli(&["backtest", "--unknown-flag"], &[]);
    assert_eq!(code, 2);
    assert!(err.contains("usage"));
}
