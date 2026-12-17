//! The login's guard policy. Only the arguments supply levers and kept observations.
#[path = "../../../conduitd/crates/controller/src/included.rs"]
mod included;
use anyhow::{Result, ensure};
use included::{observation_key, seconds, threshold};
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

/// The scripted worker can supply a raw App Server answer and its observation
/// time. It still goes through the guard's decoder, decision and result mapping.
#[derive(Clone, Copy, Debug)]
pub struct ScriptedReader {
    pub now: i64,
    pub version: &'static str,
    pub read: fn() -> Result<(Value, i64)>,
}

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
        let margins = arguments.get("roleMargins");
        let crossing = arguments.get("crossing");
        let scripted = self
            .config
            .scripted_reader
            .filter(|_| self.config.scripted_limits);
        let clock = || scripted.map_or_else(now, |reader| reader.now);
        let time = clock();
        let policy_only = input.levers["billing"] == "paid-from-first-token"
            && input.levers["paidUsage"] != "allow";
        if crossing.is_none()
            && (policy_only
                || (self.config.scripted_limits && margins.is_none() && input.current(time)))
        {
            let report = decide(&input, None, None, Value::Null, time);
            return Ok(result(report, None));
        }
        let home = client_home(&self.config)?;
        let budget = budget.min(Duration::from_secs(15));
        let mut version = None;
        let read = if budget.is_zero() {
            Err(ReadTimedOut.into())
        } else if let Some(reader) = scripted {
            version = Some(reader.version.to_owned());
            (reader.read)().and_then(|(answer, observed)| {
                map_limits(&answer, observed, true)
                    .ok_or_else(|| anyhow::anyhow!("guard hook (read): invalid scripted answer"))
            })
        } else {
            read_app_server(
                &self.config,
                &home,
                &self.tree,
                AppServerDeadline::Guard(budget, request, &self.reader, &mut version),
                METHOD,
                json!({"excludeResetCreditDetails":true}),
                |answer| map_limits(answer, now(), self.config.scripted_limits),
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
        let checked_at = clock();
        let report = if crossing.is_some() {
            included_report(
                &input,
                limits.as_ref(),
                failed,
                client.clone(),
                checked_at,
                crossing,
            )
        } else {
            decide(&input, limits.as_ref(), failed, client.clone(), checked_at)
        };
        if client.is_null() {
            limits = None;
        } else if let Some(limits) = &mut limits {
            limits["client"] = client.clone();
        }
        let verdicts = margins
            .map(|rows| role_margins(rows, limits.as_ref(), input.levers, checked_at))
            .transpose()?;
        let mut answer = result(report, limits);
        if let Some(verdicts) = verdicts {
            answer["structuredContent"]["roleMargins"] = verdicts;
        }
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

// Project the one fresh read into the same decision as the writer. A
// concurrent close can still veto this answer at the writer.
fn included_report(
    input: &Input<'_>,
    read: Option<&Value>,
    failed: Option<&str>,
    client: Value,
    now: i64,
    crossing: Option<&Value>,
) -> Value {
    let read = read.unwrap_or(&Value::Null);
    let paid = &read["paidUsage"];
    let mut report = json!({"allow":false,"reason":"cannot-tell","lever":null,"window":null,
        "paidUsage":{"possible":paid["possible"],"inUse":paid["inUse"],"resetsAt":paid["resetsAt"]},
        "cannotTell":null,"lifts":null,"observedAt":read["observedAt"],
        "source":{"client":client,"method":METHOD},"validForSeconds":60,"singleUse":false});
    let ledger = included::Ledger {
        read,
        report: None,
        crossing,
        sequence: Some(1),
        confirming: true,
        latest: vec![],
    };
    let selected = match included::decide(
        ledger,
        included::Role::default(),
        input.levers,
        (now, String::new()),
    ) {
        Ok(warning) => {
            report["allow"] = json!(true);
            if warning.is_some() {
                report["reason"] = json!("warning");
                report["singleUse"] = json!(true);
                report["validForSeconds"] = json!(0);
            } else {
                report["reason"] = json!("within-levers");
                let until = read["windows"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .chain([paid])
                    .filter_map(|w| seconds(&w["resetsAt"]))
                    .min()
                    .unwrap();
                report["validForSeconds"] =
                    json!((until.min(seconds(&read["observedAt"]).unwrap() + 60) - now).max(1));
            }
            warning
        }
        Err(hold) => {
            report["lifts"] = json!("newer-report");
            match hold.reason {
                "included-spent" | "paid-in-use" => {
                    report["reason"] = json!(hold.reason);
                    report["lever"] =
                        json!({"pointer":"/guard/paidUsage","value":input.levers["paidUsage"]});
                }
                "threshold" => report["reason"] = json!("threshold"),
                _ => {
                    report["cannotTell"] = json!(failed.unwrap_or("not-reported"));
                    report["lever"] = json!({"pointer":"/guard/whenUnknown","value":"hold"});
                }
            }
            hold.window
        }
    };
    if let Some(w) = selected {
        report["window"] =
            json!({"id":w["id"],"resetsAt":w["resetsAt"],"usedPercent":w["usedPercent"]});
        if report["lever"].is_null() {
            let name = if report["allow"] == true {
                "warnAt"
            } else {
                "refuseAt"
            };
            let (pointer, value) =
                threshold(input.levers, w["id"].as_str().unwrap(), name).unwrap();
            report["lever"] = json!({"pointer":pointer,"value":value});
        }
        if report["reason"] != "cannot-tell" && report["allow"] == false {
            report["lifts"] = json!("at-time");
            report["validForSeconds"] =
                json!((seconds(&w["resetsAt"]).unwrap() - now).clamp(1, 604800));
        }
    }
    report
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
        ensure!(
            arguments.len()
                == 3 + usize::from(arguments.contains_key("roleMargins"))
                    + usize::from(arguments.contains_key("crossing")),
            "{invalid}"
        );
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
        // Only the newest member can answer. Historical non-null signals are
        // for inspection, even when the timestamps of two records tie.
        let latest = &self.limits["newest"];
        let paid = &latest["paidUsage"];
        self.stale > 60
            && self.previous["reason"] != "warning"
            && self.limits["state"] == "observed"
            && fresh(latest, now, self.stale)
            && current_signal(&self.limits["signals"]["usageAllowed"], now, self.stale)
            && (latest["usageAllowed"].is_null()
                || ((self.levers["paidUsage"] != "refuse-if-possible"
                    || paid["possible"].is_boolean())
                    && !expired(&paid["resetsAt"], now)
                    && self.limits["windows"].as_array().unwrap().iter().all(|w| {
                        w["invocation"] == latest["invocation"]
                            && w["observedAt"] == latest["observedAt"]
                            && w["state"] != "unknown"
                            && !expired(&w["resetsAt"], now)
                    })))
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

fn fresh(value: &Value, now: i64, stale: i64) -> bool {
    seconds(&value["observedAt"])
        .is_some_and(|time| time <= now && now.saturating_sub(time) < stale)
}

fn current_signal(value: &Value, now: i64, stale: i64) -> bool {
    value["value"].is_boolean() && fresh(value, now, stale)
}

fn expired(reset: &Value, now: i64) -> bool {
    !reset.is_null() && seconds(reset).is_none_or(|time| time <= now)
}

pub(super) fn closing_limits(answer: &Value, version: &str, scripted: bool) -> Option<Value> {
    let mut limits = map_limits(answer, now(), scripted)?;
    limits["client"] = json!({"name":"codex","version":version});
    Some(limits)
}

fn map_limits(answer: &Value, observed: i64, scripted: bool) -> Option<Value> {
    // A bad window can prevent a start, but cannot erase an independent
    // direct denial. Never synthesize permission from a partial response.
    map_windows(answer, observed, scripted).or_else(|| {
        let paid = scripted && answer["paidUsage"]["inUse"] == true;
        if answer["ordinaryUsageAllowed"] != false && !paid {
            return None;
        }
        let mut read = json!({"method":METHOD,"observedAt":usage::utc(observed)?,
            "usageAllowed":answer["ordinaryUsageAllowed"].as_bool(),
            "windows":[],"noWindows":"read-failed"});
        if paid {
            read["paidUsage"] = json!({"possible":answer["paidUsage"]["possible"].as_bool(),
                "inUse":true,"resetsAt":answer["paidUsage"]["resetsAt"].as_i64().and_then(usage::utc)});
        }
        Some(read)
    })
}

fn map_windows(answer: &Value, observed: i64, scripted: bool) -> Option<Value> {
    if answer.as_object()?.is_empty() {
        return None;
    }
    let mut conflict = None;
    let snapshots: Vec<_> = match &answer["rateLimitsByLimitId"] {
        Value::Object(map) if !map.is_empty() => {
            if let Some(mirror) = answer.get("rateLimits").filter(|v| !v.is_null()) {
                let id = mirror["limitId"].as_str().unwrap_or("codex");
                let bucket = map.get(id)?;
                if ["primary", "secondary", "scope"]
                    .iter()
                    .any(|key| mirror[key] != bucket[key])
                {
                    conflict = Some(id);
                }
            }
            map.iter().map(|(k, v)| (k.as_str(), v)).collect()
        }
        Value::Object(_) | Value::Null => match &answer["rateLimits"] {
            Value::Null => vec![],
            v => vec![(v["limitId"].as_str().unwrap_or("codex"), v)],
        },
        _ => return None,
    };
    let mut candidates = Vec::new();
    let mut counts = BTreeMap::new();
    let mut omitted = 0;
    let mut ordinary = false;
    for (name, snapshot) in snapshots {
        snapshot.as_object()?;
        if !snapshot["limitId"].is_null() && snapshot["limitId"] != name {
            return None;
        }
        let mut found = false;
        for window in [&snapshot["primary"], &snapshot["secondary"]]
            .into_iter()
            .filter(|v| !v.is_null())
        {
            window.as_object()?;
            found = true;
            // Retain the safe fixed ID for the diagnostic, never a raw scope.
            let unknown = conflict == Some(name)
                || !window["scope"].is_null()
                || !snapshot["scope"].is_null();
            let id = match (name, window["windowDurationMins"].as_u64()) {
                ("codex", Some(300)) => WINDOW_IDS[0],
                ("codex", Some(10080)) => WINDOW_IDS[1],
                ("codex", Some(15)) => WINDOW_IDS[2],
                ("codex_other", Some(60)) => WINDOW_IDS[3],
                _ => {
                    omitted += 1;
                    continue;
                }
            };
            ordinary |= name == "codex";
            *counts.entry(id).or_insert(0) += 1;
            let percent = window["usedPercent"]
                .as_f64()
                .filter(|p| !unknown && *p >= 0.0);
            candidates.push(json!({"id":id,"windowMinutes":window["windowDurationMins"],
                "usedPercent":percent,"resetsAt":window["resetsAt"].as_i64().and_then(usage::utc),
                "state":if percent.is_some_and(|p| p >= 100.0) {"reached"} else {"allowed"},
                "scope":if unknown { Some("unknown") } else { None }}));
        }
        if !found {
            return None;
        }
    }
    candidates.retain(|window| {
        let duplicate = counts[window["id"].as_str().unwrap()] > 1;
        if duplicate {
            omitted += 1;
        }
        !duplicate
    });
    if omitted > 64 || (!ordinary && !candidates.is_empty()) {
        return None;
    }
    let mut report = json!({"method":METHOD,"observedAt":usage::utc(observed)?,
        "usageAllowed":answer["ordinaryUsageAllowed"].as_bool(),"windows":candidates});
    // 0.177.3 has no fields with these meanings. Only the scripted
    // App Server implements the direct, independently nullable signals.
    let paid = &answer["paidUsage"];
    if scripted
        && ["possible", "inUse", "resetsAt"]
            .iter()
            .any(|k| paid.get(k).is_some())
    {
        let reset = if paid["resetsAt"].is_null() {
            None
        } else {
            Some(usage::utc(paid["resetsAt"].as_i64()?)?)
        };
        report["paidUsage"] = json!({"possible":paid["possible"].as_bool(),
            "inUse":paid["inUse"].as_bool(),"resetsAt":reset});
    }
    if omitted > 0 {
        report["windowsOmitted"] = json!(omitted);
    } else if candidates.is_empty() {
        report["noWindows"] = json!("no-event");
    }
    Some(report)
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
    if included::profile(input.levers) {
        return included_report(input, read, failed, client, now, None);
    }
    let levers = input.levers;
    let limits = input.limits;
    let signals = &limits["signals"];
    let read_made = read.is_some() || failed.is_some();
    let observation = if failed.is_some() {
        &Value::Null
    } else {
        read.unwrap_or(&limits["newest"])
    };
    let allowed = &observation["usageAllowed"];
    let null_usage = !allowed.is_boolean();
    let paid = &observation["paidUsage"];
    let possible = &paid["possible"];
    let current = |signal: &Value| current_signal(signal, now, input.stale);
    let windows: Vec<_> = read.unwrap_or(limits)["windows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|_| failed.is_none())
        .collect();
    let oldest = &observation["observedAt"];
    let remaining = seconds(oldest)
        .map_or(input.stale, |time| input.stale - (now - time))
        .clamp(1, 604800);
    let mut report = json!({"allow":true,"reason":"within-levers","lever":null,"window":null,
        "paidUsage":{"possible":possible,"inUse":paid["inUse"],"resetsAt":paid["resetsAt"]},"cannotTell":null,"lifts":null,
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
    } else if allowed == true && paid["inUse"] == true {
        report["reason"] = json!("paid-in-use");
        report["lever"] = lever("paidUsage");
        report["lifts"] = json!("newer-report");
    } else if allowed == true && levers["paidUsage"] == "refuse-if-possible" && possible == true {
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
        let incomplete = windows.iter().copied().find(|w| {
            w["state"] == "unknown"
                || !w["usedPercent"].is_number()
                || !w["scope"].is_null()
                || !w["id"].as_str().is_some_and(|id| WINDOW_IDS.contains(&id))
                || seconds(&w["resetsAt"]).is_none_or(|reset| reset <= now)
        });
        let unknown = null_usage
            || (levers["paidUsage"] == "refuse-if-possible" && !possible.is_boolean())
            || expired(&paid["resetsAt"], now)
            || omitted
            || windows.is_empty()
            || !fresh(observation, now, input.stale)
            || incomplete.is_some();
        let mut selected = None;
        if !null_usage && levers["paidUsage"] != "allow" && (allowed == false || reached.is_some())
        {
            report["reason"] = json!("included-spent");
            report["lever"] = lever("paidUsage");
            report["lifts"] = json!("newer-report");
            selected = reached.or(incomplete);
        } else if let Some(window) = refused.filter(|_| !null_usage) {
            report["reason"] = json!("threshold");
            let (pointer, value) =
                threshold(levers, window["id"].as_str().unwrap(), "refuseAt").unwrap();
            report["lever"] = json!({"pointer":pointer,"value":value});
            report["lifts"] = json!("newer-report");
            selected = Some(window);
        } else if unknown {
            selected = incomplete;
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
            report["singleUse"] = json!(true);
            report["validForSeconds"] = json!(0);
            selected = Some(window);
        } else {
            // Never let a reusable permission run beyond any reported reset.
            for reset in windows
                .iter()
                .map(|w| &w["resetsAt"])
                .chain([&paid["resetsAt"]])
            {
                if let Some(end) = seconds(reset) {
                    report["validForSeconds"] =
                        json!(report["validForSeconds"].as_i64().unwrap().min(end - now));
                }
            }
        }
        if let Some(window) = selected {
            report["window"] = json!({"id":window["id"],"usedPercent":window["usedPercent"],"resetsAt":window["resetsAt"]});
            if report["reason"] != "cannot-tell"
                && !report["lifts"].is_null()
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

// A row's position is its opaque identity for this ask alone. The last pair
// is provisional. A reversal must not evict even the oldest good observation.
fn role_margins(rows: &Value, read: Option<&Value>, levers: &Value, now: i64) -> Result<Value> {
    const INVALID: &str = "guard hook (input): invalid window pairs under IMP-013";
    let rows = rows
        .as_array()
        .filter(|r| r.len() <= 64)
        .ok_or_else(|| anyhow::anyhow!(INVALID))?;
    let mut answers = Vec::with_capacity(rows.len());
    for row in rows {
        let (_, discard) = included::margin(row).ok_or_else(|| anyhow::anyhow!(INVALID))?;
        let ledger = included::Ledger {
            read: read.unwrap_or(&Value::Null),
            report: None,
            crossing: None,
            sequence: Some(1),
            confirming: true,
            latest: vec![],
        };
        let role = included::Role {
            rows: vec![(row, false)],
            ..Default::default()
        };
        let hold = included::decide(ledger, role, levers, (now, String::new()))
            .is_err_and(|h| h.reason == included::MARGIN);
        answers.push(json!({"hold":hold,"discardLast":discard}));
    }
    Ok(Value::Array(answers))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn included_turn_needs_a_fresh_true_and_all_windows_below_refusal() {
        let levers = json!({"billing":"included","paidUsage":"refuse","whenUnknown":"hold","staleAfterMinutes":1,
            "windows":{"default":{"warnAt":80,"refuseAt":90}}});
        let input = Input {
            levers: &levers,
            limits: &Value::Null,
            previous: &Value::Null,
            stale: 60,
        };
        let now = 1_800_000_000;
        for case in [
            "ordinary", "missing", "null", "denied", "string", "scope", "second", "stale",
            "future", "reset", "credits",
        ] {
            let mut raw = json!({"ordinaryUsageAllowed":true,"rateLimitsByLimitId":{"codex":{
                "primary":{"windowDurationMins":300,"usedPercent":15,"resetsAt":now+120},
                "secondary":{"windowDurationMins":10080,"usedPercent":89,"resetsAt":now+300},
                "credits":{"hasCredits":true,"unlimited":true},"rateLimitReachedType":"workspace_credits_depleted"
            }}});
            let mut observed = now;
            let second = &mut raw["rateLimitsByLimitId"]["codex"]["secondary"];
            match case {
                "missing" => {
                    raw.as_object_mut().unwrap().remove("ordinaryUsageAllowed");
                }
                "null" => raw["ordinaryUsageAllowed"] = Value::Null,
                "denied" => raw["ordinaryUsageAllowed"] = json!(false),
                "string" => raw["ordinaryUsageAllowed"] = json!("true"),
                "scope" => second["scope"] = json!("unknown"),
                "second" => second["usedPercent"] = json!(90),
                "reset" => second["resetsAt"] = json!(now),
                "stale" => observed -= 60,
                "future" => observed += 1,
                "credits" => raw["paidUsage"] = json!({"inUse":true}),
                _ => {}
            }
            let read = map_limits(&raw, observed, case == "credits").unwrap();
            let report = decide(&input, Some(&read), None, Value::Null, now);
            assert_eq!(report["allow"], case == "ordinary", "{case}");
            if case == "second" {
                assert_eq!(report["window"]["id"], "codex/codex/10080m");
            }
            if case == "ordinary" {
                assert!(read.get("paidUsage").is_none());
            }
        }
    }
}

#[cfg(test)]
mod verify_v35g {
    use super::*;

    fn policy(raw: &Value) -> Value {
        let levers = json!({"billing":"included","paidUsage":"refuse","whenUnknown":"hold",
        "staleAfterMinutes":1,"windows":{"default":{"warnAt":80,"refuseAt":90}}});
        let input = Input {
            levers: &levers,
            limits: &Value::Null,
            previous: &Value::Null,
            stale: 60,
        };
        let at = 1800000000;
        let Some(read) = map_limits(raw, at, false) else {
            return json!({"allow":false,"reason":"invalid"});
        };
        decide(&input, Some(&read), None, Value::Null, at)
    }
    fn raw() -> Value {
        json!({"ordinaryUsageAllowed":true,"rateLimitsByLimitId":{"codex":{
         "primary":{"usedPercent":25,"windowDurationMins":300,"resetsAt":1800000300}}}})
    }
    #[test]
    fn verify_mirror_scope() {
        let mut report = raw();
        assert_eq!(policy(&report)["allow"], true);
        report["rateLimits"] = report["rateLimitsByLimitId"]["codex"].clone();
        report["rateLimits"]["scope"] = json!("unknown");
        assert_eq!(
            policy(&report)["allow"],
            false,
            "conflicting snapshot scope"
        );
    }
    #[test]
    fn verify_known_window_on_bad_scope() {
        let mut report = raw();
        report["rateLimitsByLimitId"]["codex"]["primary"]["scope"] = json!("unknown");
        let result = policy(&report);
        assert_eq!(result["allow"], false);
        assert_eq!(
            result["window"]["id"], "codex/codex/300m",
            "lost recognizable deciding window, reason {}",
            result["reason"]
        );
    }
    #[test]
    fn verify_crossing_with_empty_bucket() {
        let mut report = raw();
        report["ordinaryUsageAllowed"] = json!(false);
        report["rateLimitsByLimitId"]["codex_other"] = json!({"primary":null,"secondary":null});
        let close = closing_limits(&report, "0.177.3", false);
        assert_eq!(
            close.as_ref().and_then(|r| r["usageAllowed"].as_bool()),
            Some(false),
            "dropped direct denial on close"
        );
    }
    #[test]
    fn verify_crossing_with_mirror_conflict() {
        let mut report = raw();
        report["ordinaryUsageAllowed"] = json!(false);
        report["rateLimits"] = report["rateLimitsByLimitId"]["codex"].clone();
        report["rateLimits"]["primary"]["usedPercent"] = json!(96);
        let close = closing_limits(&report, "0.177.3", false);
        assert_eq!(
            close.as_ref().and_then(|r| r["usageAllowed"].as_bool()),
            Some(false),
            "dropped direct denial on close"
        );
    }
}

#[cfg(test)]
#[test]
fn guard_crossing_requires_a_later_epoch_on_each_window() {
    let old = json!({"windows":[
        {"id":"codex/codex/300m","resetsAt":"2026-11-21T14:00:00Z"},
        {"id":"codex/codex/10080m","resetsAt":"2026-11-21T15:00:00Z"}]});
    let mut read = json!({"observedAt":"2026-11-21T15:01:00Z",
        "windows":[{"id":"codex/codex/300m","resetsAt":"2026-11-21T19:00:00Z"}]});
    for case in ["missing", "same", "early", "later"] {
        if case != "missing" {
            read["windows"].as_array_mut().unwrap().truncate(1);
            read["windows"].as_array_mut().unwrap().push(json!({"id":"codex/codex/10080m",
                "resetsAt":if case=="same" {"2026-11-21T15:00:00Z"} else {"2026-11-28T15:00:00Z"}}));
        }
        read["observedAt"] = json!(if case == "early" {
            "2026-11-21T14:59:59Z"
        } else {
            "2026-11-21T15:01:00Z"
        });
        read["usageAllowed"] = json!(true);
        for w in read["windows"].as_array_mut().unwrap() {
            w["usedPercent"] = json!(20);
            w["windowMinutes"] = json!(300);
        }
        let time = observation_key(&read["observedAt"]).unwrap();
        let ledger = included::Ledger {
            read: &read,
            report: None,
            crossing: Some(&old),
            sequence: Some(1),
            confirming: true,
            latest: vec![],
        };
        let ruling = included::decide(
            ledger,
            Default::default(),
            &json!({"windows":{"default":{"refuseAt":90}}}),
            time,
        );
        assert_eq!(ruling.is_ok(), case == "later", "{case}");
        if let Err(hold) = ruling {
            assert_eq!(hold.window.is_some(), case == "early");
            if case == "early" {
                assert_eq!(hold.window.unwrap()["id"], "codex/codex/10080m");
            }
        }
    }
}
