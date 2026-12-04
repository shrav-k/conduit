//! Read an engine pin and compare it with the clone's last-fetched base, without changing either.
use crate::config::{Config, Engine};
use crate::git::Git;
use crate::status;
use crate::{EXIT_BEHIND, EXIT_FAILED, EXIT_OK};
use serde_json::{Value, json};
use std::fs;

fn full_commit(value: &Value) -> bool {
    value
        .as_str()
        .is_some_and(|s| s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit()))
}

const TIME_FORMAT: &str = "serving_since must be UTC RFC 3339 with Z";

/// Validate the calendar as well as RFC 3339's spelling, with the required UTC `Z` suffix.
fn utc_time(s: &str) -> Result<(), &'static str> {
    if !s.is_ascii() || s.len() < 20 || !s.ends_with('Z') {
        return Err(TIME_FORMAT);
    }
    let b = s.as_bytes();
    if b[4] != b'-'
        || b[7] != b'-'
        || !matches!(b[10], b'T' | b't')
        || b[13] != b':'
        || b[16] != b':'
    {
        return Err(TIME_FORMAT);
    }
    let number = |range: std::ops::Range<usize>| -> Option<u32> {
        let text = &s[range];
        text.bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| text.parse().ok())
            .flatten()
    };
    let (Some(year), Some(month), Some(day), Some(hour), Some(minute), Some(second)) = (
        number(0..4),
        number(5..7),
        number(8..10),
        number(11..13),
        number(14..16),
        number(17..19),
    ) else {
        return Err(TIME_FORMAT);
    };
    let invalid_time = "serving_since is not a real UTC date and time";
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return Err(invalid_time),
    };
    if day == 0 || day > days || hour > 23 || minute > 59 || second > 60 {
        return Err(invalid_time);
    }
    if second == 60 && !(hour == 23 && minute == 59 && day == days && matches!(month, 6 | 12)) {
        return Err(invalid_time);
    }
    let fraction = &s[19..s.len() - 1];
    if fraction.is_empty()
        || (fraction.starts_with('.')
            && fraction.len() > 1
            && fraction[1..].bytes().all(|b| b.is_ascii_digit()))
    {
        Ok(())
    } else {
        Err(TIME_FORMAT)
    }
}

fn pin(config: &Engine) -> Result<Value, String> {
    let bytes = fs::read(&config.pin).map_err(|e| format!("pin file cannot be read: {e}"))?;
    // Report only the parser's position, never excerpts or unknown field names.
    let mut value: Value = serde_json::from_slice(&bytes).map_err(|e| {
        format!(
            "pin is not valid JSON at line {} column {}",
            e.line(),
            e.column()
        )
    })?;
    let object = value.as_object().ok_or("pin must be one JSON object")?;
    let fields = ["format", "commit", "serving_since", "previous", "backup"];
    if object.keys().any(|key| !fields.contains(&key.as_str())) {
        return Err("pin has an unknown key".into());
    }
    for key in fields {
        if !object.contains_key(key) {
            return Err(format!("pin is missing {key}"));
        }
    }
    if value["format"].as_u64() != Some(1) {
        return Err("format must be 1".into());
    }
    if !full_commit(&value["commit"]) {
        return Err("commit must be a full 40-character hexadecimal commit".into());
    }
    if !value["previous"].is_null() && !full_commit(&value["previous"]) {
        return Err("previous must be a full 40-character hexadecimal commit or null".into());
    }
    utc_time(value["serving_since"].as_str().ok_or(TIME_FORMAT)?)?;
    let backup_state = if value["backup"].is_null() {
        "none"
    } else {
        let name = value["backup"]
            .as_str()
            .filter(|s| !s.is_empty() && !matches!(*s, "." | "..") && !s.contains(['/', '\0']))
            .ok_or("backup must be one path component (not . or ..) or null")?;
        match &config.backups {
            Some(dir) if dir.join(name).is_dir() => "present",
            Some(_) => "missing",
            None => "not checked",
        }
    };
    value["backup_state"] = json!(backup_state);
    Ok(value)
}

fn flag(text: &str) -> Result<&'static str, String> {
    let mut in_section = false;
    let mut lines = Vec::new();
    for line in text.lines() {
        if line.starts_with("## ") {
            in_section = line.trim_end() == "## What follows";
            continue;
        }
        if in_section && let Some(rest) = line.strip_prefix("- **Engine update:** ") {
            lines.push(rest);
        }
    }
    match lines.as_slice() {
        [] => Ok("unflagged"),
        [line] => match line.split_once('.').map(|(word, _)| word) {
            Some("none") => Ok("none"),
            Some("needed") => Ok("needed"),
            Some("one-way") => Ok("one-way"),
            _ => Err(
                "Engine update word must be none, needed or one-way followed by a period".into(),
            ),
        },
        _ => Err("two or more Engine update lines in What follows".into()),
    }
}

fn merge(git: &Git<'_>, commit: &str) -> Value {
    let mut entry =
        json!({"commit":commit, "id":null, "pr":null, "flag":"not an order", "why":null});
    let result = git.subject(commit).and_then(|subject| {
        let Some((id, pr)) = status::order_subject(&subject) else {
            return Ok("not an order");
        };
        entry["id"] = json!(id);
        entry["pr"] = json!(pr);
        flag(&git.order_text_at(commit, id)?)
    });
    match result {
        Ok(flag) => entry["flag"] = json!(flag),
        Err(why) => {
            entry["flag"] = json!("could not read");
            entry["why"] = json!(why);
        }
    }
    entry
}

