pub const DIFF_CONTEXT: usize = 3;
pub const DIFF_MAX_HUNKS: usize = 6;
pub const DIFF_MAX_HUNK_LINES: usize = 60;
pub const DIFF_MAX_LINES: usize = 160;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffClass {
    Added,
    Deleted,
    Modified,
    Context,
    Header,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffEntry {
    pub class: DiffClass,
    pub old_no: Option<usize>,
    pub new_no: Option<usize>,
    pub marker: char,
    pub content: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
    Equal,
    Delete,
    Insert,
}

pub fn unified_diff(path: &str, old: &str, new: &str) -> String {
    let a: Vec<&str> = old.lines().collect();
    let b: Vec<&str> = new.lines().collect();
    let mut prefix = 0;
    while prefix < a.len() && prefix < b.len() && a[prefix] == b[prefix] {
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix < a.len() - prefix
        && suffix < b.len() - prefix
        && a[a.len() - 1 - suffix] == b[b.len() - 1 - suffix]
    {
        suffix += 1;
    }
    let mid_a = &a[prefix..a.len() - suffix];
    let mid_b = &b[prefix..b.len() - suffix];
    let mut ops = Vec::with_capacity(prefix + mid_a.len() + mid_b.len() + suffix);
    ops.extend(std::iter::repeat(Op::Equal).take(prefix));
    ops.extend(edit_ops(mid_a, mid_b));
    ops.extend(std::iter::repeat(Op::Equal).take(suffix));
    if !ops.iter().any(|op| *op != Op::Equal) {
        return String::new();
    }
    let mut old_at = Vec::with_capacity(ops.len() + 1);
    let mut new_at = Vec::with_capacity(ops.len() + 1);
    let (mut on, mut nn) = (1usize, 1usize);
    for op in &ops {
        old_at.push(on);
        new_at.push(nn);
        match op {
            Op::Equal => { on += 1; nn += 1; }
            Op::Delete => on += 1,
            Op::Insert => nn += 1,
        }
    }
    old_at.push(on);
    new_at.push(nn);
    let mut changes = Vec::new();
    for (i, op) in ops.iter().enumerate() {
        if *op != Op::Equal {
            changes.push(i);
        }
    }
    let mut hunks: Vec<(usize, usize)> = Vec::new();
    for &change in &changes {
        let start = change.saturating_sub(DIFF_CONTEXT);
        let end = (change + DIFF_CONTEXT * 2 + 1).min(ops.len());
        if let Some(last) = hunks.last_mut() {
            if start <= last.1 {
                last.1 = last.1.max(end);
                continue;
            }
        }
        hunks.push((start, end));
    }
    let mut out = format!("--- a/{}\n+++ b/{}\n", path, path);
    for (idx, (start, end)) in hunks.iter().take(DIFF_MAX_HUNKS).enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        let mut oc = 0usize;
        let mut nc = 0usize;
        for op in &ops[*start..*end] {
            match op {
                Op::Equal => { oc += 1; nc += 1; }
                Op::Delete => oc += 1,
                Op::Insert => nc += 1,
            }
        }
        let os = if oc == 0 { old_at[*start].saturating_sub(1) } else { old_at[*start] };
        let ns = if nc == 0 { new_at[*start].saturating_sub(1) } else { new_at[*start] };
        out.push_str(&format!("@@ -{},{} +{},{} @@\n", os, oc, ns, nc));
        let mut limit = *end;
        let omitted = limit.saturating_sub(*start).saturating_sub(DIFF_MAX_HUNK_LINES);
        if omitted > 0 {
            limit = *start + DIFF_MAX_HUNK_LINES;
        }
        let (mut ai, mut bi) = (0usize, 0usize);
        for (k, op) in ops[..limit].iter().enumerate() {
            let (marker, text) = match op {
                Op::Equal => { let t = a[ai]; ai += 1; bi += 1; (' ', t) }
                Op::Delete => { let t = a[ai]; ai += 1; ('-', t) }
                Op::Insert => { let t = b[bi]; bi += 1; ('+', t) }
            };
            if k >= *start {
                out.push_str(&format!("{}{}\n", marker, text));
            }
        }
        if omitted > 0 {
            out.push_str(&format!("  … {} hunk lines omitted\n", omitted));
        }
    }
    if hunks.len() > DIFF_MAX_HUNKS {
        out.push_str(&format!("… {} hunks omitted\n", hunks.len() - DIFF_MAX_HUNKS));
    }
    out.trim_end().to_string()
}

fn edit_ops(a: &[&str], b: &[&str]) -> Vec<Op> {
    if a.len().saturating_mul(b.len()) > 250_000 {
        let mut ops = Vec::with_capacity(a.len() + b.len());
        ops.extend(std::iter::repeat(Op::Delete).take(a.len()));
        ops.extend(std::iter::repeat(Op::Insert).take(b.len()));
        return ops;
    }
    let (n, m) = (a.len(), b.len());
    let mut dp = vec![vec![0usize; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            dp[i][j] = if a[i] == b[j] {
                dp[i + 1][j + 1] + 1
            } else {
                dp[i + 1][j].max(dp[i][j + 1])
            };
        }
    }
    let mut ops = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        if a[i] == b[j] {
            ops.push(Op::Equal);
            i += 1;
            j += 1;
        } else if dp[i + 1][j] >= dp[i][j + 1] {
            ops.push(Op::Delete);
            i += 1;
        } else {
            ops.push(Op::Insert);
            j += 1;
        }
    }
    ops.extend(std::iter::repeat(Op::Delete).take(n - i));
    ops.extend(std::iter::repeat(Op::Insert).take(m - j));
    ops
}

