use crate::common::sandbox;
use std::process::Command;

#[test]
fn ordo_binary_help_lists_only_agent_commands() {
    let bin = env!("CARGO_BIN_EXE_ordo");
    let out = Command::new(bin).arg("--help").output().unwrap();
    assert!(out.status.success());
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("agent <actor-ref> spawn") && text.contains("agent list"));
    assert!(!text.contains("verify") && !text.contains("land") && !text.contains("brief"));
    let sb = sandbox("ordo-bin-empty");
    let list = Command::new(bin).args(["--state-dir", &sb.state.display().to_string(), "agent", "list", "--json"]).output().unwrap();
    assert!(list.status.success());
    assert_eq!(String::from_utf8_lossy(&list.stdout).trim(), "[]");
}