fn behind(git: &Git<'_>, engine: &Value, main: &Value) -> Result<Value, String> {
    let pin = engine["commit"]
        .as_str()
        .ok_or("engine.pin could not be read")?;
    let base = main["commit"]
        .as_str()
        .ok_or("main commit could not be read")?;
    git.commit(pin)
        .map_err(|_| "pinned commit is not held by the clone")?;
    match git.is_ancestor(pin, base) {
        Some(true) => {}
        Some(false) => {
            return Err("pinned commit is not an ancestor of the last-fetched main".into());
        }
        None => return Err("git merge-base could not check the pinned commit's ancestry".into()),
    }
    let commits = git.first_parent_since(pin, base)?;
    let entries: Vec<_> = commits.iter().map(|c| merge(git, c)).collect();
    Ok(json!({"count":entries.len(), "merges":entries}))
}

/// Compute independent sources, redact paths, and print the requested form.
pub fn run(config: &Config, json_output: bool) -> i32 {
    let git = Git::read_only(&config.clone);
    let engine_config = config
        .engine
        .as_ref()
        .expect("CLI requires engine configuration");
    let engine = status::source("engine.pin", pin(engine_config));
    let main = status::source("git rev-parse", status::main_state(config, &git));
    let mut behind = status::source("git rev-list --first-parent", behind(&git, &engine, &main));
    if behind["merges"]
        .as_array()
        .is_some_and(|entries| entries.iter().any(|e| e["flag"] == "could not read"))
    {
        behind["read"] = json!(false);
        behind["why"] =
            json!("git rev-list --first-parent: one or more merge flags could not be read");
    }
    let mut report = json!({"engine":engine, "main":main, "behind":behind});
    protect_engine_paths(&mut report, engine_config);
    status::protect(&mut report, config);
    for source in report.as_object_mut().expect("report object").values_mut() {
        status::finish(source);
    }
    let exit = if status::failed(&report) {
        EXIT_FAILED
    } else if report["behind"]["count"].as_u64().is_some_and(|n| n > 0) {
        EXIT_BEHIND
    } else {
        EXIT_OK
    };
    if json_output {
        println!("{report}");
    } else {
        render(&report);
    }
    exit
}

// Add only this command's keys; wo status continues to ignore the engine configuration.
fn protect_engine_paths(value: &mut Value, config: &Engine) {
    match value {
        Value::String(s) => {
            let mut paths = vec![(&config.pin, "engine.pin")];
            if let Some(path) = &config.backups {
                paths.push((path, "engine.backups"));
            }
            paths.sort_by_key(|(p, _)| std::cmp::Reverse(p.as_os_str().len()));
            for (path, key) in paths {
                let path = path.to_string_lossy();
                *s = s.replace(&format!("{path}/"), &format!("{key}."));
                *s = s.replace(path.as_ref(), key);
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|v| protect_engine_paths(v, config)),
        Value::Object(o) => o.values_mut().for_each(|v| protect_engine_paths(v, config)),
        _ => {}
    }
}
fn word(value: &Value) -> &str {
    value.as_str().unwrap_or("-")
}
fn render(report: &Value) {
    let e = &report["engine"];
    if e["read"] == true {
        let backup = match e["backup"].as_str() {
            Some(name) => format!("{name} {}", word(&e["backup_state"])),
            None => "none".into(),
        };
        println!(
            "engine: running {} since {}; previous {}; backup {backup}",
            word(&e["commit"]),
            word(&e["serving_since"]),
            e["previous"].as_str().unwrap_or("none")
        );
    } else {
        println!("engine: could not read: {}", word(&e["why"]));
    }
    status::render_main(&report["main"]);
    let b = &report["behind"];
    let Some(count) = b["count"].as_u64() else {
        println!("behind: could not read: {}", word(&b["why"]));
        return;
    };
    if count == 0 {
        println!("behind: up to date");
    } else {
        println!("behind: {count} commits since the running build");
    }
    let mut counts = [0; 6];
    for entry in b["merges"].as_array().expect("merges") {
        let flag = word(&entry["flag"]);
        let index = match flag {
            "one-way" => 0,
            "needed" => 1,
            "none" => 2,
            "unflagged" => 3,
            "not an order" => 4,
            _ => 5,
        };
        counts[index] += 1;
        if matches!(index, 0 | 1 | 5) {
            let pr = entry["pr"]
                .as_u64()
                .map(|n| format!(" (#{n})"))
                .unwrap_or_default();
            let why = if index == 5 {
                format!(": {}", word(&entry["why"]))
            } else {
                String::new()
            };
            println!(
                "merge {} {}{pr}: {flag}{why}",
                word(&entry["id"]),
                word(&entry["commit"])
            );
        }
    }
    println!(
        "flags: {} one-way, {} needed, {} none, {} unflagged, {} not an order, {} could not read",
        counts[0], counts[1], counts[2], counts[3], counts[4], counts[5]
    );
}
