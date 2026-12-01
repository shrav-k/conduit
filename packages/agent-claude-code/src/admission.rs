//! The login's pure admission decision, with an optional read joined by usage_read.
use serde_json::{Value, json};
use std::time::{SystemTime, UNIX_EPOCH};

pub const UNREADABLE: &str = "Cannot read admission input.";
pub const CONTROL_TEXT: &str = "Usage levers accepted; this implementation stores no values.";

fn keys(value: &Value, required: &[&str], optional: &[&str]) -> bool {
    value.as_object().is_some_and(|object| {
        required.iter().all(|key| object.contains_key(*key))
            && object
                .keys()
                .all(|key| required.contains(&key.as_str()) || optional.contains(&key.as_str()))
    })
}
fn word(value: &Value, words: &[&str]) -> bool {
    value.as_str().is_some_and(|value| words.contains(&value))
}
fn window_id(id: &str) -> bool {
    matches!(
        id,
        "claude/all/300m" | "claude/all/10080m" | "claude/opus/10080m" | "claude/sonnet/10080m"
    )
}
fn window_key(key: &str) -> bool {
    window_id(key)
        || matches!(
            key,
            "default" | "claude/*" | "claude/all/*" | "claude/opus/*" | "claude/sonnet/*"
        )
}
fn levers_readable(v: &Value) -> bool {
    keys(
        v,
        &[
            "billing",
            "paidUsage",
            "whenUnknown",
            "staleAfterMinutes",
            "usageRead",
            "windows",
        ],
        &[],
    ) && word(&v["billing"], &["included", "paid-from-first-token"])
        && word(&v["paidUsage"], &["allow", "refuse", "refuse-if-possible"])
        && word(&v["whenUnknown"], &["refuse", "one-trial", "admit"])
        && (v["whenUnknown"] != "admit" || v["paidUsage"] == "allow")
        && v["staleAfterMinutes"]
            .as_f64()
            .is_some_and(|s| (1.0..=1440.0).contains(&s) && s.fract() == 0.0)
        && word(&v["usageRead"], &["never", "when-stale"])
        && v["windows"].as_object().is_some_and(|windows| {
            windows.iter().all(|(key, thresholds)| {
                window_key(key)
                    && keys(thresholds, &[], &["warnAt", "refuseAt"])
                    && thresholds.as_object().is_some_and(|t| {
                        !t.is_empty()
                            && t.values()
                                .all(|v| v.as_f64().is_some_and(|n| n > 0.0 && n <= 100.0))
                    })
            })
        })
}

