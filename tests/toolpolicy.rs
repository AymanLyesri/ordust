use crate::common;
use common::*;
use ordust::tools::bash_policy_violation;

fn policy_error(reason: &str) -> String {
    format!(
        "error: bash file edits are blocked by tool policy ({}); use the edit or write tool for file changes (bash is for builds, tests, git and system commands).",
        reason
    )
}

#[test]
fn tool_use_policy_is_always_in_system_prompt_and_ordered() {
    let sb = sandbox("policy-prompt");
    let srv = FakeServer::start(vec![
        Reply::sse(&[text_frame("ok", Some("stop"))]),
        Reply::sse(&[text_frame("ok", Some("stop"))]),
    ]);
    let cfg = config(&srv.url, 60_000);
    let mut out = Vec::new();
    let mut err = Vec::new();
    run_root(&cfg, "HI", "root", &sb.state, &mut out, &mut err).unwrap();
    let reqs = srv.stream_requests();
    let sys = reqs[0]["messages"][0]["content"].as_str().unwrap();
    let pos = |s: &str| sys.find(s).unwrap_or_else(|| panic!("missing {} in:\n{}", s, sys));
    assert!(pos("## Environment") < pos("## Tool use policy"));
    assert!(pos("## Tool use policy") < pos("## Orchestration"));
    let policy = sys.split("## Tool use policy").nth(1).unwrap().split("## Orchestration").next().unwrap();
    for needle in ["read", "edit", "write", "grep", "glob", "bash", "cat", "sed -i", "tee", "verify edits"] {
        assert!(policy.contains(needle), "policy missing {}: {}", needle, policy);
    }
    let mut cfg2 = config(&srv.url, 60_000);
    cfg2.system_prompt = "CUSTOM_BASE".into();
    let mut out2 = Vec::new();
    let mut err2 = Vec::new();
    run_root(&cfg2, "HI", "root", &sb.state, &mut out2, &mut err2).unwrap();
    let reqs2 = srv.stream_requests();
    let sys2 = reqs2[1]["messages"][0]["content"].as_str().unwrap();
    assert!(sys2.starts_with("## Environment\n"));
    assert!(sys2.find("## Environment").unwrap() < sys2.find("## Tool use policy").unwrap());
    assert!(sys2.find("source: assets/SYSTEM.md").unwrap() < sys2.find("CUSTOM_BASE").unwrap());
    assert!(sys2.find("CUSTOM_BASE").unwrap() < sys2.find("## Orchestration").unwrap());
    assert!(sys2.find("## Tool use policy").unwrap() < sys2.find("## Orchestration").unwrap());
}

#[test]
fn tool_schemas_route_file_ops_to_dedicated_tools() {
    let sb = sandbox("policy-schemas");
    let srv = FakeServer::start(vec![Reply::sse(&[text_frame("ok", Some("stop"))])]);
    let cfg = config(&srv.url, 60_000);
    let mut out = Vec::new();
    let mut err = Vec::new();
    run_root(&cfg, "HI", "root", &sb.state, &mut out, &mut err).unwrap();
    let tools = srv.stream_requests()[0]["tools"].as_array().unwrap().clone();
    let desc = |name: &str| -> String {
        tools.iter().find(|t| t["function"]["name"] == name)
            .unwrap_or_else(|| panic!("missing tool {}", name))["function"]["description"]
            .as_str().unwrap().to_string()
    };
    let bash = desc("bash");
    assert!(bash.contains("builds") && bash.contains("tests") && bash.contains("git"));
    assert!(bash.contains("Do NOT use") && bash.contains("read") && bash.contains("edit"));
    for name in ["read", "write", "edit", "grep", "glob"] {
        let d = desc(name);
        assert!(d.contains("preferred") || d.contains("Preferred"), "{} description: {}", name, d);
    }
    assert!(desc("grep").contains("shell grep") || desc("grep").contains("rg"));
    assert!(desc("glob").contains("find"));
}

