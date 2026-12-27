use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn read(rel: &str) -> String {
    fs::read_to_string(root().join(rel)).unwrap_or_else(|e| panic!("read {}: {}", rel, e))
}

fn desktop_map(text: &str) -> HashMap<String, String> {
    assert!(text.contains("[Desktop Entry]"), "missing [Desktop Entry] section");
    let mut map = HashMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('[') || line.starts_with('#') {
            continue;
        }
        let (key, value) = line.split_once('=').unwrap_or_else(|| panic!("bad desktop line: {}", line));
        assert!(map.insert(key.trim().to_string(), value.trim().to_string()).is_none(), "duplicate key {}", key);
    }
    map
}

#[test]
fn desktop_entry_has_required_freedesktop_keys() {
    let map = desktop_map(&read("packaging/ordust.desktop"));
    assert_eq!(map.get("Type").map(String::as_str), Some("Application"));
    assert_eq!(map.get("Name").map(String::as_str), Some("ordust"));
    assert_eq!(map.get("Exec").map(String::as_str), Some("ordust"));
    assert_eq!(map.get("Icon").map(String::as_str), Some("ordust"));
    assert_eq!(map.get("Terminal").map(String::as_str), Some("false"));
    assert_eq!(map.get("StartupWMClass").map(String::as_str), Some("ordust"));
    let categories = map.get("Categories").expect("missing Categories");
    assert!(categories.split(';').any(|c| c == "Development"), "missing Development category");
    assert!(categories.ends_with(';'), "Categories must end with semicolon");
}

#[test]
fn icon_exists_and_has_valid_svg_root() {
    let svg = read("packaging/ordust.svg");
    let trimmed = svg.trim();
    assert!(trimmed.starts_with("<svg") || trimmed.starts_with("<?xml"), "missing SVG root");
    assert!(trimmed.contains("<svg xmlns=\"http://www.w3.org/2000/svg\""), "missing SVG namespace");
    assert!(trimmed.contains("viewBox="), "missing viewBox");
    assert!(trimmed.ends_with("</svg>"), "missing closing svg tag");
    assert_eq!(svg.matches("<svg").count(), 1);
    assert_eq!(svg.matches("</svg>").count(), 1);
    assert!(!svg.contains("href=\"http") && !svg.contains("xlink:href"), "external assets in icon");
}

#[test]
fn install_script_parses_and_installs_into_scratch_home() {
    let script = root().join("scripts/install-desktop.sh");
    let syntax = Command::new("sh").arg("-n").arg(&script).output().expect("run sh -n");
    assert!(syntax.status.success(), "sh -n failed: {}", String::from_utf8_lossy(&syntax.stderr));
    let body = fs::read_to_string(&script).unwrap();
    assert!(body.contains("mkdir -p"));
    assert!(body.contains("cp "));
    assert!(body.contains("packaging/ordust.desktop"));
    assert!(body.contains("packaging/ordust.svg"));
    assert!(body.contains(".local/share/applications"));
    assert!(body.contains(".local/share/icons/hicolor/scalable/apps"));

    let scratch = PathBuf::from(format!("/tmp/ordust-b8-install-{}", std::process::id()));
    if scratch.exists() {
        fs::remove_dir_all(&scratch).unwrap();
    }
    let output = Command::new("sh")
        .arg(&script)
        .current_dir(root())
        .env("HOME", &scratch)
        .output()
        .expect("run install script");
    assert!(output.status.success(), "install failed: {}", String::from_utf8_lossy(&output.stderr));
    let desktop = scratch.join(".local/share/applications/ordust.desktop");
    let icon = scratch.join(".local/share/icons/hicolor/scalable/apps/ordust.svg");
    assert_eq!(fs::read(&desktop).unwrap(), fs::read(root().join("packaging/ordust.desktop")).unwrap());
    assert_eq!(fs::read(&icon).unwrap(), fs::read(root().join("packaging/ordust.svg")).unwrap());
    fs::remove_dir_all(&scratch).unwrap();
}

#[test]
fn readme_and_agents_document_packaging() {
    let readme = read("README.md");
    let agents = read("AGENTS.md");
    for token in [
        "cargo install --path .",
        "scripts/install-desktop.sh",
        "packaging/ordust.desktop",
        "packaging/ordust.svg",
        "StartupWMClass",
        "hicolor/scalable/apps",
    ] {
        assert!(readme.contains(token), "README missing {}", token);
        assert!(agents.contains(token), "AGENTS missing {}", token);
    }
    assert!(agents.contains("B8"), "AGENTS missing B8 packaging section");
}

#[test]
fn agents_module_map_and_test_list_reference_existing_files() {
    let agents = read("AGENTS.md");
    let mut backticked = agents.split('`').skip(1).step_by(2);
    let mut checked = 0;
    for token in &mut backticked {
        if !token.ends_with(".rs") || token == ".rs" || token.starts_with('*') {
            continue;
        }
        let rel = token.trim_start_matches("src/").trim_start_matches("tests/");
        let src = root().join("src").join(rel);
        let tests = root().join("tests").join(rel);
        assert!(src.exists() || tests.exists(), "AGENTS references missing file {}", token);
        checked += 1;
    }
    assert!(checked >= 80, "AGENTS module/test references unexpectedly sparse: {}", checked);

    fn collect(dir: &Path, out: &mut Vec<String>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                collect(&path, out);
            } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
                out.push(path.file_name().unwrap().to_string_lossy().into_owned());
            }
        }
    }
    let mut files = Vec::new();
    collect(&root().join("src"), &mut files);
    collect(&root().join("tests"), &mut files);
    for name in files {
        assert!(agents.contains(&name), "AGENTS does not mention {}", name);
    }
}