// RFC 3339, including offsets and fractional seconds. Compare instants, not strings.
pub(crate) fn instant(v: &Value) -> Option<f64> {
    let s = v.as_str()?;
    let b = s.as_bytes();
    if b.len() < 20
        || b[4] != b'-'
        || b[7] != b'-'
        || !matches!(b[10], b'T' | b't')
        || b[13] != b':'
        || b[16] != b':'
    {
        return None;
    }
    let number = |a: usize, z: usize| -> Option<i64> {
        let bytes = b.get(a..z)?;
        bytes.iter().all(u8::is_ascii_digit).then_some(())?;
        std::str::from_utf8(bytes).ok()?.parse().ok()
    };
    let year = number(0, 4)?;
    let month = number(5, 7)?;
    let day = number(8, 10)?;
    let hour = number(11, 13)?;
    let minute = number(14, 16)?;
    let second = number(17, 19)?;
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if leap {
                29
            } else {
                28
            }
        }
        _ => return None,
    };
    if !(1..=days).contains(&day) || hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    let mut end = 19;
    let mut fraction = 0.0;
    if b.get(end) == Some(&b'.') {
        end += 1;
        let start = end;
        while b.get(end).is_some_and(u8::is_ascii_digit) {
            end += 1;
        }
        if end == start {
            return None;
        }
        fraction = s.get(19..end)?.parse::<f64>().ok()?;
    }
    let offset = match b.get(end)? {
        b'Z' | b'z' if end + 1 == b.len() => 0,
        b'+' | b'-' if end + 6 == b.len() && b[end + 3] == b':' => {
            let h = number(end + 1, end + 3)?;
            let m = number(end + 4, end + 6)?;
            if h > 23 || m > 59 {
                return None;
            }
            (h * 3600 + m * 60) * if b[end] == b'+' { 1 } else { -1 }
        }
        _ => return None,
    };
    let year = year - i64::from(month <= 2);
    let era = year.div_euclid(400);
    let y = year - era * 400;
    let m = month + if month > 2 { -3 } else { 9 };
    let doy = (153 * m + 2) / 5 + day - 1;
    let doe = y * 365 + y / 4 - y / 100 + doy;
    Some(
        ((era * 146097 + doe - 719468) * 86400 + hour * 3600 + minute * 60 + second - offset)
            as f64
            + fraction,
    )
}
fn nullable_time(v: &Value) -> bool {
    v.is_null() || instant(v).is_some()
}
fn observation(v: &Value) -> bool {
    instant(&v["observedAt"]).is_some()
        && v["source"].is_string()
        && v["instance"].is_object()
        && v["invocation"].is_string()
}
fn signal_readable(v: &Value, paid: bool) -> bool {
    let required = if paid {
        vec![
            "value",
            "observedAt",
            "source",
            "instance",
            "invocation",
            "resetsAt",
        ]
    } else {
        vec!["value", "observedAt", "source", "instance", "invocation"]
    };
    keys(v, &required, &[])
        && v["value"].is_boolean()
        && observation(v)
        && (!paid || (v.get("resetsAt").is_some() && nullable_time(&v["resetsAt"])))
}
fn report_readable(v: &Value) -> bool {
    if !keys(
        v,
        &[
            "admit",
            "reason",
            "lever",
            "window",
            "paidUsage",
            "cannotTell",
            "lifts",
            "observedAt",
            "source",
            "validForSeconds",
            "singleUse",
        ],
        &[],
    ) || !v["admit"].is_boolean()
        || !v["singleUse"].is_boolean()
        || !word(
            &v["reason"],
            &[
                "within-levers",
                "warning",
                "cannot-tell",
                "included-spent",
                "paid-in-use",
                "paid-possible",
                "paid-from-first-token",
                "threshold",
            ],
        )
        || !(v["cannotTell"].is_null()
            || word(
                &v["cannotTell"],
                &[
                    "never-observed",
                    "not-reported",
                    "stale",
                    "read-failed",
                    "read-timed-out",
                ],
            ))
        || !(v["lifts"].is_null()
            || word(&v["lifts"], &["at-time", "newer-report", "lever-change"]))
        || !nullable_time(&v["observedAt"])
        || !v["validForSeconds"].as_u64().is_some_and(|n| n <= 604800)
        || !paid_readable(&v["paidUsage"])
        || !keys(&v["source"], &["client", "method"], &[])
        || !v["source"]["method"]
            .as_str()
            .is_some_and(|s| !s.is_empty() && s.len() <= 128)
    {
        return false;
    }
    let client = &v["source"]["client"];
    if !client.is_null()
        && (!keys(client, &["name", "version"], &[])
            || ["name", "version"].iter().any(|k| {
                !client[k]
                    .as_str()
                    .is_some_and(|s| !s.is_empty() && s.len() <= 256)
            }))
    {
        return false;
    }
    let lever = &v["lever"];
    if !lever.is_null()
        && (!keys(lever, &["pointer", "value"], &[])
            || !lever["pointer"]
                .as_str()
                .is_some_and(|s| s.starts_with('/'))
            || !(lever["value"].is_string()
                || lever["value"].is_number()
                || lever["value"].is_boolean()))
    {
        return false;
    }
    let window = &v["window"];
    if !window.is_null()
        && (!keys(window, &["id", "usedPercent", "resetsAt"], &[])
            || !window["id"].as_str().is_some_and(report_window_id)
            || !(window["usedPercent"].is_null()
                || window["usedPercent"].as_f64().is_some_and(|n| n >= 0.0))
            || !nullable_time(&window["resetsAt"]))
    {
        return false;
    }
    (if v["admit"] == true {
        word(&v["reason"], &["within-levers", "warning", "cannot-tell"]) && v["lifts"].is_null()
    } else {
        !word(&v["reason"], &["within-levers", "warning"]) && v["lifts"].is_string()
    }) && (if v["reason"] == "within-levers" {
        lever.is_null()
    } else {
        lever.is_object()
    }) && (!word(&v["reason"], &["threshold", "warning"]) || window.is_object())
        && ((v["reason"] == "cannot-tell") == v["cannotTell"].is_string())
        && (if v["singleUse"] == true {
            v["admit"] == true && v["validForSeconds"] == 0
        } else {
            v["validForSeconds"].as_u64().unwrap() >= 1
        })
}
fn report_window_id(id: &str) -> bool {
    let parts: Vec<_> = id.split('/').collect();
    (2..=3).contains(&parts.len())
        && (1..=64).contains(&parts[0].len())
        && parts[0].bytes().all(|b| b.is_ascii_lowercase())
        && parts[1..].iter().all(|s| {
            (1..=64).contains(&s.len())
                && s.as_bytes()[0].is_ascii_alphanumeric()
                && s.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
}
fn paid_readable(v: &Value) -> bool {
    keys(v, &["possible", "inUse", "resetsAt"], &[])
        && ["possible", "inUse"]
            .iter()
            .all(|k| v[k].is_null() || v[k].is_boolean())
        && nullable_time(&v["resetsAt"])
}
fn limits_readable(limits: &Value) -> bool {
    if !keys(limits, &["state", "windows"], &["newest", "signals"]) {
        return false;
    }
    let Some(windows) = limits["windows"].as_array() else {
        return false;
    };
    if limits["state"] == "unknown" {
        return windows.is_empty()
            && limits.get("newest").is_none()
            && limits.get("signals").is_none();
    }
    if limits["state"] != "observed" || !observation(&limits["newest"]) {
        return false;
    }
    let newest = &limits["newest"];
    if !keys(
        newest,
        &[
            "observedAt",
            "source",
            "instance",
            "invocation",
            "usageAllowed",
        ],
        &["paidUsage", "noWindows", "windowsOmitted"],
    ) || newest.get("paidUsage").is_some_and(|v| !paid_readable(v))
        || newest
            .get("noWindows")
            .is_some_and(|v| !word(v, &["no-event", "read-failed", "read-timed-out"]))
    {
        return false;
    }
    if newest.get("usageAllowed").is_none()
        || !(newest["usageAllowed"].is_null() || newest["usageAllowed"].is_boolean())
    {
        return false;
    }
    if newest
        .get("windowsOmitted")
        .is_some_and(|v| !v.as_u64().is_some_and(|n| (1..=64).contains(&n)))
    {
        return false;
    }
    if let Some(signals) = limits.get("signals") {
        if !keys(signals, &[], &["usageAllowed", "paidUsage"]) {
            return false;
        }
        if signals
            .get("usageAllowed")
            .is_some_and(|v| !signal_readable(v, false))
        {
            return false;
        }
        if let Some(paid) = signals.get("paidUsage")
            && (!keys(paid, &[], &["possible", "inUse"])
                || paid
                    .as_object()
                    .unwrap()
                    .values()
                    .any(|v| !signal_readable(v, true)))
        {
            return false;
        }
    }
    windows.iter().all(|w| {
        keys(
            w,
            &[
                "id",
                "windowMinutes",
                "usedPercent",
                "resetsAt",
                "state",
                "scope",
                "observedAt",
                "source",
                "instance",
                "invocation",
            ],
            &[],
        ) && w["id"].as_str().is_some_and(report_window_id)
            && observation(w)
            && (w["windowMinutes"].is_null()
                || w["windowMinutes"].as_f64().is_some_and(|n| n >= 1.0))
            && (w["scope"].is_null() || w["scope"].as_str().is_some_and(|s| !s.is_empty()))
            && word(&w["state"], &["allowed", "warning", "reached", "unknown"])
            && w.get("usedPercent")
                .is_some_and(|v| v.is_null() || v.as_f64().is_some_and(|n| n >= 0.0))
            && w.get("resetsAt").is_some_and(nullable_time)
    })
}

pub fn control_readable(input: &Value) -> bool {
    keys(input, &["levers", "revision"], &[])
        && input["levers"].is_object()
        && input["revision"].as_str().is_some_and(|v| !v.is_empty())
}

struct Decision<'a> {
    levers: &'a Value,
    limits: &'a Value,
    previous: &'a Value,
    now: f64,
    seconds: f64,
    read_failure: Option<&'a str>,
}
impl Decision<'_> {
    fn current(&self, v: &Value) -> bool {
        instant(&v["observedAt"]).is_some_and(|at| self.now - at < self.seconds)
    }
    fn held(&self, v: &Value, reasons: &[&str], window: bool) -> bool {
        let p = self.previous;
        !self.current(v)
            && p["admit"] == false
            && p["lifts"] == "newer-report"
            && p["reason"].as_str().is_some_and(|r| reasons.contains(&r))
            && instant(&p["observedAt"]).is_some_and(|at| Some(at) == instant(&v["observedAt"]))
            && if window {
                p["window"]["id"] == v["id"]
            } else {
                p["window"].is_null()
            }
    }
    fn effective(&self, v: &Value, reasons: &[&str], window: bool) -> bool {
        self.current(v) || self.held(v, reasons, window)
    }
    fn standing(&self, w: &Value) -> bool {
        w["state"] != "unknown"
            && (self.effective(w, &["included-spent", "threshold"], true)
                || instant(&w["resetsAt"]).is_some_and(|t| t > self.now))
    }
    fn threshold<'a>(&'a self, w: &Value, member: &str) -> Option<(String, &'a Value)> {
        let id = w["id"].as_str()?;
        let (family, _) = id.rsplit_once('/')?;
        for key in [
            id.to_owned(),
            format!("{family}/*"),
            "claude/*".into(),
            "default".into(),
        ] {
            if let Some(value) = self.levers["windows"][&key].get(member) {
                return Some((key, value));
            }
        }
        None
    }
    fn select(&self, predicate: impl Fn(&Value) -> bool) -> Option<&Value> {
        self.limits["windows"]
            .as_array()?
            .iter()
            .filter(|w| predicate(w))
            .min_by(|a, b| {
                let reset = |w: &Value| instant(&w["resetsAt"]).unwrap_or(f64::INFINITY);
                reset(b)
                    .total_cmp(&reset(a))
                    .then_with(|| a["id"].as_str().cmp(&b["id"].as_str()))
            })
    }
    fn report(
        &self,
        reason: &str,
        deciding: &Value,
        window: bool,
        pointer: Option<&str>,
        value: &Value,
        lifts: Option<&str>,
    ) -> Value {
        let usage = &self.limits["signals"]["usageAllowed"];
        let paid = &self.limits["signals"]["paidUsage"];
        let validity = if lifts == Some("at-time") {
            instant(&deciding["resetsAt"]).unwrap() - self.now
        } else if ["warning", "within-levers"].contains(&reason) {
            self.seconds - (self.now - instant(&usage["observedAt"]).unwrap_or(self.now))
        } else if self.held(
            deciding,
            &[
                "paid-possible",
                "paid-in-use",
                "included-spent",
                "threshold",
            ],
            window,
        ) {
            self.seconds
        } else {
            self.seconds - (self.now - instant(&deciding["observedAt"]).unwrap_or(self.now))
        };
        let observed = if reason == "paid-from-first-token" {
            Value::Null
        } else {
            deciding["observedAt"].clone()
        };
        json!({"admit":(["warning","within-levers"].contains(&reason)),"reason":reason,
            "lever":pointer.map(|p|json!({"pointer":p,"value":value})),
            "window":if window {json!({"id":deciding["id"],"usedPercent":deciding["usedPercent"],"resetsAt":deciding["resetsAt"]})} else {Value::Null},
            "paidUsage":{"possible":paid["possible"]["value"],"inUse":paid["inUse"]["value"],
                "resetsAt":if paid.get("inUse").is_some() {&paid["inUse"]["resetsAt"]} else {&paid["possible"]["resetsAt"]}},
            "cannotTell":null,"lifts":lifts,"observedAt":observed,
            "source":{"method":if reason=="paid-from-first-token" {"levers"} else {"limits"},"client":null},
            "validForSeconds":validity.floor().clamp(1.0,604800.0) as u64,"singleUse":false})
    }
    fn reset_lift(&self, v: &Value) -> &'static str {
        if instant(&v["resetsAt"]).is_some_and(|t| t > self.now) {
            "at-time"
        } else {
            "newer-report"
        }
    }
    fn decide(&self) -> Value {
        let l = self.levers;
        let paid = &l["paidUsage"];
        let usage = &self.limits["signals"]["usageAllowed"];
        let possible = &self.limits["signals"]["paidUsage"]["possible"];
        let in_use = &self.limits["signals"]["paidUsage"]["inUse"];
        if l["billing"] == "paid-from-first-token" && paid != "allow" {
            return self.report(
                "paid-from-first-token",
                &Value::Null,
                false,
                Some("/admission/billing"),
                &l["billing"],
                Some("lever-change"),
            );
        }
        if paid == "refuse-if-possible" {
            // When both signals qualify, the newest observation is the deciding one.
            let deciding = [possible, in_use]
                .into_iter()
                .filter(|v| v["value"] == true && self.effective(v, &["paid-possible"], false))
                .max_by(|a, b| {
                    instant(&a["observedAt"])
                        .unwrap()
                        .total_cmp(&instant(&b["observedAt"]).unwrap())
                });
            if let Some(v) = deciding {
                return self.report(
                    "paid-possible",
                    v,
                    false,
                    Some("/admission/paidUsage"),
                    paid,
                    Some("newer-report"),
                );
            }
        }
        if paid == "refuse"
            && in_use["value"] == true
            && self.effective(in_use, &["paid-in-use"], false)
        {
            return self.report(
                "paid-in-use",
                in_use,
                false,
                Some("/admission/paidUsage"),
                paid,
                Some(self.reset_lift(in_use)),
            );
        }
        let reached = |w: &Value| {
            w["state"] == "reached" || w["usedPercent"].as_f64().is_some_and(|n| n >= 100.0)
        };
        if paid != "allow" {
            if let Some(w) = self.select(|w| self.standing(w) && reached(w)) {
                return self.report(
                    "included-spent",
                    w,
                    true,
                    Some("/admission/paidUsage"),
                    paid,
                    Some(self.reset_lift(w)),
                );
            }
            if usage["value"] == false && self.effective(usage, &["included-spent"], false) {
                return self.report(
                    "included-spent",
                    usage,
                    false,
                    Some("/admission/paidUsage"),
                    paid,
                    Some("newer-report"),
                );
            }
        }
        for (member, reason) in [("refuseAt", "threshold"), ("warnAt", "warning")] {
            if member == "warnAt" {
                let missing_window = self.limits["windows"].as_array().unwrap().iter().any(|w| {
                    w["state"] != "unknown"
                        && self.threshold(w, "refuseAt").is_some()
                        && w["usedPercent"].is_null()
                        && !reached(w)
                });
                let omitted = self.limits["newest"].get("windowsOmitted").is_some()
                    && l["windows"]["default"].get("refuseAt").is_some();
                let missing_possible = paid == "refuse-if-possible" && !self.current(possible);
                if self.read_failure.is_some()
                    || !self.current(usage)
                    || missing_window
                    || omitted
                    || missing_possible
                {
                    let cause = if let Some(failure) = self.read_failure {
                        failure
                    } else if self.limits["state"] == "unknown" {
                        "never-observed"
                    } else if (!usage.is_null() && !self.current(usage))
                        || (missing_possible && !possible.is_null())
                    {
                        "stale"
                    } else {
                        "not-reported"
                    };
                    let repeat = self.previous["reason"] == "cannot-tell"
                        && self.previous["lever"]["pointer"] == "/admission/whenUnknown"
                        && self.previous["lever"]["value"] == "one-trial"
                        && self.previous["observedAt"] == usage["observedAt"];
                    let trial = l["whenUnknown"] == "one-trial" && !repeat;
                    let admit = l["whenUnknown"] == "admit" || trial;
                    let mut report = self.report(
                        "cannot-tell",
                        usage,
                        false,
                        Some("/admission/whenUnknown"),
                        &l["whenUnknown"],
                        if admit { None } else { Some("newer-report") },
                    );
                    report["admit"] = json!(admit);
                    report["singleUse"] = json!(trial);
                    report["cannotTell"] = json!(cause);
                    report["validForSeconds"] = json!(if trial { 0 } else { self.seconds as u64 });
                    return report;
                }
            }
            if let Some(w) = self.select(|w| {
                self.standing(w)
                    && self.threshold(w, member).is_some_and(|(_, v)| {
                        (member == "refuseAt" && reached(w))
                            || w["usedPercent"]
                                .as_f64()
                                .is_some_and(|n| n >= v.as_f64().unwrap())
                    })
            }) {
                let (key, value) = self.threshold(w, member).unwrap();
                let pointer = format!(
                    "/admission/windows/{}/{member}",
                    key.replace('~', "~0").replace('/', "~1")
                );
                return self.report(
                    reason,
                    w,
                    true,
                    Some(&pointer),
                    value,
                    if reason == "threshold" {
                        Some(self.reset_lift(w))
                    } else {
                        None
                    },
                );
            }
        }
        self.report("within-levers", usage, false, None, &Value::Null, None)
    }
}