fn parse_hunk_header(line: &str) -> Option<(usize, usize)> {
    let rest = line.strip_prefix("@@ -")?;
    let (old_part, rest) = rest.split_once(' ')?;
    let new_part = rest.strip_prefix('+')?.split(' ').next()?;
    let old_start = old_part.split(',').next()?.parse::<usize>().ok()?;
    let new_start = new_part.split(',').next()?.parse::<usize>().ok()?;
    Some((old_start, new_start))
}

pub fn parse_unified_diff(text: &str, max_lines: usize) -> Option<Vec<DiffEntry>> {
    let raw: Vec<&str> = text.lines().collect();
    let start = raw.iter().position(|l| parse_hunk_header(l).is_some())?;
    let mut entries = Vec::new();
    for line in &raw[..start] {
        if line.starts_with("--- ") || line.starts_with("+++ ") {
            entries.push(DiffEntry {
                class: DiffClass::Header,
                old_no: None,
                new_no: None,
                marker: ' ',
                content: (*line).to_string(),
            });
        }
    }
    let (mut old_no, mut new_no) = (0usize, 0usize);
    let mut active = false;
    for &line in &raw[start..] {
        if let Some((o, n)) = parse_hunk_header(line) {
            old_no = o;
            new_no = n;
            active = true;
            entries.push(DiffEntry {
                class: DiffClass::Header,
                old_no: None,
                new_no: None,
                marker: ' ',
                content: line.to_string(),
            });
            continue;
        }
        if !active {
            break;
        }
        let (marker, class, content) = match line.chars().next() {
            Some(' ') => (' ', DiffClass::Context, &line[1..]),
            Some('-') => ('-', DiffClass::Deleted, &line[1..]),
            Some('+') => ('+', DiffClass::Added, &line[1..]),
            _ => break,
        };
        let (on, nn) = match marker {
            '-' => { let n = old_no; old_no += 1; (Some(n), None) }
            '+' => { let n = new_no; new_no += 1; (None, Some(n)) }
            _ => { let o = old_no; let n = new_no; old_no += 1; new_no += 1; (Some(o), Some(n)) }
        };
        entries.push(DiffEntry { class, old_no: on, new_no: nn, marker, content: content.to_string() });
    }
    classify_runs(&mut entries);
    if entries.len() > max_lines {
        let omitted = entries.len() - max_lines;
        entries.truncate(max_lines);
        entries.push(DiffEntry {
            class: DiffClass::Context,
            old_no: None,
            new_no: None,
            marker: ' ',
            content: format!("… {} more diff lines", omitted),
        });
    }
    Some(entries)
}

fn classify_runs(entries: &mut [DiffEntry]) {
    let mut i = 0;
    while i < entries.len() {
        if !matches!(entries[i].class, DiffClass::Added | DiffClass::Deleted) {
            i += 1;
            continue;
        }
        let start = i;
        let mut added = false;
        let mut deleted = false;
        while i < entries.len() && matches!(entries[i].class, DiffClass::Added | DiffClass::Deleted) {
            if entries[i].class == DiffClass::Added { added = true; } else { deleted = true; }
            i += 1;
        }
        if added && deleted {
            for e in &mut entries[start..i] {
                e.class = DiffClass::Modified;
            }
        }
    }
}

pub fn format_diff_entry(entry: &DiffEntry) -> String {
    if entry.class == DiffClass::Header {
        return entry.content.clone();
    }
    let old = entry.old_no.map(|n| n.to_string()).unwrap_or_else(|| "-".into());
    let new = entry.new_no.map(|n| n.to_string()).unwrap_or_else(|| "-".into());
    format!("{:>4} {:>4} {} {}", old, new, entry.marker, entry.content)
}

pub fn diff_stats(entries: &[DiffEntry]) -> (usize, usize) {
    let mut added = 0;
    let mut deleted = 0;
    for e in entries {
        match e.marker {
            '+' => added += 1,
            '-' => deleted += 1,
            _ => {}
        }
    }
    (added, deleted)
}
