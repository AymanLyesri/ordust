use std::path::Path;

const MAX_NESTED_DEPTH: usize = 8;

enum ShellTok {
    Word(String),
    Op(char),
}

fn allowed_redirect_target(target: &str) -> bool {
    matches!(target, "/dev/null" | "/dev/stdout" | "/dev/stderr")
}

fn shell_tokens(command: &str) -> Vec<ShellTok> {
    let mut toks = Vec::new();
    let mut cur = String::new();
    let mut active = false;
    let mut chars = command.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                active = true;
                if let Some(n) = chars.next() { cur.push(n); }
            }
            '\'' | '"' => {
                active = true;
                let q = c;
                while let Some(n) = chars.next() {
                    if n == q { break; }
                    if q == '"' && n == '\\' {
                        if let Some(e) = chars.next() { cur.push(e); }
                    } else { cur.push(n); }
                }
            }
            '#' if !active => {
                while chars.peek().is_some_and(|&n| n != '\n') { chars.next(); }
            }
            '<' => {
                if active { toks.push(ShellTok::Word(std::mem::take(&mut cur))); active = false; }
                toks.push(ShellTok::Op('<'));
                let mut count = 1;
                while chars.peek() == Some(&'<') { chars.next(); toks.push(ShellTok::Op('<')); count += 1; }
                if count == 2 {
                    while chars.peek().is_some_and(|c| c.is_whitespace() && *c != '\n') { chars.next(); }
                    let mut delim = String::new();
                    while let Some(&n) = chars.peek() {
                        if n == '\'' || n == '"' { chars.next(); continue; }
                        if n.is_whitespace() { break; }
                        delim.push(chars.next().unwrap());
                    }
                    if !delim.is_empty() {
                        loop {
                            match chars.next() {
                                None => break,
                                Some('\n') => {
                                    let mut line = String::new();
                                    while let Some(&n) = chars.peek() {
                                        if n == '\n' { chars.next(); break; }
                                        line.push(chars.next().unwrap());
                                    }
                                    let line = line.trim_end_matches('\r');
                                    if line == delim || line.trim_start_matches('\t') == delim { break; }
                                }
                                _ => {}
                            }
                        }
                    }
                }
            }
            '>' | '|' | '&' | ';' | '(' | ')' | '\n' => {
                if active { toks.push(ShellTok::Word(std::mem::take(&mut cur))); active = false; }
                toks.push(ShellTok::Op(c));
            }
            c if c.is_whitespace() => {
                if active { toks.push(ShellTok::Word(std::mem::take(&mut cur))); active = false; }
            }
            _ => { active = true; cur.push(c); }
        }
    }
    if active { toks.push(ShellTok::Word(cur)); }
    toks
}

fn redirect_violation(toks: &[ShellTok]) -> Option<&'static str> {
    for (i, tok) in toks.iter().enumerate() {
        if !matches!(tok, ShellTok::Op('>')) { continue; }
        let mut j = i + 1;
        if matches!(toks.get(j), Some(ShellTok::Op('&'))) {
            j += 1;
            if matches!(toks.get(j), Some(ShellTok::Word(fd)) if fd == "-" || fd.chars().all(|c| c.is_ascii_digit())) {
                continue;
            }
        }
        if matches!(toks.get(j), Some(ShellTok::Op('|'))) { j += 1; }
        if let Some(ShellTok::Word(target)) = toks.get(j) {
            if !target.is_empty() && !allowed_redirect_target(target) {
                return Some("output redirection");
            }
        }
    }
    None
}

fn inplace_flag(args: &[String]) -> bool {
    args.iter().any(|w| {
        if w == "--in-place" || w == "--inplace" { return true; }
        match w.strip_prefix('-') {
            Some(rest) if !rest.is_empty() && !rest.starts_with('-') => {
                rest.chars().take_while(|c| c.is_ascii_alphabetic()).any(|c| c == 'i')
            }
            _ => false,
        }
    })
}