pub fn answer(input: &Value) -> Option<Value> {
    if !keys(input, &["levers", "limits", "previous"], &[])
        || !levers_readable(&input["levers"])
        || !limits_readable(&input["limits"])
        || !(input["previous"].is_null() || report_readable(&input["previous"]))
    {
        return None;
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_secs_f64();
    Some(
        Decision {
            levers: &input["levers"],
            limits: &input["limits"],
            previous: &input["previous"],
            now,
            seconds: input["levers"]["staleAfterMinutes"].as_f64()? * 60.0,
            read_failure: None,
        }
        .decide(),
    )
}

/// Called only after input validation. Held refusals do not make observations current.
pub(crate) fn wants_read(input: &Value) -> bool {
    let levers = &input["levers"];
    if levers["usageRead"] != "when-stale"
        || (levers["billing"] == "paid-from-first-token" && levers["paidUsage"] != "allow")
    {
        return false;
    }
    let limits = &input["limits"];
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs_f64();
    let seconds = levers["staleAfterMinutes"].as_f64().unwrap() * 60.0;
    let current = |v: &Value| instant(&v["observedAt"]).is_some_and(|at| now - at < seconds);
    limits["state"] == "unknown"
        || !(limits["windows"].as_array().unwrap().iter().any(current)
            || current(&limits["signals"]["usageAllowed"])
            || current(&limits["signals"]["paidUsage"]["possible"])
            || current(&limits["signals"]["paidUsage"]["inUse"]))
}

// IFC-053 orders exact instants, including fractions finer than f64 can retain.
// Trim trailing zeros so equivalent fractional spellings compare equally.
fn observation_order(value: &Value) -> Option<(i64, String)> {
    instant(value)?;
    let text = value.as_str()?;
    let mut end = 19;
    let fraction = if text.as_bytes().get(end) == Some(&b'.') {
        end += 1;
        let start = end;
        while text.as_bytes().get(end).is_some_and(u8::is_ascii_digit) {
            end += 1;
        }
        text[start..end].trim_end_matches('0').to_owned()
    } else {
        String::new()
    };
    let whole = json!(format!("{}{}", &text[..19], &text[end..]));
    Some((instant(&whole)? as i64, fraction))
}

/// Join by observation time, without manufacturing an included-usage signal.
pub(crate) fn after_read(input: &Value, member: Option<&Value>, failure: Option<&str>) -> Value {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs_f64();
    let mut limits = input["limits"].clone();
    if let Some(member) = member {
        let at = observation_order(&member["observedAt"]).unwrap();
        // This call's member will be kept after the observations in the input.
        let newer = |v: &Value| observation_order(&v["observedAt"]).is_none_or(|old| at >= old);
        for w in member["windows"].as_array().unwrap() {
            let mut w = w.clone();
            w["observedAt"] = member["observedAt"].clone();
            if instant(&w["resetsAt"]).is_some_and(|reset| reset <= now) {
                w["state"] = json!("unknown");
            }
            let windows = limits["windows"].as_array_mut().unwrap();
            if let Some(old) = windows.iter_mut().find(|old| old["id"] == w["id"]) {
                if newer(old) {
                    *old = w;
                }
            } else {
                windows.push(w);
            }
        }
        if member["paidUsage"]["possible"].is_boolean()
            && newer(&limits["signals"]["paidUsage"]["possible"])
        {
            if !limits["signals"].is_object() {
                limits["signals"] = json!({});
            }
            if !limits["signals"]["paidUsage"].is_object() {
                limits["signals"]["paidUsage"] = json!({});
            }
            limits["signals"]["paidUsage"]["possible"] = json!({
                "value":member["paidUsage"]["possible"], "observedAt":member["observedAt"], "resetsAt":null});
        }
        if newer(&limits["newest"]) {
            limits["newest"] = member.clone();
        }
        limits["state"] = json!("observed");
    }
    let seconds = input["levers"]["staleAfterMinutes"].as_f64().unwrap() * 60.0;
    let mut report = Decision {
        levers: &input["levers"],
        limits: &limits,
        previous: &input["previous"],
        now,
        seconds,
        read_failure: failure,
    }
    .decide();
    report["source"] = json!({"method":"/usage","client":member.map(|m| &m["client"])});
    if matches!(
        report["cannotTell"].as_str(),
        Some("read-failed" | "read-timed-out")
    ) && report["singleUse"] != true
    {
        let repeated = matches!(
            input["previous"]["cannotTell"].as_str(),
            Some("read-failed" | "read-timed-out")
        );
        report["validForSeconds"] = json!(if repeated { seconds as u64 } else { 60 });
    }
    report
}

#[cfg(test)]
mod read_merge_tests {
    use super::*;

    #[test]
    fn observation_order_preserves_offsets_and_fractional_precision() {
        let key = |text: &str| observation_order(&json!(text)).unwrap();
        assert_eq!(
            key("2030-01-01T01:00:00.1000+01:00"),
            key("2030-01-01T00:00:00.1Z")
        );
        assert_eq!(key("2030-01-01T00:00:00.000Z"), key("2030-01-01T00:00:00Z"));
        assert!(key("2030-01-01T00:00:00.000000001Z") > key("2030-01-01T00:00:00Z"));
        assert!(key("2030-01-01T00:00:00.0000000011Z") > key("2030-01-01T00:00:00.000000001Z"));
        assert!(key("2030-01-01T00:00:00.09Z") < key("2030-01-01T00:00:00.1Z"));
    }

    #[test]
    fn equal_time_read_matches_retained_report() {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        let at = crate::limit::utc((now - 120) * 1000).unwrap();
        let provenance = json!({"observedAt":at,"source":"records/read",
            "instance":{"id":"login-test","kind":"Resource","name":"login"},
            "invocation":"read-test"});
        for scenario in [
            "window",
            "possible",
            "omitted",
            "omitted-cleared",
            "null-signal",
        ] {
            let mut levers = json!({"billing":"included","paidUsage":"refuse",
                "whenUnknown":"one-trial","staleAfterMinutes":60,"usageRead":"when-stale","windows":{}});
            let mut signal = provenance.clone();
            signal["value"] = json!(true);
            let mut newest = provenance.clone();
            newest["usageAllowed"] = json!(true);
            let mut limits = json!({"state":"observed","windows":[],"newest":newest,
                "signals":{"usageAllowed":signal}});
            let window = json!({"id":"claude/all/300m","windowMinutes":300,"usedPercent":100,
                "resetsAt":null,"state":"reached","scope":null});
            let mut member = json!({"client":{"name":"claude","version":"2.1.318"},
                "method":"/usage","observedAt":at,"usageAllowed":null,"windows":[],
                "noWindows":"no-event"});
            let mut retained = limits.clone();
            let reason = match scenario {
                "window" => {
                    let mut old = window.clone();
                    old["usedPercent"] = json!(10);
                    old["state"] = json!("allowed");
                    old.as_object_mut()
                        .unwrap()
                        .extend(provenance.as_object().unwrap().clone());
                    limits["windows"] = json!([old]);
                    member.as_object_mut().unwrap().remove("noWindows");
                    member["windows"] = json!([window]);
                    let mut kept = window.clone();
                    kept.as_object_mut()
                        .unwrap()
                        .extend(provenance.as_object().unwrap().clone());
                    retained["windows"] = json!([kept]);
                    "included-spent"
                }
                "possible" | "null-signal" => {
                    levers["paidUsage"] = json!("refuse-if-possible");
                    let mut old = provenance.clone();
                    old["value"] = json!(scenario == "null-signal");
                    old["resetsAt"] = Value::Null;
                    limits["signals"]["paidUsage"] = json!({"possible":old});
                    retained["signals"]["paidUsage"] = json!({"possible":old});
                    if scenario == "possible" {
                        retained["signals"]["paidUsage"]["possible"]["value"] = json!(true);
                    }
                    member["paidUsage"] = json!({"possible":if scenario == "possible" {json!(true)} else {Value::Null},
                        "inUse":null,"resetsAt":null});
                    "paid-possible"
                }
                _ => {
                    levers["windows"] = json!({"default":{"refuseAt":90}});
                    levers["whenUnknown"] = json!("refuse");
                    if scenario == "omitted" {
                        member.as_object_mut().unwrap().remove("noWindows");
                        member["windowsOmitted"] = json!(1);
                    } else {
                        limits["newest"]["windowsOmitted"] = json!(1);
                    }
                    if scenario == "omitted" {
                        "cannot-tell"
                    } else {
                        "within-levers"
                    }
                }
            };
            let mut kept_newest = provenance.clone();
            kept_newest["usageAllowed"] = Value::Null;
            for key in ["paidUsage", "noWindows", "windowsOmitted"] {
                if let Some(value) = member.get(key) {
                    kept_newest[key] = value.clone();
                }
            }
            retained["newest"] = kept_newest;
            let input = json!({"levers":levers,"limits":limits,"previous":null});
            let retained_input = json!({"levers":levers,"limits":retained,"previous":null});
            for serialized in [false, true] {
                let round_trip = |v: &Value| {
                    if serialized {
                        serde_json::from_slice(&serde_json::to_vec(v).unwrap()).unwrap()
                    } else {
                        v.clone()
                    }
                };
                let fresh = after_read(&round_trip(&input), Some(&round_trip(&member)), None);
                let kept = answer(&round_trip(&retained_input)).unwrap();
                let paid = if reason == "paid-possible" {
                    json!(true)
                } else {
                    Value::Null
                };
                let lever = match reason {
                    "included-spent" | "paid-possible" => {
                        json!({"pointer":"/admission/paidUsage","value":levers["paidUsage"]})
                    }
                    "cannot-tell" => json!({"pointer":"/admission/whenUnknown","value":"refuse"}),
                    _ => Value::Null,
                };
                let mut expected = json!({"admit":reason == "within-levers","reason":reason,"lever":lever,
                    "window":if scenario == "window" {json!({"id":"claude/all/300m","usedPercent":100,"resetsAt":null})} else {Value::Null},
                    "paidUsage":{"possible":paid,"inUse":null,"resetsAt":null},
                    "cannotTell":if reason == "cannot-tell" {json!("not-reported")} else {Value::Null},
                    "lifts":if reason == "within-levers" {Value::Null} else {json!("newer-report")},
                    "observedAt":at,"source":{"method":"/usage","client":member["client"]},
                    "validForSeconds":fresh["validForSeconds"],"singleUse":false});
                assert_eq!(fresh, expected, "fresh {scenario}, serialized={serialized}");
                assert!(report_readable(&fresh));
                let seconds = fresh["validForSeconds"].as_u64().unwrap();
                if reason == "cannot-tell" {
                    assert_eq!(seconds, 3600);
                } else {
                    assert!((3478..=3480).contains(&seconds));
                }
                expected["source"] = json!({"method":"limits","client":null});
                assert!(kept["validForSeconds"].as_u64().unwrap().abs_diff(seconds) <= 1);
                expected["validForSeconds"] = kept["validForSeconds"].clone();
                assert_eq!(
                    kept, expected,
                    "retained {scenario}, serialized={serialized}"
                );
                assert!(report_readable(&kept));
            }
        }
    }
}
