//! Read-only coordinator state, computed from git and the configured files on every call.
use crate::config::Config;
use crate::git::Git;
use crate::{order_text, store, time};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

type Read = Result<Value, String>;

/// Errors and allowed text fields never disclose an absolute path or introduce output lines.
/// This also covers paths in git diagnostics that did not come from configuration.
pub fn safe_error(text: &str) -> String {
    let mut out = String::new();
    for chunk in text.split_inclusive(char::is_whitespace) {
        let word = chunk.trim_end_matches(char::is_whitespace);
        // A slash after punctuation begins an absolute path even inside a word.
        // Slashes within ref names and key-relative paths remain meaningful output.
        let embedded_path = word.char_indices().any(|(i, c)| {
            c == '/'
                && (i == 0
                    || word[..i]
                        .chars()
                        .next_back()
                        .is_some_and(|before| !before.is_alphanumeric() && before != '/'))
        });
        if embedded_path {
            out.push_str("<path>");
        } else {
            out.push_str(word);
        }
        for c in chunk[word.len()..].chars() {
            out.push(if matches!(c, '\n' | '\r') { ' ' } else { c });
        }
    }
    out
}

pub(crate) fn protect(value: &mut Value, config: &Config) {
    match value {
        Value::String(s) => {
            let mut paths = vec![
                (&config.clone, "clone".to_string()),
                (&config.worktrees, "worktrees".to_string()),
                (&config.state, "state".to_string()),
                (&config.messages, "messages".to_string()),
            ];
            for (path, key) in [
                (&config.legacy_lock, "legacy_lock"),
                (&config.status.turns, "status.turns"),
                (&config.status.drafts, "status.drafts"),
            ] {
                if let Some(p) = path {
                    paths.push((p, key.to_string()));
                }
            }
            if let Some(caches) = &config.status.gate_caches {
                paths.extend(
                    caches
                        .iter()
                        .enumerate()
                        .map(|(n, p)| (p, format!("status.gate_caches[{}]", n + 1))),
                );
            }
            paths.sort_by_key(|(p, _)| std::cmp::Reverse(p.as_os_str().len()));
            for (p, key) in paths {
                let path = p.to_string_lossy();
                *s = s.replace(&format!("{path}/"), &format!("{key}."));
                *s = s.replace(path.as_ref(), &key);
            }
            *s = safe_error(s);
        }
        Value::Array(a) => a.iter_mut().for_each(|v| protect(v, config)),
        Value::Object(o) => o.values_mut().for_each(|v| protect(v, config)),
        _ => {}
    }
}

pub(crate) fn source(key: &str, result: Read) -> Value {
    match result {
        Ok(mut v) => {
            v["source"] = json!(key);
            v["read"] = json!(true);
            v["why"] = Value::Null;
            v
        }
        Err(why) => json!({"source":key,"read":false,"why":format!("{key}: {why}")}),
    }
}
/// Keep known facts beside a failed sub-read, with its own source and bounded reason.
fn fact(value: &mut Value, name: &str, key: &str, result: Result<Value, String>) {
    match result {
        Ok(read) => value[name] = read,
        Err(why) => {
            value[name] = json!("could not read");
            value["errors"][name] = source(key, Err(why));
        }
    }
}

fn absent(key: &str) -> Value {
    json!({"source":key,"read":"not configured","why":null})
}
fn optional(path: Option<&Path>, key: &str, read: impl FnOnce(&Path) -> Read) -> Value {
    path.map_or_else(|| absent(key), |p| source(key, read(p)))
}
fn io(error: std::io::Error) -> String {
    error.to_string()
}
fn directory(path: &Path) -> Result<Vec<PathBuf>, String> {
    let mut entries = fs::read_dir(path)
        .map_err(io)?
        .map(|e| e.map(|e| e.path()).map_err(io))
        .collect::<Result<Vec<_>, _>>()?;
    entries.sort();
    Ok(entries)
}
fn modified(path: &Path) -> Result<String, String> {
    Ok(time::format_utc(
        fs::metadata(path).and_then(|m| m.modified()).map_err(io)?,
    ))
}
fn json_file(path: &Path) -> Result<Value, String> {
    let bytes = fs::read(path).map_err(io)?;
    serde_json::from_slice(&bytes).map_err(|e| format!("invalid JSON: {e}"))
}
fn field<'a>(v: &'a Value, key: &str) -> Result<&'a str, String> {
    v.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("missing or malformed {key}"))
}
fn exists(path: &Path) -> Result<bool, String> {
    path.try_exists().map_err(io)
}
fn short(head: &str) -> String {
    head.chars().take(12).collect()
}