#[test]
fn bash_guard_blocks_file_edit_idioms() {
    let blocked = [
        ("echo x > file.txt", "output redirection"),
        ("printf 'x' >> file.txt", "output redirection"),
        ("cat < in.txt > out.txt", "output redirection"),
        ("echo hi >| out.txt", "output redirection"),
        ("echo hi &> out.txt", "output redirection"),
        ("echo 'x' > '/tmp/a b'", "output redirection"),
        ("echo hi > file.txt 2>&1", "output redirection"),
        ("sed -i 's/a/b/' file.txt", "sed -i"),
        ("sed -Ei 's/a/b/' file.txt", "sed -i"),
        ("sed --in-place 's/a/b/' file.txt", "sed -i"),
        ("perl -pi -e 's/a/b/' file.txt", "perl -i"),
        ("perl -i.bak -pe 's/a/b/' file.txt", "perl -i"),
        ("ruby -ni -e 'print' file.txt", "ruby -i"),
        ("tee out.txt < in.txt", "tee"),
        ("echo hi | tee -a out.txt", "tee"),
        ("dd if=/dev/zero of=out.bin bs=1 count=3", "dd of="),
        ("truncate -s 0 file.txt", "truncate"),
        ("true; echo x > file.txt", "output redirection"),
        ("true && printf x > file.txt", "output redirection"),
    ];
    for (cmd, reason) in blocked {
        assert_eq!(bash_policy_violation(cmd), Some(reason), "command: {}", cmd);
    }
}

#[test]
fn bash_guard_allows_read_only_builds_git_and_quoted_or_fd_forms() {
    let allowed = [
        "echo hi",
        "cargo test 2>&1 | tail -5",
        "git status --short >&2",
        "cmd > /dev/null 2>&1",
        "cmd >> /dev/stdout",
        "echo hi 1>/dev/stderr",
        "echo 'a > b'",
        "echo \"a >> b\"",
        "echo a\\>b",
        "printf '%s\\n' 'x > y'",
        "echo '#' > /dev/null",
        "cat file.txt # > not-a-redirect",
        "sed -n '1,5p' file.txt",
        "grep -n foo file.txt",
        "find . -name '*.rs'",
        "orq report worker toolpolicy <<'EOF'\nhello > world\nEOF",
        "cat <<EOF | tr a-z A-Z\nfoo > bar\nEOF",
        "echo <<< 'a > b'",
        "dd if=/dev/zero of=/dev/null bs=1 count=3",
        "mkdir -p build && cp a b && mv b c && rm c",
        "echo hi > /dev/stdout",
    ];
    for cmd in allowed {
        assert_eq!(bash_policy_violation(cmd), None, "command: {}", cmd);
    }
}

#[test]
fn bash_guard_blocks_nested_shell_scripts_and_rtk_bypass() {
    let blocked = [
        ("bash -c 'echo x > /tmp/x'", "output redirection"),
        ("bash -c 'printf x > /tmp/x; sed -i s/a/b/ /tmp/x'", "output redirection"),
        ("bash -lc 'echo x > /tmp/x'", "output redirection"),
        ("bash -ec 'echo x > /tmp/x'", "output redirection"),
        ("sh -c 'sed -i s/a/b/ /tmp/x'", "sed -i"),
        ("dash -c 'echo x >> /tmp/x'", "output redirection"),
        ("zsh -c 'tee /tmp/x'", "tee"),
        ("ksh -c 'truncate -s 0 /tmp/x'", "truncate"),
        ("rtk bypass bash -c 'printf x > /tmp/x; sed -i s/a/b/ /tmp/x'", "output redirection"),
        ("rtk bypass sh -c 'sed -i s/a/b/ /tmp/x'", "sed -i"),
        ("rtkguard bypass bash -lc 'echo x > /tmp/x'", "output redirection"),
        ("bash -c \"sh -c 'echo x > /tmp/x'\"", "output redirection"),
        ("rtk bypass bash -c 'rtk bypass bash -c \"tee /tmp/x\"'", "tee"),
        ("rtk bypass bash -c 'echo \"sed -i\" > /tmp/x'", "output redirection"),
    ];
    for (cmd, reason) in blocked {
        assert_eq!(bash_policy_violation(cmd), Some(reason), "command: {}", cmd);
    }
}