fn command_violation(name: &str, args: &[String]) -> Option<&'static str> {
    match name {
        "tee" => Some("tee"),
        "sed" if inplace_flag(args) => Some("sed -i"),
        "perl" if inplace_flag(args) => Some("perl -i"),
        "ruby" if inplace_flag(args) => Some("ruby -i"),
        "dd" if args.iter().any(|a| a.strip_prefix("of=").is_some_and(|t| !allowed_redirect_target(t))) => Some("dd of="),
        "truncate" => Some("truncate"),
        _ => None,
    }
}

fn command_violations(toks: &[ShellTok]) -> Option<&'static str> {
    let mut cmd: Option<String> = None;
    let mut words: Vec<String> = Vec::new();
    for tok in toks {
        match tok {
            ShellTok::Word(w) => {
                if cmd.is_none() {
                    if w.contains('=') || w == "env" || w == "sudo" || w == "command" { continue; }
                    cmd = Some(Path::new(w).file_name().unwrap_or_default().to_string_lossy().into_owned());
                } else {
                    words.push(w.clone());
                }
            }
            ShellTok::Op(_) => {
                if let Some(name) = cmd.take() {
                    if let Some(reason) = command_violation(&name, &words) { return Some(reason); }
                }
                words.clear();
            }
        }
    }
    cmd.and_then(|name| command_violation(&name, &words))
}

fn shell_c_script(args: &[String]) -> Option<String> {
    for (i, arg) in args.iter().enumerate() {
        if arg == "-c" {
            return args.get(i + 1).cloned();
        }
        if let Some(rest) = arg.strip_prefix('-').filter(|r| !r.starts_with('-')) {
            if let Some(pos) = rest.find('c') {
                let tail = &rest[pos + 1..];
                if !tail.is_empty() { return Some(tail.to_string()); }
                return args.get(i + 1).cloned();
            }
        }
    }
    None
}

fn nested_segment_violation(words: &[String], depth: usize) -> Option<&'static str> {
    let mut idx = 0;
    while idx < words.len() {
        let w = words[idx].as_str();
        if w == "env" || w == "sudo" || w == "command" || (w.contains('=') && !w.starts_with('-')) {
            idx += 1;
        } else {
            break;
        }
    }
    let mut rest = words.get(idx..)?;
    if rest.is_empty() { return None; }
    loop {
        let name = Path::new(&rest[0]).file_name().unwrap_or_default().to_string_lossy().into_owned();
        let args = &rest[1..];
        if matches!(name.as_str(), "rtk" | "rtkguard") && args.first().is_some_and(|a| a == "bypass") {
            rest = &args[1..];
            if rest.is_empty() { return None; }
            continue;
        }
        if matches!(name.as_str(), "sh" | "bash" | "dash" | "zsh" | "ksh") {
            return shell_c_script(args).and_then(|script| bash_policy_violation_depth(&script, depth + 1));
        }
        return None;
    }
}

fn nested_violation(toks: &[ShellTok], depth: usize) -> Option<&'static str> {
    if depth >= MAX_NESTED_DEPTH { return None; }
    let mut words: Vec<String> = Vec::new();
    for tok in toks {
        match tok {
            ShellTok::Word(w) => words.push(w.clone()),
            ShellTok::Op(_) => {
                if let Some(reason) = nested_segment_violation(&words, depth) { return Some(reason); }
                words.clear();
            }
        }
    }
    nested_segment_violation(&words, depth)
}

pub fn bash_policy_violation(command: &str) -> Option<&'static str> {
    bash_policy_violation_depth(command, 0)
}

fn bash_policy_violation_depth(command: &str, depth: usize) -> Option<&'static str> {
    let toks = shell_tokens(command);
    redirect_violation(&toks)
        .or_else(|| command_violations(&toks))
        .or_else(|| nested_violation(&toks, depth))
}
