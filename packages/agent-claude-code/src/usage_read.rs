//! One bounded, non-model /usage read in the login's shared home.
use crate::{Session, admission, client_command, client_home, limit, process};
use serde_json::{Value, json};
use std::{
    fs,
    io::{self, Write},
    os::{
        fd::AsRawFd,
        unix::fs::{DirBuilderExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::time::{Instant, sleep, timeout};

pub const DEADLINE: Duration = Duration::from_secs(20);
pub const MEMBER: &str = "io.github.shrav-k.conduit/limits";

struct ReadFailure {
    cause: &'static str,
    version: Option<String>,
}
impl From<&'static str> for ReadFailure {
    fn from(cause: &'static str) -> Self {
        Self {
            cause,
            version: None,
        }
    }
}

struct Directory {
    path: PathBuf,
    // Lock the run directory itself: no extra run file, and SIGKILL releases it.
    _run_lock: fs::File,
}
impl Directory {
    fn prepare(work: &Path) -> io::Result<Self> {
        let run_lock = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(work)?;
        if unsafe { libc::flock(run_lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            return Err(io::Error::last_os_error());
        }
        let path = work.join(".conduit-usage-read");
        // The fixed name is this package's reserved scratch, held under the lock above:
        // whatever stands there is a leftover and is removed without following a link.
        // A directory goes by remove_dir_all, which unlinks a symlink itself and walks a
        // directory by openat(O_NOFOLLOW) and unlinkat, never through a nested link; any
        // other entry (symlink, file, FIFO) is unlinked, which removes the name alone.
        match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.is_dir() => fs::remove_dir_all(&path)?,
            Ok(_) => fs::remove_file(&path)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        fs::DirBuilder::new().mode(0o700).create(&path)?;
        Ok(Self {
            path,
            _run_lock: run_lock,
        })
    }
}
impl Drop for Directory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}
struct Group(i32);
impl Drop for Group {
    fn drop(&mut self) {
        // The leader is kept waitable until this group is stopped, pinning its ID.
        unsafe { libc::kill(-self.0, libc::SIGKILL) };
    }
}

fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs_f64()
}

fn report_member(value: &Value) -> Option<&Value> {
    match value {
        Value::Object(o) => o
            .get("usage_report")
            .or_else(|| o.values().find_map(report_member)),
        Value::Array(a) => a.iter().find_map(report_member),
        _ => None,
    }
}

fn positive_tokens(value: &Value) -> bool {
    match value {
        Value::Object(o) => o.iter().any(|(key, v)| {
            (key.to_ascii_lowercase().contains("token") && v.as_f64().is_some_and(|n| n > 0.0))
                || positive_tokens(v)
        }),
        Value::Array(a) => a.iter().any(positive_tokens),
        _ => false,
    }
}

fn model_work(event: &Value) -> bool {
    event["type"] == "stream_event"
        || (event["type"] == "system" && event["subtype"] == "api_retry")
        || (event["type"] == "assistant" && positive_tokens(&event["message"]["usage"]))
        || (event["type"] == "result"
            && (positive_tokens(&event["usage"])
                || event["modelUsage"]
                    .as_object()
                    .is_some_and(|m| !m.is_empty())
                || event["modelUsage"]
                    .as_array()
                    .is_some_and(|m| !m.is_empty())
                || ["total_cost_usd", "duration_api_ms"]
                    .iter()
                    .any(|key| event[key].as_f64().is_some_and(|n| n > 0.0))))
}

fn model_strings(value: &Value, opus: &mut bool, sonnet: &mut bool) {
    match value {
        Value::String(s) => {
            let s = s.to_ascii_lowercase();
            *opus |= s.contains("opus");
            *sonnet |= s.contains("sonnet");
        }
        Value::Array(a) => {
            for v in a {
                model_strings(v, opus, sonnet);
            }
        }
        Value::Object(o) => {
            for v in o.values() {
                model_strings(v, opus, sonnet);
            }
        }
        _ => {}
    }
}

fn utc_reset(value: &Value) -> Option<String> {
    // Preserve fractional precision while normalizing the offset to UTC.
    let text = value.as_str()?;
    admission::instant(value)?;
    let mut end = 19;
    if text.as_bytes().get(end) == Some(&b'.') {
        end += 1;
        while text.as_bytes().get(end).is_some_and(u8::is_ascii_digit) {
            end += 1;
        }
    }
    let whole = format!("{}{}", &text[..19], &text[end..]);
    let seconds = admission::instant(&json!(whole))?;
    let utc = limit::utc(seconds as i64 * 1000)?;
    Some(format!("{}{}Z", utc.strip_suffix('Z')?, &text[19..end]))
}

fn member(report: &Value, version: &str, at: f64) -> Option<Value> {
    let limits = report.get("rate_limits")?.as_object()?;
    let rows = limits.get("limits")?.as_array().filter(|a| !a.is_empty())?;
    let mut windows = Vec::new();
    let mut omitted = 0_u64;
    for row in rows {
        let mut opus = false;
        let mut sonnet = false;
        model_strings(&row["scope"]["model"], &mut opus, &mut sonnet);
        let mapping = match row["kind"].as_str() {
            Some("session") => Some(("claude/all/300m", 300, None)),
            Some("weekly_all") => Some(("claude/all/10080m", 10080, None)),
            Some("weekly_scoped") if row["scope"]["surface"].is_null() => match (opus, sonnet) {
                (true, false) => Some(("claude/opus/10080m", 10080, Some("opus"))),
                (false, true) => Some(("claude/sonnet/10080m", 10080, Some("sonnet"))),
                _ => None,
            },
            _ => None,
        };
        let Some((id, minutes, scope)) = mapping else {
            omitted += 1;
            continue;
        };
        if windows.iter().any(|w: &Value| w["id"] == id) {
            omitted += 1;
            continue;
        }
        let percent = row["percent"].as_f64().filter(|n| *n >= 0.0);
        let state = if percent.is_some_and(|n| n >= 100.0) {
            "reached"
        } else if matches!(row["severity"].as_str(), Some("warning" | "critical")) {
            "warning"
        } else {
            "allowed"
        };
        let reset = utc_reset(&row["resets_at"]);
        windows.push(json!({"id":id,"windowMinutes":minutes,
            "usedPercent":if percent.is_some() {row["percent"].clone()} else {Value::Null},
            "resetsAt":reset,"state":state,"scope":scope}));
    }
    let mut result = json!({"client":{"name":"claude","version":version},"method":"/usage",
        "observedAt":limit::utc(((at - 3600.0) * 1000.0).floor() as i64)?,
        "usageAllowed":null,"windows":windows});
    if omitted > 0 {
        result["windowsOmitted"] = json!(omitted.min(64));
    }
    if let Some(extra) = limits.get("extra_usage").and_then(Value::as_object) {
        result["paidUsage"] = json!({"possible":extra.get("is_enabled").and_then(Value::as_bool),
            "inUse":null,"resetsAt":null});
    }
    Some(result)
}

impl Session {
    /// The admission hook's result and, only on a successful read, its limits member.
    pub async fn admission(&self, input: &Value) -> Option<(Value, Option<Value>)> {
        self.admission_within(input, DEADLINE).await
    }

    /// As admission, with a shorter deadline available to scripted tests.
    pub async fn admission_within(
        &self,
        input: &Value,
        deadline: Duration,
    ) -> Option<(Value, Option<Value>)> {
        let report = admission::answer(input)?;
        if !admission::wants_read(input) {
            return Some((report, None));
        }
        let read = self.read_usage(deadline.min(DEADLINE)).await;
        let (member, failure, version) = match read {
            Ok(member) => (Some(member), None, None),
            Err(failure) => (None, Some(failure.cause), failure.version),
        };
        let mut report = admission::after_read(input, member.as_ref(), failure);
        if let Some(version) = version {
            report["source"]["client"] = json!({"name":"claude","version":version});
        }
        Some((report, member))
    }

    async fn read_usage(&self, deadline: Duration) -> Result<Value, ReadFailure> {
        const FAILED: &str = "read-failed";
        let began = Instant::now();
        let home = client_home(&self.config).map_err(|_| FAILED)?;
        let directory = Directory::prepare(&self.config.cwd).map_err(|_| FAILED)?;
        let settings = directory.path.join("settings.json");
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&settings)
            .and_then(|mut f| f.write_all(br#"{"disableAllHooks":true}"#))
            .map_err(|_| FAILED)?;
        let mut args: Vec<String> = [
            "--print",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
            "--include-partial-messages",
            "--no-session-persistence",
            "--setting-sources",
            "",
            "--settings",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        args.push(settings.to_string_lossy().into_owned());
        args.extend(["--strict-mcp-config", "--tools", ""].map(str::to_owned));
        let (mut child, group) = {
            let mut tree = self.tree.0.lock().unwrap();
            if tree.closed {
                return Err(FAILED.into());
            }
            let child = client_command(&self.config, Some(&home), &args)
                .process_group(0)
                .current_dir(&directory.path)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|_| FAILED)?;
            let pid = child.id().ok_or(FAILED)? as i32;
            tree.groups
                .insert(pid, process(pid).ok().flatten().map(|p| p.start));
            (child, Group(pid))
        };
        let mut version = None;
        let outcome = timeout(deadline.saturating_sub(began.elapsed()), async {
            let mut input = child.stdin.take().ok_or(FAILED)?;
            input
                .write_all(
                    format!(
                        "{}\n",
                        json!({"type":"user","message":{"role":"user","content":"/usage"},
                "parent_tool_use_id":null,"session_id":""})
                    )
                    .as_bytes(),
                )
                .await
                .map_err(|_| FAILED)?;
            let mut output = BufReader::new(child.stdout.take().ok_or(FAILED)?);
            let mut report = None;
            loop {
                let mut line = Vec::new();
                // Bound the allocation as well as the accepted line.
                let count = (&mut output)
                    .take(1_048_577)
                    .read_until(b'\n', &mut line)
                    .await
                    .map_err(|_| FAILED)?;
                if count == 0 || count > 1_048_576 {
                    return Err(FAILED);
                }
                let text = std::str::from_utf8(&line).map_err(|_| FAILED)?;
                let event: Value = serde_json::from_str(text).map_err(|_| FAILED)?;
                if model_work(&event) {
                    return Err(FAILED);
                }
                if event["type"] == "system" && event["subtype"] == "init" {
                    version = event["claude_code_version"]
                        .as_str()
                        .filter(|s| {
                            (1..=64).contains(&s.len())
                                && s.bytes()
                                    .all(|b| b.is_ascii_alphanumeric() || b".+-".contains(&b))
                        })
                        .map(str::to_owned);
                }
                if report.is_none()
                    && let Some(value) = report_member(&event)
                {
                    report = Some((value.clone(), now()));
                }
                if event["type"] == "result" {
                    break;
                }
            }
            drop(input);
            let (report, at) = report.ok_or(FAILED)?;
            let result = member(&report, version.as_deref().ok_or(FAILED)?, at).ok_or(FAILED)?;
            // Do not reap the leader before stopping the group.
            let grace = Instant::now() + Duration::from_secs(2);
            while Instant::now() < grace {
                if process(group.0).ok().flatten().is_none_or(|p| p.zombie) {
                    break;
                }
                sleep(Duration::from_millis(10)).await;
            }
            Ok(result)
        })
        .await
        .unwrap_or(Err("read-timed-out"));
        drop(group);
        let _ = timeout(deadline.saturating_sub(began.elapsed()), child.wait()).await;
        drop(directory);
        outcome.map_err(|cause| ReadFailure { cause, version })
    }
}

#[cfg(test)]
mod recovery_tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    // A read's own steps on its scratch: prepare, write its settings, remove.
    fn read_completes(work: &Path) {
        let directory = Directory::prepare(work).expect("a leftover must not block the read");
        let path = work.join(".conduit-usage-read");
        let metadata = fs::symlink_metadata(&path).unwrap();
        assert!(metadata.is_dir() && !metadata.file_type().is_symlink());
        assert_eq!(metadata.permissions().mode() & 0o777, 0o700);
        assert_eq!(fs::read_dir(&path).unwrap().count(), 0);
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(directory.path.join("settings.json"))
            .and_then(|mut f| f.write_all(br#"{"disableAllHooks":true}"#))
            .unwrap();
        drop(directory);
        assert!(fs::symlink_metadata(&path).is_err());
    }

    fn outside_intact(outside: &Path) {
        let mut names: Vec<_> = fs::read_dir(outside)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        names.sort();
        assert_eq!(names, ["inner", "sentinel"]);
        assert_eq!(fs::read(outside.join("sentinel")).unwrap(), b"keep");
        assert_eq!(fs::read(outside.join("inner/deep")).unwrap(), b"deep");
    }

    #[test]
    fn scratch_recovery_never_follows_symlinks_or_removes_active_reads() {
        let root = tempfile::tempdir().unwrap();
        let work = root.path().join("work");
        let outside = root.path().join("outside");
        fs::create_dir(&work).unwrap();
        fs::create_dir_all(outside.join("inner")).unwrap();
        let sentinel = outside.join("sentinel");
        fs::write(&sentinel, "keep").unwrap();
        fs::write(outside.join("inner/deep"), "deep").unwrap();
        let path = work.join(".conduit-usage-read");

        // An active read keeps its scratch; a second read waits for none of it.
        let directory = Directory::prepare(&work).unwrap();
        fs::write(path.join("live"), "active").unwrap();
        assert!(
            Directory::prepare(&work).is_err(),
            "an active read must retain its scratch"
        );
        assert_eq!(fs::read_to_string(path.join("live")).unwrap(), "active");
        drop(directory);
        assert!(!path.exists());

        type Plant = fn(&Path, &Path);
        let leftovers: [(&str, Plant); 7] = [
            ("symlink to an outside directory", |p, o| {
                symlink(o, p).unwrap()
            }),
            ("symlink to an outside file", |p, o| {
                symlink(o.join("sentinel"), p).unwrap()
            }),
            ("dangling symlink", |p, o| {
                symlink(o.join("absent"), p).unwrap()
            }),
            ("ordinary file", |p, _| {
                fs::write(p, "unrelated file").unwrap()
            }),
            ("FIFO", |p, _| {
                let c = std::ffi::CString::new(p.as_os_str().as_encoded_bytes()).unwrap();
                assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
            }),
            ("interrupted read's directory", |p, _| {
                fs::create_dir(p).unwrap();
                fs::write(p.join("settings.json"), "{}").unwrap();
            }),
            ("directory holding symlinks to outside", |p, o| {
                fs::create_dir_all(p.join("sub")).unwrap();
                symlink(o, p.join("nested")).unwrap();
                symlink(o.join("sentinel"), p.join("settings.json")).unwrap();
                symlink(o.join("inner"), p.join("sub/inner")).unwrap();
            }),
        ];
        for (name, plant) in leftovers {
            plant(&path, &outside);
            eprintln!("leftover: {name}");
            read_completes(&work);
            read_completes(&work);
            outside_intact(&outside);
        }
        assert_eq!(fs::read_dir(&work).unwrap().count(), 0);
    }
}
