//! The login's guard policy. Only the arguments supply levers and kept observations.
use anyhow::{Result, ensure};
use serde_json::{Map, Value, json};
use std::{
    collections::BTreeMap,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::sync::Mutex;

use crate::{
    AppServerDeadline, ClientTree, Config, Mode, RETIRED_REFUSAL, ReadTimedOut, client_home,
    client_version, read_app_server, resolve_client_home, usage,
};

pub const LIMITS_MEMBER: &str = "io.github.shrav-k.conduit/limits";
pub const ACCEPTED: &str =
    "guard levers accepted: the controller stores them, and the login's next guard ask reads them";
const METHOD: &str = "account/rateLimits/read";
const WINDOW_IDS: [&str; 4] = [
    "codex/codex/300m",
    "codex/codex/10080m",
    "codex/codex/15m",
    "codex/codex-other/60m",
];

pub struct Guard {
    config: Config,
    tree: ClientTree,
    retired: AtomicBool,
    reader: client_version::Cache,
}

impl Guard {
    pub(crate) fn new(config: Config, tree: ClientTree) -> Self {
        Self {
            config,
            tree,
            retired: AtomicBool::new(false),
            reader: Mutex::new(None),
        }
    }

    pub(crate) fn retire(&self) {
        self.retired.store(true, Ordering::SeqCst);
        if let Ok(mut cached) = self.reader.try_lock() {
            *cached = None;
        }
    }

    pub async fn ask(&self, arguments: &Map<String, Value>) -> Result<Value> {
        self.ask_within(arguments, Duration::from_secs(15)).await
    }

    /// The same exchange with a shorter bound for scripted tests.
    pub async fn ask_within(
        &self,
        arguments: &Map<String, Value>,
        budget: Duration,
    ) -> Result<Value> {
        self.ask_with_budgets(arguments, budget, None).await
    }

    /// A separate request budget lets the tests wait for process startup and initialization.
    pub async fn ask_with_budgets(
        &self,
        arguments: &Map<String, Value>,
        budget: Duration,
        request: Option<Duration>,
    ) -> Result<Value> {
        ensure!(!self.retired.load(Ordering::SeqCst), "{RETIRED_REFUSAL}");
        ensure!(
            self.config.mode == Mode::LoginResource,
            "guard hook (configuration): a login Resource is required"
        );
        ensure!(
            self.config.configuration_error.is_none(),
            "guard hook (configuration): configuration refused"
        );
        resolve_client_home(&self.config, false)?;
        let input = Input::read(arguments)?;
        let time = now();
        let policy_only = input.levers["billing"] == "paid-from-first-token"
            && input.levers["paidUsage"] != "allow";
        if policy_only || input.current(time) {
            let report = decide(&input, None, None, Value::Null, time);
            return Ok(result(report, None));
        }
        let home = client_home(&self.config)?;
        let budget = budget.min(Duration::from_secs(15));
        let mut version = None;
        let read = if budget.is_zero() {
            Err(ReadTimedOut.into())
        } else {
            read_app_server(
                &self.config,
                &home,
                &self.tree,
                AppServerDeadline::Guard(budget, request, &self.reader, &mut version),
                METHOD,
                json!({"excludeResetCreditDetails":true}),
                |answer| map_limits(answer, now()),
            )
            .await
        };
        let client = version
            .map(|v| json!({"name":"codex","version":v}))
            .unwrap_or(Value::Null);
        let (mut limits, failed) = match read {
            Ok(limits) => (Some(limits), None),
            Err(error) => (
                None,
                Some(if error.is::<ReadTimedOut>() {
                    "read-timed-out"
                } else {
                    "read-failed"
                }),
            ),
        };
        let report = decide(&input, limits.as_ref(), failed, client.clone(), now());
        if client.is_null() {
            limits = None;
        } else if let Some(limits) = &mut limits {
            limits["client"] = client.clone();
        }
        let mut answer = result(report, limits);
        if failed == Some("read-failed") && client.is_null() {
            answer["content"][0]["text"] = format!(
                "Guard read failed before a verified client was available. {}.",
                client_version::RULE
            )
            .into();
        }
        Ok(answer)
    }
}

/// Controller validation governs the values. The control deliberately takes no session lock.
pub fn control(arguments: &Map<String, Value>) -> Result<&'static str> {
    ensure!(
        arguments
            .keys()
            .all(|key| matches!(key.as_str(), "levers" | "revision"))
            && arguments
                .get("revision")
                .and_then(Value::as_str)
                .is_some_and(|v| !v.is_empty())
            && arguments.get("levers").is_none_or(Value::is_object),
        "set-guard: expected levers and revision only"
    );
    Ok(ACCEPTED)
}