pub(crate) fn main_state(config: &Config, git: &Git<'_>) -> Read {
    let commit = git.text(&[
        "rev-parse",
        "--verify",
        &format!("{}^{{commit}}", config.base_ref()),
    ])?;
    let mut value = json!({"commit":commit});
    let fetched = git
        .text(&["rev-parse", "--git-path", "FETCH_HEAD"])
        .and_then(|fetch| modified(&config.clone.join(fetch)));
    fact(
        &mut value,
        "fetched",
        "clone.FETCH_HEAD",
        fetched.map(Value::String),
    );
    Ok(value)
}
fn merged(config: &Config, git: &Git<'_>) -> Read {
    let log = git.text(&["log", "--format=%H%x09%s", &config.base_ref(), "--"])?;
    let entries: Vec<Value> = log
        .lines()
        .filter_map(|line| {
            let (commit, subject) = line.split_once('\t')?;
            let (id, pr) = order_subject(subject)?;
            Some(json!({"id":id,"commit":commit,"pr":pr}))
        })
        .collect();
    Ok(json!({"entries":entries}))
}
/// The subject rule shared by live status and engine status.
pub(crate) fn order_subject(subject: &str) -> Option<(&str, Option<u64>)> {
    let rest = subject.strip_prefix("Work order ")?;
    let end = rest.find([':', ','])?;
    let id = &rest[..end];
    if !id.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let pr = subject
        .strip_suffix(')')
        .and_then(|s| s.rsplit_once("(#"))
        .and_then(|(_, s)| s.parse::<u64>().ok());
    Some((id, pr))
}
fn merge_for<'a>(merged: &'a Value, id: &str) -> Option<&'a Value> {
    merged["entries"].as_array()?.iter().find(|v| v["id"] == id)
}
fn require_merged(merged: &Value) -> Result<(), String> {
    if merged["read"] == true {
        Ok(())
    } else {
        Err("git log: merged orders could not be read".into())
    }
}
fn queue(config: &Config, git: &Git<'_>) -> Read {
    directory(&config.state)?;
    // Each journal is read once, and a missing one is an error of that read itself.
    let queue = store::read_queue_required(&config.queue_file())?;
    let ledger = store::read_ledger_required(&config.ledger_file())?;
    let held = crate::lock::read_queue_lock(&config.lock_file())?;
    let lines: Vec<String> = queue
        .iter()
        .map(|item| {
            store::status_line(
                item,
                &ledger,
                held,
                git,
                &config.base_ref(),
                &config.base_name(),
            )
        })
        .collect();
    Ok(json!({"lines":lines,"held":held}))
}
fn legacy(path: &Path) -> Read {
    if !exists(path)? {
        return Ok(json!({"held":false,"owner":null}));
    }
    directory(path)?;
    let file = match File::open(path.join("owner")) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(json!({"held":true,"owner":null}));
        }
        Err(error) => return Err(io(error)),
    };
    let mut line = String::new();
    BufReader::new(file).read_line(&mut line).map_err(io)?;
    Ok(json!({"held":true,"owner":line.trim_end()}))
}
fn gate_cache(path: &Path) -> Read {
    directory(path)?;
    if !exists(&path.join("gate.lock"))? {
        return Ok(json!({"held":false}));
    }
    let lock = json_file(&path.join("gate.lock"))?;
    let pid = lock["pid"]
        .as_u64()
        .filter(|p| *p > 0 && *p < (1 << 31))
        .ok_or("malformed pid")?;
    let head = field(&lock, "head")?;
    let started = field(&lock, "started")?;
    let out = Command::new("ps")
        .args(["-p", &pid.to_string(), "-o", "pid="])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("ps: {e}"))?;
    let running = match out.status.code() {
        Some(0) => String::from_utf8_lossy(&out.stdout)
            .split_whitespace()
            .any(|p| p == pid.to_string()),
        Some(1) if out.stderr.is_empty() => false,
        _ => return Err("ps -p PID -o pid= failed".into()),
    };
    Ok(json!({"held":true,"pid":pid,"head":head,"started":started,"running":running}))
}
fn gates(path: &Path, head: &str) -> Read {
    if !exists(path)? {
        return Ok(json!({"record":false}));
    }
    let mut records = Vec::new();
    for p in directory(path)? {
        if p.extension().is_none_or(|e| e != "json") {
            continue;
        }
        let record = json_file(&p)?;
        let record_head = field(&record, "head")?;
        let started = field(&record, "started")?;
        let result = field(&record, "result")?;
        let finished = record.get("finished").ok_or("missing finished")?;
        if !finished.is_null() && finished.as_str().is_none() {
            return Err("malformed finished".into());
        }
        records.push((record_head==head,started.to_string(),json!({"record":true,"result":if finished.is_null(){"incomplete"}else{result},"head":short(record_head),"started":started,"finished":finished})));
    }
    records.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
    Ok(records
        .pop()
        .map(|(_, _, v)| v)
        .unwrap_or(json!({"record":false})))
}
fn worktree(path: &Path, branch: &str, head: &str, merged: &Value) -> Read {
    let git = Git::read_only(path);
    let changed = git.status_lines()?.len();
    let gitdir = PathBuf::from(git.text(&["rev-parse", "--absolute-git-dir"])?);
    let mut operations = BTreeSet::new();
    for (file, operation) in [
        ("rebase-merge", "rebase"),
        ("rebase-apply", "rebase"),
        ("MERGE_HEAD", "merge"),
        ("CHERRY_PICK_HEAD", "cherry-pick"),
        ("REVERT_HEAD", "revert"),
    ] {
        if exists(&gitdir.join(file))? {
            operations.insert(operation);
        }
    }
    let id = order_text::order_id(branch);
    let mut value = json!({"branch":branch,"head":short(head),"changed":changed,"operations":operations,"id":id,"merge":null});
    if let Some(id) = id {
        fact(
            &mut value,
            "merge",
            "git log",
            require_merged(merged).map(|()| merge_for(merged, id).cloned().unwrap_or(Value::Null)),
        );
    }
    let mut gate = source(
        "worktrees gate record",
        gates(&path.join("target/gate"), head),
    );
    if gate["read"] == false {
        gate["record"] = json!("could not read");
    }
    value["gate"] = gate;
    Ok(value)
}
fn worktrees(config: &Config, git: &Git<'_>, merged: &Value) -> Read {
    let parent = fs::canonicalize(&config.worktrees).map_err(io)?;
    directory(&parent)?;
    let listing = git.text(&["worktree", "list", "--porcelain", "-z"])?;
    let mut entries = Vec::new();
    let mut others = 0;
    for block in listing.split("\0\0").filter(|b| !b.is_empty()) {
        let lines: Vec<&str> = block.split('\0').collect();
        let get = |prefix: &str| lines.iter().find_map(|line| line.strip_prefix(prefix));
        let path = PathBuf::from(get("worktree ").ok_or("git worktree list: missing path")?);
        if path.parent() != Some(parent.as_path()) {
            others += 1;
            continue;
        }
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or("worktrees: invalid name")?;
        let head = get("HEAD ").ok_or("git worktree list: missing HEAD")?;
        let branch = get("branch refs/heads/").unwrap_or("detached");
        let mut entry = source("worktrees", worktree(&path, branch, head, merged));
        entry["name"] = json!(name);
        entries.push(entry);
    }
    entries.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    Ok(json!({"entries":entries,"others":others}))
}
fn branches(git: &Git<'_>, merged: &Value) -> Read {
    let listing = git.text(&[
        "for-each-ref",
        "--format=%(refname:short)",
        "refs/heads/wo/",
    ])?;
    let count = listing.lines().count();
    let matches = listing
        .lines()
        .filter_map(order_text::order_id)
        .filter(|id| merge_for(merged, id).is_some())
        .count();
    let mut value = json!({"count":count});
    fact(
        &mut value,
        "merged",
        "git log",
        require_merged(merged).map(|()| json!(matches)),
    );
    Ok(value)
}
fn turn(path: &Path, name: &str) -> Read {
    let text = fs::read_to_string(path).map_err(io)?;
    let start = text
        .lines()
        .next()
        .and_then(|s| s.strip_prefix("start "))
        .ok_or("missing start HH:MM:SS")?;
    let pieces = start
        .split(':')
        .map(str::parse::<u8>)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| "malformed start time")?;
    if start.len() != 8 || pieces.len() != 3 || pieces[0] > 23 || pieces[1] > 59 || pieces[2] > 59 {
        return Err("malformed start time".into());
    }
    let prefix = format!("{name} exit ");
    let mut exit = None;
    for line in text.lines().skip(1) {
        if let Some(n) = line.strip_prefix(&prefix) {
            exit = Some(n.parse::<i32>().map_err(|_| "malformed turn exit")?);
        }
    }
    Ok(
        json!({"name":name,"state":if exit.is_some(){"ended"}else{"running"},"start":start,"exit":exit,"modified":modified(path)?}),
    )
}
fn turns(path: &Path) -> Read {
    let mut entries = Vec::new();
    let mut done = BTreeSet::new();
    let mut args = BTreeSet::new();
    for p in directory(path)? {
        let name = p
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or("invalid turn filename")?;
        if let Some(name) = name.strip_suffix("-done.txt") {
            done.insert(name.to_string());
            let mut entry = source("status.turns", turn(&p, name));
            entry["name"] = json!(name);
            entries.push((
                fs::metadata(&p).and_then(|m| m.modified()).map_err(io)?,
                entry,
            ));
        } else if let Some(name) = name.strip_suffix("-args.json") {
            args.insert(name.to_string());
        }
    }
    entries.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then(a.1["name"].as_str().cmp(&b.1["name"].as_str()))
    });
    let entries: Vec<Value> = entries.into_iter().map(|(_, entry)| entry).collect();
    Ok(json!({"entries":entries,"without_done":args.difference(&done).count()}))
}
fn drafts(path: &Path, config: &Config, git: &Git<'_>, merged: &Value) -> Read {
    let listing = git.text(&[
        "ls-tree",
        "-r",
        "--name-only",
        "-z",
        &config.base_ref(),
        "--",
        order_text::ORDERS,
    ])?;
    let on_main: BTreeSet<&str> = listing
        .split('\0')
        .filter_map(|p| p.strip_prefix(order_text::ORDERS))
        .filter(|p| !p.contains('/') && p.ends_with(".md"))
        .filter_map(|p| p.split_once('-').map(|(id, _)| id))
        .collect();
    let mut entries = Vec::new();
    for dir in directory(path)? {
        if !fs::symlink_metadata(&dir).map_err(io)?.is_dir() {
            continue;
        }
        for p in directory(&dir)? {
            if !fs::symlink_metadata(&p).map_err(io)?.is_file() {
                continue;
            }
            let name = p
                .file_name()
                .and_then(|s| s.to_str())
                .ok_or("invalid draft filename")?;
            if !name.ends_with(".md") {
                continue;
            }
            let id = name.split('-').next().unwrap_or(name);
            if !id.starts_with(|c: char| c.is_ascii_digit()) {
                continue;
            }
            let known = on_main.contains(id) || merge_for(merged, id).is_some();
            let result = if known {
                Ok(json!(true))
            } else {
                require_merged(merged).map(|()| json!(false))
            };
            let mut entry = json!({"id":id});
            fact(&mut entry, "on_main", "git log", result);
            entries.push(entry);
        }
    }
    entries.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
    Ok(json!({"entries":entries}))
}