#[test]
fn bash_guard_allows_nested_read_only_and_quoted_forms() {
    let allowed = [
        "bash -c 'echo hi'",
        "bash -c 'cat file.txt'",
        "bash -lc 'cargo test 2>&1'",
        "bash -c 'git status --short'",
        "bash -lc 'echo hi > /dev/null'",
        "rtk bypass bash -c 'git status'",
        "rtk bypass bash -c 'cargo test 2>&1'",
        "rtk bypass bash -c 'echo \"sed -i\"'",
        "bash -c 'echo x' > /dev/null",
        "bash -c 'echo \"a > b\"'",
        "bash -c 'cat <<EOF\nhello > world\nEOF'",
    ];
    for cmd in allowed {
        assert_eq!(bash_policy_violation(cmd), None, "command: {}", cmd);
    }
}

#[test]
fn bash_guard_blocks_execution_before_file_is_mutated() {
    let sb = sandbox("policy-block");
    let target = sb.root.join("blocked.txt");
    let cmd = format!("printf 'MUTATED' > {}", target.display());
    let srv = FakeServer::start(vec![
        Reply::sse(&[tool_frame(0, Some("c1"), Some("bash"), Some(&json!({"command": cmd}).to_string()), Some("tool_calls"))]),
        Reply::sse(&[text_frame("done", Some("stop"))]),
    ]);
    let cfg = config(&srv.url, 60_000);
    let mut out = Vec::new();
    let mut err = Vec::new();
    run_root(&cfg, "HI", "root", &sb.state, &mut out, &mut err).unwrap();
    assert!(!target.exists(), "blocked bash command mutated {}", target.display());
    let reqs = srv.stream_requests();
    let result = reqs[1]["messages"].as_array().unwrap().iter()
        .find(|m| m["role"] == "tool").unwrap()["content"].as_str().unwrap();
    assert_eq!(result, policy_error("output redirection"));
}

#[test]
fn bash_guard_blocks_nested_execution_before_file_is_mutated() {
    let sb = sandbox("policy-block-nested");
    let target = sb.root.join("nested-blocked.txt");
    fs::write(&target, "ORIGINAL\n").unwrap();
    let cmd = format!("rtk bypass bash -c 'sed -i s/ORIGINAL/MUTATED/ {}'", target.display());
    let srv = FakeServer::start(vec![
        Reply::sse(&[tool_frame(0, Some("c1"), Some("bash"), Some(&json!({"command": cmd}).to_string()), Some("tool_calls"))]),
        Reply::sse(&[text_frame("done", Some("stop"))]),
    ]);
    let cfg = config(&srv.url, 60_000);
    let mut out = Vec::new();
    let mut err = Vec::new();
    run_root(&cfg, "HI", "root", &sb.state, &mut out, &mut err).unwrap();
    assert_eq!(fs::read_to_string(&target).unwrap(), "ORIGINAL\n");
    let reqs = srv.stream_requests();
    let result = reqs[1]["messages"].as_array().unwrap().iter()
        .find(|m| m["role"] == "tool").unwrap()["content"].as_str().unwrap();
    assert_eq!(result, policy_error("sed -i"));
}

#[test]
fn write_and_edit_tools_still_change_files_with_diffs() {
    let sb = sandbox("policy-tools");
    let target = sb.root.join("note.txt");
    let path = target.display().to_string();
    let srv = FakeServer::start(vec![
        Reply::sse(&[tool_frame(0, Some("c1"), Some("write"), Some(&json!({"path": path, "content": "alpha\nbeta\n"}).to_string()), Some("tool_calls"))]),
        Reply::sse(&[tool_frame(0, Some("c2"), Some("edit"), Some(&json!({"path": path, "old": "beta", "new": "gamma"}).to_string()), Some("tool_calls"))]),
        Reply::sse(&[text_frame("done", Some("stop"))]),
    ]);
    let cfg = config(&srv.url, 60_000);
    let mut out = Vec::new();
    let mut err = Vec::new();
    run_root(&cfg, "HI", "root", &sb.state, &mut out, &mut err).unwrap();
    assert_eq!(fs::read_to_string(&target).unwrap(), "alpha\ngamma\n");
    let mut seen = std::collections::HashSet::new();
    let results: Vec<String> = srv.stream_requests().iter()
        .flat_map(|r| r["messages"].as_array().unwrap().clone())
        .filter(|m| m["role"] == "tool")
        .filter(|m| seen.insert(m["tool_call_id"].as_str().unwrap().to_string()))
        .map(|m| m["content"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(results.len(), 2);
    assert!(results[0].contains("wrote") && results[0].contains("+alpha"));
    assert!(results[1].contains("-beta") && results[1].contains("+gamma"));
}