fn result(report: Value, limits: Option<Value>) -> Value {
    let pointer = report["lever"]["pointer"].as_str().unwrap_or("none");
    let mut result = json!({"content":[{"type":"text","text":format!("{}: {}",
        report["reason"].as_str().unwrap(), pointer)}],
        "structuredContent":{"guard":report},"isError":false});
    if let Some(limits) = limits {
        result["_meta"][LIMITS_MEMBER] = limits;
    }
    result
}

struct Input<'a> {
    levers: &'a Value,
    limits: &'a Value,
    previous: &'a Value,
    stale: i64,
}

impl<'a> Input<'a> {
    fn read(arguments: &'a Map<String, Value>) -> Result<Self> {
        let invalid = "guard hook (input): invalid arguments";
        ensure!(arguments.len() == 3, "{invalid}");
        let levers = arguments
            .get("levers")
            .filter(|v| v.is_object())
            .ok_or_else(|| anyhow::anyhow!(invalid))?;
        let limits = arguments
            .get("limits")
            .filter(|v| v.is_object())
            .ok_or_else(|| anyhow::anyhow!(invalid))?;
        let previous = arguments
            .get("previous")
            .filter(|v| v.is_null() || v.is_object())
            .ok_or_else(|| anyhow::anyhow!(invalid))?;
        ensure!(
            ["included", "paid-from-first-token"]
                .iter()
                .any(|v| levers["billing"] == *v)
                && ["allow", "refuse", "refuse-if-possible"]
                    .iter()
                    .any(|v| levers["paidUsage"] == *v)
                && ["hold", "one-trial", "allow"]
                    .iter()
                    .any(|v| levers["whenUnknown"] == *v)
                && !(levers["whenUnknown"] == "allow" && levers["paidUsage"] != "allow")
                && levers.as_object().unwrap().len() == 5,
            "{invalid}"
        );
        let minutes = levers["staleAfterMinutes"]
            .as_i64()
            .filter(|v| (1..=1440).contains(v))
            .ok_or_else(|| anyhow::anyhow!(invalid))?;
        let windows = levers["windows"]
            .as_object()
            .ok_or_else(|| anyhow::anyhow!(invalid))?;
        for (key, thresholds) in windows {
            ensure!(
                window_key(key)
                    && thresholds.as_object().is_some_and(|thresholds| {
                        !thresholds.is_empty()
                            && thresholds.iter().all(|(name, value)| {
                                matches!(name.as_str(), "refuseAt" | "warnAt")
                                    && value.as_f64().is_some_and(|v| v > 0.0 && v <= 100.0)
                            })
                    }),
                "{invalid}"
            );
        }
        ensure!(
            matches!(limits["state"].as_str(), Some("observed" | "unknown"))
                && limits["windows"]
                    .as_array()
                    .is_some_and(|windows| windows.iter().all(|w| {
                        w["id"].as_str().is_some_and(|id| !id.is_empty())
                            && matches!(
                                w["state"].as_str(),
                                Some("allowed" | "warning" | "reached" | "unknown")
                            )
                            && seconds(&w["observedAt"]).is_some()
                            && (w["usedPercent"].is_null()
                                || w["usedPercent"].as_f64().is_some_and(|v| v >= 0.0))
                            && (w["resetsAt"].is_null() || seconds(&w["resetsAt"]).is_some())
                    })),
            "{invalid}"
        );
        Ok(Self {
            levers,
            limits,
            previous,
            stale: minutes * 60,
        })
    }