pub(crate) fn failed(v: &Value) -> bool {
    match v {
        Value::Object(o) => o.get("read") == Some(&json!(false)) || o.values().any(failed),
        Value::Array(a) => a.iter().any(failed),
        _ => false,
    }
}
pub(crate) fn finish(v: &mut Value) {
    match v {
        Value::Array(a) => a.iter_mut().for_each(finish),
        Value::Object(o) => o.values_mut().for_each(finish),
        _ => return,
    }
    if v.get("read") == Some(&json!(true)) && failed(v) {
        v["read"] = json!(false);
        v["why"] = json!(format!(
            "{}: one or more facts could not be read",
            word(&v["source"])
        ));
    }
    if let Some(why) = v.get("why").and_then(Value::as_str).map(str::to_owned) {
        v["why"] = json!(crate::cut(&why, 200));
    }
    if let Some(owner) = v.get("owner").and_then(Value::as_str) {
        v["owner"] = json!(crate::cut(owner, 200));
    }
}
/// Reads every independent source even when another fails, then prints exactly one form.
pub fn run(config: &Config, json_output: bool) -> i32 {
    let git = Git::read_only(&config.clone);
    let merged = source("git log", merged(config, &git));
    let mut report = json!({
        "main":source("git rev-parse",main_state(config,&git)),
        "queue":source("state",queue(config,&git)),
        "legacy_lock":optional(config.legacy_lock.as_deref(),"legacy_lock",legacy),
        "worktrees":source("worktrees (git worktree list)",worktrees(config,&git,&merged)),
        "branches":source("git for-each-ref",branches(&git,&merged)),
        "turns":optional(config.status.turns.as_deref(),"status.turns",turns),
        "drafts":optional(config.status.drafts.as_deref(),"status.drafts",|p|drafts(p,config,&git,&merged)),
        "gate_caches":match &config.status.gate_caches {
            None=>absent("status.gate_caches"),
            Some(paths)=>source("status.gate_caches",Ok(json!({"entries":paths.iter().enumerate().map(|(n,p)|source(&format!("status.gate_caches[{}]", n + 1),gate_cache(p))).collect::<Vec<_>>()}))),
        },
        "merged":merged,
    });
    protect(&mut report, config);
    for v in report.as_object_mut().expect("report object").values_mut() {
        finish(v);
    }
    let failed = report
        .as_object()
        .expect("report object")
        .values()
        .any(failed);
    if json_output {
        println!("{report}");
    } else {
        render(&report);
    }
    i32::from(failed)
}
fn unavailable(name: &str, v: &Value) -> bool {
    if v["read"] == "not configured" {
        println!("{name}: not configured");
        true
    } else if v["read"] == false
        && v.as_object().is_some_and(|o| {
            o.keys()
                .all(|k| matches!(k.as_str(), "source" | "read" | "why" | "name"))
        })
    {
        println!("{name}: could not read: {}", word(&v["why"]));
        true
    } else {
        false
    }
}
fn word(v: &Value) -> &str {
    v.as_str().unwrap_or("-")
}
fn pr(v: &Value) -> String {
    v.as_u64().map(|n| format!(" (#{n})")).unwrap_or_default()
}
pub(crate) fn render_main(v: &Value) {
    if !unavailable("main", v) {
        if v["fetched"] == "could not read" {
            println!(
                "main: {} last fetched: could not read: {}",
                word(&v["commit"]),
                word(&v["errors"]["fetched"]["why"])
            );
        } else {
            println!(
                "main: {} last fetched {}",
                word(&v["commit"]),
                word(&v["fetched"])
            );
        }
    }
}
fn render(r: &Value) {
    render_main(&r["main"]);
    let v = &r["merged"];
    if !unavailable("merged", v) {
        let a = v["entries"].as_array().expect("merged entries");
        println!("merged: {} orders", a.len());
        for e in a.iter().take(10) {
            println!(
                "merged: {} {}{}",
                word(&e["id"]),
                word(&e["commit"]),
                pr(&e["pr"])
            );
        }
    }
    let v = &r["queue"];
    if !unavailable("queue", v) {
        let a = v["lines"].as_array().expect("queue lines");
        if a.is_empty() {
            println!("queue: empty");
        }
        for l in a {
            println!("queue: {}", word(l));
        }
        println!(
            "queue: queue.lock {}",
            if v["held"] == true {
                "held by a run"
            } else {
                "free"
            }
        );
    }
    let v = &r["legacy_lock"];
    if !unavailable("legacy-lock", v) {
        if v["held"] == true {
            if v["owner"].is_null() {
                println!("legacy-lock: held, no owner line");
            } else {
                println!("legacy-lock: held {}", word(&v["owner"]));
            }
        } else {
            println!("legacy-lock: free");
        }
    }
    let v = &r["gate_caches"];
    if !unavailable("gate-caches", v) {
        for (n, e) in v["entries"]
            .as_array()
            .expect("cache entries")
            .iter()
            .enumerate()
        {
            let name = format!("gate-cache {}", n + 1);
            if unavailable(&name, e) {
                continue;
            }
            if e["held"] == false {
                println!("{name}: free");
            } else {
                println!(
                    "{name}: held pid={} head={} started={} {}",
                    e["pid"],
                    word(&e["head"]),
                    word(&e["started"]),
                    if e["running"] == true {
                        "running"
                    } else {
                        "not running"
                    }
                );
            }
        }
    }
    let v = &r["worktrees"];
    if !unavailable("worktrees", v) {
        for e in v["entries"].as_array().expect("worktree entries") {
            let name = format!("worktree {}", word(&e["name"]));
            if unavailable(&name, e) {
                continue;
            }
            let dirty = if e["changed"] == 0 {
                "clean".into()
            } else {
                format!("{} changed paths", e["changed"])
            };
            let operations = e["operations"]
                .as_array()
                .expect("operations")
                .iter()
                .map(|v| format!("; {} in progress", word(v)))
                .collect::<String>();
            let merge = if e["id"].is_null() {
                "no order ID".into()
            } else if e["merge"] == "could not read" {
                format!(
                    "merge could not read: {}",
                    word(&e["errors"]["merge"]["why"])
                )
            } else if e["merge"].is_null() {
                format!("no merge names {}", word(&e["id"]))
            } else {
                format!(
                    "merged as {}{}",
                    word(&e["merge"]["commit"]),
                    pr(&e["merge"]["pr"])
                )
            };
            println!(
                "{name}: {} {} {dirty}{operations}; {merge}",
                word(&e["branch"]),
                word(&e["head"])
            );
            let g = &e["gate"];
            if g["record"] == "could not read" {
                println!("{name}: gate could not read: {}", word(&g["why"]));
            } else if g["record"] == false {
                println!("{name}: no gate record");
            } else {
                println!(
                    "{name}: gate {} head={} started={} finished={}",
                    word(&g["result"]),
                    word(&g["head"]),
                    word(&g["started"]),
                    word(&g["finished"])
                );
            }
        }
        println!("worktrees: {} others", v["others"]);
    }
    let v = &r["branches"];
    if !unavailable("branches", v) {
        if v["merged"] == "could not read" {
            println!(
                "branches: {} wo/ branches, merged could not read: {}",
                v["count"],
                word(&v["errors"]["merged"]["why"])
            );
        } else {
            println!(
                "branches: {} wo/ branches, {} merged",
                v["count"], v["merged"]
            );
        }
    }
    let v = &r["turns"];
    if !unavailable("turns", v) {
        let mut ended = 0;
        for e in v["entries"].as_array().expect("turn entries") {
            let name = format!("turn {}", word(&e["name"]));
            if unavailable(&name, e) {
                continue;
            }
            if e["state"] == "ended" {
                ended += 1;
                if ended <= 5 {
                    println!(
                        "{name}: ended exit {} modified {}",
                        e["exit"],
                        word(&e["modified"])
                    );
                }
            } else {
                println!(
                    "{name}: running start {} modified {}",
                    word(&e["start"]),
                    word(&e["modified"])
                );
            }
        }
        println!("turns: {} without a done file", v["without_done"]);
    }
    let v = &r["drafts"];
    if !unavailable("drafts", v) {
        let mut count = 0;
        for e in v["entries"].as_array().expect("draft entries") {
            if e["on_main"] == true {
                count += 1;
            } else if e["on_main"] == "could not read" {
                println!(
                    "draft {}: could not read: {}",
                    word(&e["id"]),
                    word(&e["errors"]["on_main"]["why"])
                );
            } else {
                println!("draft {}: not on main", word(&e["id"]));
            }
        }
        println!("drafts: {count} on main");
    }
}
