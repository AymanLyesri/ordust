use super::truncate;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};

const MAX_SEARCH_MATCHES: usize = 200;
const MAX_GLOB_MATCHES: usize = 500;
const MAX_SEARCH_FILE: u64 = 1_048_576;
const MAX_SEARCH_OUTPUT: usize = 16_384;
const MAX_WALK_DEPTH: usize = 12;
const MAX_WALK_ENTRIES: usize = 4_000;

#[derive(Clone, Copy)]
enum Tok {
    Char(char),
    Question,
    Star,
    GlobStar,
    GlobStarSlash,
}

fn parse_glob(pattern: &str) -> Vec<Tok> {
    let chars: Vec<char> = pattern.chars().collect();
    let mut toks = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '*' && i + 1 < chars.len() && chars[i + 1] == '*' {
            if i + 2 < chars.len() && chars[i + 2] == '/' {
                toks.push(Tok::GlobStarSlash);
                i += 3;
            } else {
                toks.push(Tok::GlobStar);
                i += 2;
            }
        } else if chars[i] == '*' {
            toks.push(Tok::Star);
            i += 1;
        } else if chars[i] == '?' {
            toks.push(Tok::Question);
            i += 1;
        } else {
            toks.push(Tok::Char(chars[i]));
            i += 1;
        }
    }
    toks
}

pub(crate) fn glob_match(pattern: &str, text: &str) -> bool {
    let toks = parse_glob(pattern);
    let s: Vec<char> = text.chars().collect();
    let n = s.len();
    let mut memo = vec![vec![false; n + 1]; toks.len() + 1];
    memo[toks.len()][n] = true;
    for k in (0..toks.len()).rev() {
        for i in (0..=n).rev() {
            memo[k][i] = match toks[k] {
                Tok::Char(c) => i < n && s[i] == c && memo[k + 1][i + 1],
                Tok::Question => i < n && s[i] != '/' && memo[k + 1][i + 1],
                Tok::Star => {
                    let mut ok = false;
                    for j in i..=n {
                        if j > i && s[j - 1] == '/' {
                            break;
                        }
                        if memo[k + 1][j] {
                            ok = true;
                            break;
                        }
                    }
                    ok
                }
                Tok::GlobStar => (i..=n).any(|j| memo[k + 1][j]),
                Tok::GlobStarSlash => memo[k + 1][i] || (i..n).any(|j| s[j] == '/' && memo[k + 1][j + 1]),
            };
        }
    }
    memo[0][0]
}

fn rel_str(path: &Path, root: &Path) -> String {
    path.strip_prefix(root).unwrap_or(path).to_string_lossy().replace('\\', "/")
}

fn walk(root: &Path, dir: &Path, pattern: Option<&str>, out: &mut Vec<(PathBuf, String)>, depth: usize) {
    if depth > MAX_WALK_DEPTH || out.len() >= MAX_WALK_ENTRIES {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        if out.len() >= MAX_WALK_ENTRIES {
            break;
        }
        let name = entry.file_name();
        if name == ".git" || name == "target" {
            continue;
        }
        let path = entry.path();
        let rel = rel_str(&path, root);
        if pattern.map_or(true, |p| glob_match(p, &rel)) {
            out.push((path.clone(), rel));
        }
        if path.is_dir() {
            walk(root, &path, pattern, out, depth + 1);
        }
    }
}

fn search_root(args: &Value, cwd: &Path) -> PathBuf {
    match args["path"].as_str() {
        Some(p) if !p.trim().is_empty() => {
            let p = Path::new(p);
            if p.is_absolute() { p.to_path_buf() } else { cwd.join(p) }
        }
        _ => cwd.to_path_buf(),
    }
}

fn readable_lines(path: &Path) -> Option<String> {
    let raw = fs::read(path).ok()?;
    if raw.len() as u64 > MAX_SEARCH_FILE || raw.iter().take(4096).any(|&b| b == 0) {
        return None;
    }
    String::from_utf8(raw).ok()
}

pub(crate) fn tool_grep(args: &Value, cwd: &Path, cap: usize) -> String {
    let Some(pattern) = args["pattern"].as_str() else { return "error: grep requires pattern".into() };
    if pattern.is_empty() {
        return "error: pattern must not be empty".into();
    }
    let root = search_root(args, cwd);
    if !root.exists() {
        return format!("error: path not found: {}", root.display());
    }
    let glob = args["glob"].as_str().filter(|s| !s.trim().is_empty());
    let mut files: Vec<(PathBuf, String)> = Vec::new();
    if root.is_file() {
        let rel = rel_str(&root, root.parent().unwrap_or(&root));
        if glob.map_or(true, |p| glob_match(p, &rel)) {
            files.push((root.clone(), rel));
        }
    } else {
        walk(&root, &root, glob, &mut files, 0);
    }
    files.sort_by(|a, b| a.1.cmp(&b.1));
    let mut out = String::new();
    let mut count = 0usize;
    let mut truncated = false;
    for (path, rel) in files {
        if !path.is_file() {
            continue;
        }
        let Some(content) = readable_lines(&path) else { continue };
        for (i, line) in content.lines().enumerate() {
            if line.contains(pattern) {
                if count >= MAX_SEARCH_MATCHES {
                    truncated = true;
                    break;
                }
                out.push_str(&format!("{}:{}: {}\n", rel, i + 1, line));
                count += 1;
            }
        }
        if truncated || out.len() > MAX_SEARCH_OUTPUT {
            truncated = true;
            break;
        }
    }
    if truncated {
        out.push_str("... [truncated] ...\n");
    }
    if count == 0 && !truncated {
        return "no matches".into();
    }
    truncate(&out, cap.min(MAX_SEARCH_OUTPUT))
}

pub(crate) fn tool_glob(args: &Value, cwd: &Path, cap: usize) -> String {
    let Some(pattern) = args["pattern"].as_str() else { return "error: glob requires pattern".into() };
    if pattern.is_empty() {
        return "error: pattern must not be empty".into();
    }
    let root = search_root(args, cwd);
    if !root.exists() {
        return format!("error: path not found: {}", root.display());
    }
    let mut found: Vec<(PathBuf, String)> = Vec::new();
    if root.is_file() {
        let rel = rel_str(&root, root.parent().unwrap_or(&root));
        if glob_match(pattern, &rel) {
            found.push((root.clone(), rel));
        }
    } else {
        walk(&root, &root, Some(pattern), &mut found, 0);
    }
    found.sort_by(|a, b| a.1.cmp(&b.1));
    found.dedup_by(|a, b| a.1 == b.1);
    let mut paths: Vec<String> = found.into_iter().take(MAX_GLOB_MATCHES).map(|(_, rel)| rel).collect();
    if paths.is_empty() {
        return "no matches".into();
    }
    if paths.len() == MAX_GLOB_MATCHES {
        paths.push("... [truncated] ...".into());
    }
    truncate(&paths.join("\n"), cap.min(MAX_SEARCH_OUTPUT))
}