    fn current(&self, now: i64) -> bool {
        self.limits["state"] == "observed"
            && fresh(&self.limits["newest"], now, self.stale)
            && current_signal(&self.limits["signals"]["usageAllowed"], now, self.stale)
            && (self.levers["paidUsage"] != "refuse-if-possible"
                || current_signal(
                    &self.limits["signals"]["paidUsage"]["possible"],
                    now,
                    self.stale,
                ))
            && self.limits["windows"]
                .as_array()
                .unwrap()
                .iter()
                .all(|w| w["state"] != "unknown" && fresh(w, now, self.stale))
    }
}

fn window_key(key: &str) -> bool {
    key == "default"
        || WINDOW_IDS.contains(&key)
        || key.strip_suffix("/*").is_some_and(|prefix| {
            WINDOW_IDS.iter().any(|id| {
                id.strip_prefix(prefix)
                    .is_some_and(|rest| rest.starts_with('/'))
                    && prefix.split('/').count() <= 2
            })
        })
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

// Parse RFC 3339 offsets and fractional seconds as well as the package's UTC seconds.
// Fractions are rounded down, so a kept value is never treated as younger than it is.
fn seconds(value: &Value) -> Option<i64> {
    let text = value.as_str()?;
    let b = text.as_bytes();
    if b.len() < 20
        || b[4] != b'-'
        || b[7] != b'-'
        || !matches!(b[10], b'T' | b't')
        || b[13] != b':'
        || b[16] != b':'
    {
        return None;
    }
    let number = |start: usize, end: usize| -> Option<i64> {
        let part = text.get(start..end)?;
        part.bytes().all(|c| c.is_ascii_digit()).then_some(())?;
        part.parse().ok()
    };
    let (year, month, day) = (number(0, 4)?, number(5, 7)?, number(8, 10)?);
    let (hour, minute, second) = (number(11, 13)?, number(14, 16)?, number(17, 19)?);
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 60
    {
        return None;
    }
    let year = year - i64::from(month <= 2);
    let era = year.div_euclid(400);
    let y = year - era * 400;
    let m = month + if month > 2 { -3 } else { 9 };
    let days = era * 146097 + y * 365 + y / 4 - y / 100 + (153 * m + 2) / 5 + day - 1 - 719468;
    let mut suffix = &text[19..];
    if let Some(fraction) = suffix.strip_prefix('.') {
        let n = fraction.bytes().take_while(u8::is_ascii_digit).count();
        if n == 0 {
            return None;
        }
        suffix = &fraction[n..];
    }
    let offset = if matches!(suffix, "Z" | "z") {
        0
    } else {
        let b = suffix.as_bytes();
        if b.len() != 6 || !matches!(b[0], b'+' | b'-') || b[3] != b':' {
            return None;
        }
        let h: i64 = suffix.get(1..3)?.parse().ok()?;
        let m: i64 = suffix.get(4..6)?.parse().ok()?;
        if h > 23 || m > 59 {
            return None;
        }
        (h * 3600 + m * 60) * if b[0] == b'+' { 1 } else { -1 }
    };
    Some(days * 86400 + hour * 3600 + minute * 60 + second - offset)
}

fn observation_key(value: &Value) -> Option<(i64, String)> {
    let seconds = seconds(value)?;
    let fraction: String = value
        .as_str()?
        .get(19..)?
        .strip_prefix('.')
        .unwrap_or("")
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    Some((seconds, fraction.trim_end_matches('0').to_owned()))
}

fn fresh(value: &Value, now: i64, stale: i64) -> bool {
    seconds(&value["observedAt"]).is_some_and(|time| now.saturating_sub(time) < stale)
}

fn current_signal(value: &Value, now: i64, stale: i64) -> bool {
    value["value"].is_boolean() && fresh(value, now, stale)
}

fn map_limits(answer: &Value, observed: i64) -> Option<Value> {
    if !answer.is_object() {
        return None;
    }
    let snapshots: Vec<(&str, &Value)> = match answer["rateLimitsByLimitId"].as_object() {
        Some(map) if !map.is_empty() => map.iter().map(|(k, v)| (k.as_str(), v)).collect(),
        _ => answer
            .get("rateLimits")
            .filter(|v| v.is_object())
            .into_iter()
            .map(|v| (v["limitId"].as_str().unwrap_or(""), v))
            .collect(),
    };
    let mut candidates = Vec::new();
    let mut counts = BTreeMap::new();
    let mut omitted = 0;
    for (name, snapshot) in &snapshots {
        for window in [&snapshot["primary"], &snapshot["secondary"]]
            .into_iter()
            .filter(|v| v.is_object())
        {
            let id = match (*name, window["windowDurationMins"].as_f64()) {
                ("codex", Some(300.0)) => WINDOW_IDS[0],
                ("codex", Some(10080.0)) => WINDOW_IDS[1],
                ("codex", Some(15.0)) => WINDOW_IDS[2],
                ("codex_other", Some(60.0)) => WINDOW_IDS[3],
                _ => {
                    omitted += 1;
                    continue;
                }
            };
            *counts.entry(id).or_insert(0) += 1;
            let percent = window["usedPercent"].as_f64().filter(|p| *p >= 0.0);
            candidates.push(json!({"id":id,"windowMinutes":window["windowDurationMins"],
                "usedPercent":percent,"resetsAt":window["resetsAt"].as_i64().and_then(usage::utc),
                "state":if percent.is_some_and(|p| p >= 100.0) {"reached"} else {"allowed"},
                "scope":null}));
        }
    }
    candidates.retain(|window| {
        if counts[window["id"].as_str().unwrap()] > 1 {
            omitted += 1;
            false
        } else {
            true
        }
    });
    // The core member has a bounded count; do not invent a smaller observation.
    if omitted > 64 {
        return None;
    }
    let fields: Vec<&Value> = std::iter::once(answer)
        .chain(snapshots.iter().map(|(_, v)| *v))
        .collect();
    let allowed = if fields.iter().any(|v| v["ordinaryUsageAllowed"] == false) {
        Some(false)
    } else if fields.iter().any(|v| v["ordinaryUsageAllowed"] == true) {
        Some(true)
    } else if snapshots.iter().any(|(_, v)| {
        matches!(
            v["rateLimitReachedType"].as_str(),
            Some(
                "rate_limit_reached"
                    | "workspace_owner_usage_limit_reached"
                    | "workspace_member_usage_limit_reached"
            )
        )
    }) {
        Some(false)
    } else {
        None
    };
    let depleted = |v: &&Value| {
        v["rateLimitReachedType"]
            .as_str()
            .is_some_and(|s| s.ends_with("_credits_depleted"))
    };
    let paid_given = fields.iter().any(|v| {
        v.get("credits").is_some() || v.get("spendControlReached").is_some() || depleted(v)
    });
    let possible = if fields
        .iter()
        .any(|v| v["spendControlReached"] == true || depleted(v))
    {
        Some(false)
    } else if fields
        .iter()
        .any(|v| v["credits"]["hasCredits"] == true || v["credits"]["unlimited"] == true)
    {
        Some(true)
    } else if fields
        .iter()
        .any(|v| v["credits"]["hasCredits"] == false && v["credits"]["unlimited"] == false)
    {
        Some(false)
    } else {
        None
    };
    let mut report = json!({"method":METHOD,"observedAt":usage::utc(observed)?,
        "usageAllowed":allowed,"windows":candidates});
    if paid_given {
        report["paidUsage"] = json!({"possible":possible,"inUse":null,"resetsAt":null});
    }
    if omitted > 0 {
        report["windowsOmitted"] = json!(omitted);
    } else if candidates.is_empty() {
        report["noWindows"] = json!("no-event");
    }
    Some(report)
}

fn threshold<'a>(levers: &'a Value, id: &str, name: &str) -> Option<(String, &'a Value)> {
    let parts: Vec<_> = id.split('/').collect();
    let mut keys = vec![id.to_owned()];
    if parts.len() == 3 {
        keys.push(format!("{}/{}/*", parts[0], parts[1]));
    }
    keys.push(format!("{}/*", parts[0]));
    keys.push("default".into());
    keys.into_iter().find_map(|key| {
        levers["windows"][&key].get(name).map(|v| {
            (
                format!(
                    "/guard/windows/{}/{name}",
                    key.replace('~', "~0").replace('/', "~1")
                ),
                v,
            )
        })
    })
}

fn latest<'a>(windows: impl Iterator<Item = &'a Value>) -> Option<&'a Value> {
    windows.max_by_key(|w| seconds(&w["resetsAt"]).unwrap_or(i64::MAX))
}

fn decide(
    input: &Input<'_>,
    read: Option<&Value>,
    failed: Option<&str>,
    client: Value,
    now: i64,
) -> Value {
    let levers = input.levers;
    let limits = input.limits;
    let signals = &limits["signals"];
    let read_made = read.is_some() || failed.is_some();
    let null_usage = read
        .unwrap_or(&limits["newest"])
        .get("usageAllowed")
        .is_some_and(Value::is_null);
    let current = |signal: &Value| current_signal(signal, now, input.stale);
    let signal = |name: &str| {
        let kept = if name == "usageAllowed" {
            &signals[name]
        } else {
            &signals["paidUsage"][name]
        };
        let given = read.map(|r| {
            if name == "usageAllowed" {
                &r[name]
            } else {
                &r["paidUsage"][name]
            }
        });
        // LGN-010: an explicitly null included-usage observation is no answer.
        if name == "usageAllowed" && null_usage {
            return (Value::Null, Value::Null);
        }
        if let Some(value) = given.filter(|v| v.is_boolean()) {
            return (value.clone(), read.unwrap()["observedAt"].clone());
        }
        if current(kept) {
            (kept["value"].clone(), kept["observedAt"].clone())
        } else {
            (Value::Null, Value::Null)
        }
    };
    let (allowed, allowed_at) = signal("usageAllowed");
    let (possible, possible_at) = signal("possible");
    let (in_use, _) = signal("inUse");
    let paid = json!({"possible":possible,"inUse":in_use,
        "resetsAt":if read.is_some_and(|r| r.get("paidUsage").is_some()) {
            read.unwrap()["paidUsage"]["resetsAt"].clone()
        } else if current(&signals["paidUsage"]["possible"]) {
            signals["paidUsage"]["possible"]["resetsAt"].clone()
        } else if current(&signals["paidUsage"]["inUse"]) {
            signals["paidUsage"]["inUse"]["resetsAt"].clone()
        } else {Value::Null}});
    let windows: Vec<&Value> = if let Some(read) = read {
        read["windows"].as_array().unwrap().iter().collect()
    } else {
        limits["windows"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|w| w["state"] != "unknown" && fresh(w, now, input.stale))
            .collect()
    };
    let mut times = vec![allowed_at, possible_at];
    if let Some(read) = read {
        times.push(read["observedAt"].clone());
    } else {
        if fresh(&limits["newest"], now, input.stale) {
            times.push(limits["newest"]["observedAt"].clone());
        }
        times.extend(windows.iter().map(|w| w["observedAt"].clone()));
    }
    let oldest = times
        .iter()
        .filter(|v| seconds(v).is_some())
        .min_by_key(|v| observation_key(v));
    let remaining = (input.stale
        - oldest
            .and_then(seconds)
            .map_or(0, |time| (now - time).max(0)))
    .clamp(1, 604800);
    let mut report = json!({"allow":true,"reason":"within-levers","lever":null,"window":null,
        "paidUsage":paid,"cannotTell":null,"lifts":null,
        "observedAt":oldest,
        "source":{"client":client,"method":if read_made {METHOD} else {"limits"}},
        "validForSeconds":remaining,"singleUse":false});
    let lever = |name: &str| json!({"pointer":format!("/guard/{name}"),"value":levers[name]});
    if levers["billing"] == "paid-from-first-token" && levers["paidUsage"] != "allow" {
        report["reason"] = json!("paid-from-first-token");
        report["lever"] = lever("billing");
        report["lifts"] = json!("lever-change");
        report["observedAt"] = Value::Null;
        report["source"] = json!({"client":null,"method":"levers"});
        report["validForSeconds"] = json!(input.stale);
    } else if !null_usage && levers["paidUsage"] == "refuse-if-possible" && possible == true {
        report["reason"] = json!("paid-possible");
        report["lever"] = lever("paidUsage");
        report["lifts"] = json!("newer-report");
    } else {
        let reached = latest(windows.iter().copied().filter(|w| w["state"] == "reached"));
        let refused = latest(windows.iter().copied().filter(|w| {
            threshold(levers, w["id"].as_str().unwrap_or(""), "refuseAt").is_some_and(|(_, v)| {
                w["usedPercent"]
                    .as_f64()
                    .zip(v.as_f64())
                    .is_some_and(|(used, at)| used >= at)
            })
        }));
        let warning = latest(windows.iter().copied().filter(|w| {
            threshold(levers, w["id"].as_str().unwrap_or(""), "warnAt").is_some_and(|(_, v)| {
                w["usedPercent"]
                    .as_f64()
                    .zip(v.as_f64())
                    .is_some_and(|(used, at)| used >= at)
            })
        }));
        let omitted = read.unwrap_or(&limits["newest"])["windowsOmitted"]
            .as_u64()
            .unwrap_or(0)
            > 0;
        let unknown = allowed.is_null()
            || (levers["paidUsage"] == "refuse-if-possible" && possible.is_null())
            || (levers["windows"]["default"].get("refuseAt").is_some() && omitted)
            || failed.is_some();
        let mut selected = None;
        if !null_usage && levers["paidUsage"] != "allow" && (allowed == false || reached.is_some())
        {
            report["reason"] = json!("included-spent");
            report["lever"] = lever("paidUsage");
            report["lifts"] = json!("newer-report");
            selected = reached;
        } else if let Some(window) = refused.filter(|_| !null_usage) {
            report["reason"] = json!("threshold");
            let (pointer, value) =
                threshold(levers, window["id"].as_str().unwrap(), "refuseAt").unwrap();
            report["lever"] = json!({"pointer":pointer,"value":value});
            report["lifts"] = json!("newer-report");
            selected = Some(window);
        } else if unknown {
            report["reason"] = json!("cannot-tell");
            report["lever"] = lever("whenUnknown");
            let stale = (allowed.is_null()
                && signals["usageAllowed"]["value"].is_boolean()
                && !current(&signals["usageAllowed"]))
                || (levers["paidUsage"] == "refuse-if-possible"
                    && possible.is_null()
                    && signals["paidUsage"]["possible"]["value"].is_boolean()
                    && !current(&signals["paidUsage"]["possible"]));
            report["cannotTell"] =
                json!(failed.unwrap_or(if stale { "stale" } else { "not-reported" }));
            let spell = read
                .filter(|r| r["usageAllowed"].is_boolean())
                .map(|r| &r["observedAt"])
                .into_iter()
                .chain(
                    signals["usageAllowed"]
                        .get("observedAt")
                        .filter(|_| signals["usageAllowed"]["value"].is_boolean()),
                )
                .filter(|v| seconds(v).is_some())
                .max_by_key(|v| observation_key(v));
            report["observedAt"] = json!(spell);
            let previous_failed = input.previous["reason"] == "cannot-tell"
                && matches!(
                    input.previous["cannotTell"].as_str(),
                    Some("read-failed" | "read-timed-out")
                );
            let repeated = input.previous["reason"] == "cannot-tell"
                && input.previous["lever"]["value"] == "one-trial"
                && input.previous["observedAt"] == report["observedAt"];
            let trial = levers["whenUnknown"] == "one-trial" && !repeated;
            let allow = trial || levers["whenUnknown"] == "allow";
            report["lifts"] = if allow {
                Value::Null
            } else {
                json!("newer-report")
            };
            report["singleUse"] = json!(trial);
            report["validForSeconds"] = json!(if trial {
                0
            } else if levers["whenUnknown"] == "allow"
                || (levers["whenUnknown"] == "hold" && failed.is_some() && !previous_failed)
            {
                60
            } else {
                input.stale
            });
        } else if let Some(window) = warning {
            report["reason"] = json!("warning");
            let (pointer, value) =
                threshold(levers, window["id"].as_str().unwrap(), "warnAt").unwrap();
            report["lever"] = json!({"pointer":pointer,"value":value});
            selected = Some(window);
        }
        if let Some(window) = selected {
            report["window"] = json!({"id":window["id"],"usedPercent":window["usedPercent"],"resetsAt":window["resetsAt"]});
            if !report["lifts"].is_null()
                && let Some(reset) = seconds(&window["resetsAt"])
            {
                report["lifts"] = json!("at-time");
                report["validForSeconds"] = json!((reset - now).clamp(1, 604800));
            }
        }
    }
    report["allow"] = json!(report["lifts"].is_null());
    report
}
