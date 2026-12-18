//! IMP-013. Shared by the controller and the login adapter. All inputs are
//! immutable views of one login. The adapter gets the public projection and
//! anonymous rows, the controller binds rows to approved revisions.
use serde_json::Value;

// Parse RFC 3339 offsets and fractional seconds as well as the package's UTC seconds.
// Fractions are rounded down, so a kept value is never treated as younger than it is.
pub fn seconds(value: &Value) -> Option<i64> {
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

pub fn observation_key(value: &Value) -> Option<(i64, String)> {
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

pub fn threshold<'a>(levers: &'a Value, id: &str, name: &str) -> Option<(String, &'a Value)> {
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

pub const MARGIN: &str = "less room remains than the role's per-turn margin";

type Instant = (i64, String);

pub struct Ledger<'a> {
    pub read: &'a Value,
    pub report: Option<&'a Value>,
    pub crossing: Option<&'a Value>,
    // The ask's sequence and each window's high-water mark. A synchronous
    // adapter has just one sample. Only the harness can see concurrent closes.
    pub sequence: Option<u64>,
    pub confirming: bool,
    pub latest: Vec<(&'a str, &'a Value, Option<u64>)>,
}

#[derive(Default)]
pub struct Role<'a> {
    pub rows: Vec<(&'a Value, bool)>,
    pub full: bool,
    pub invalid: Option<&'static str>,
}

#[derive(Debug)]
pub struct Hold<'a> {
    pub reason: &'static str,
    pub window: Option<&'a Value>,
    pub retry_reset: bool,
}

impl std::fmt::Display for Hold<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.retry_reset {
            return f.write_str(self.reason);
        }
        let window = self
            .window
            .and_then(|w| w["id"].as_str())
            .map(|id| format!(" for window {id}"))
            .unwrap_or_default();
        write!(f, "{}{window}", self.reason)
    }
}

pub fn profile(levers: &Value) -> bool {
    levers["billing"] == "included"
        && levers["paidUsage"] == "refuse"
        && levers["whenUnknown"] == "hold"
        && levers["staleAfterMinutes"] == 1
        && levers["windows"]["default"]["refuseAt"].is_number()
}

// The provisional last pair may be reversed. Discard it before taking eight
// so a gap can never lower the known peak.
pub fn margin(row: &Value) -> Option<(Option<f64>, bool)> {
    let pairs = row["pairs"]
        .as_array()
        .filter(|p| (1..=9).contains(&p.len()))?;
    let mut increases = Vec::new();
    let mut discard = false;
    for (i, pair) in pairs.iter().enumerate() {
        let delta = pair[1].as_f64()? - pair[0].as_f64()?;
        if delta >= 0.0 {
            increases.push(delta);
        } else if i + 1 == pairs.len() {
            discard = true;
        } else {
            return None;
        }
    }
    let peak = increases.iter().rev().take(8).copied().fold(0.0, f64::max);
    Some(((increases.len() >= 3).then_some(peak + 2.0), discard))
}

pub fn matches(row: &Value, read: &Value, w: &Value) -> bool {
    row["client"] == read["client"] && row["id"] == w["id"] && row["resetsAt"] == w["resetsAt"]
}

// A barrier window's epoch is known once a reset was reported at or after
// its latest crossing (`knownAt`). The hook's input carries no `knownAt`:
// it names only known epochs.
pub fn known_reset(window: &Value) -> bool {
    observation_key(&window["resetsAt"]).is_some()
        && window
            .get("knownAt")
            .is_none_or(|known| observation_key(known) >= observation_key(&window["observedAt"]))
}

// An allow carries its optional single-use warning. Holds name only a live
// deciding window. A reset permits an online check, never a start by itself.
pub fn decide<'a>(
    ledger: Ledger<'a>,
    role: Role<'a>,
    levers: &Value,
    now: Instant,
) -> Result<Option<&'a Value>, Hold<'a>> {
    let read = ledger.read;
    let at = observation_key(&read["observedAt"]);
    let windows = read["windows"].as_array().map_or(&[][..], Vec::as_slice);
    let live = |w: &Value| observation_key(&w["resetsAt"]).is_some_and(|end| end > now);
    let hold = |reason, window: Option<&'a Value>| Hold {
        reason,
        window: window.filter(|w| live(w)),
        retry_reset: false,
    };
    if let Some(event) = ledger.crossing {
        let barriers = event["windows"].as_array().map_or(&[][..], Vec::as_slice);
        let blocked = barriers.iter().find(|w| live(w));
        let reason = if event["reason"] == "paid-in-use" {
            "the client reported paid usage in use"
        } else {
            "the client denied ordinary usage"
        };
        // A crossing that names no window has no reset to observe, so no
        // check can lift it: hold without an ask.
        if blocked.is_some() || barriers.is_empty() || barriers.iter().any(|w| w["id"].is_null()) {
            return Err(hold(reason, blocked));
        }
        // An unknown epoch holds until a known reset is observed; a window's
        // length never lifts it. A known reset needs a read made at or after
        // it that shows the window live.
        let later = |old: &Value| {
            known_reset(old)
                && observation_key(&old["resetsAt"])
                    .is_some_and(|end| at.as_ref().is_some_and(|t| *t >= end))
                && windows.iter().any(|w| w["id"] == old["id"] && live(w))
        };
        if !ledger.confirming || !barriers.iter().all(later) {
            return Err(Hold {
                reason: "a fresh check has yet to confirm a later reset epoch",
                window: None,
                retry_reset: true,
            });
        }
    }
    if let Some(reason) = role.invalid {
        return Err(hold(reason, None));
    }
    if let Some(report) = ledger.report {
        if report["allow"] != true
            || report["reason"] == "cannot-tell"
            || report["paidUsage"]["inUse"] == true
        {
            return Err(hold(
                "the included-usage report did not permit a start",
                Some(&report["window"]),
            ));
        }
        if report["source"]["client"] != read["client"]
            || report["observedAt"] != read["observedAt"]
        {
            return Err(hold("the guard lacks matching opening limits", None));
        }
    }
    let deciding = windows
        .iter()
        .filter(|w| live(w))
        .max_by_key(|w| observation_key(&w["resetsAt"]));
    if read["paidUsage"]["inUse"] == true {
        return Err(hold("paid-in-use", deciding));
    }
    if read["usageAllowed"] == false {
        return Err(hold("included-spent", deciding));
    }
    if read["usageAllowed"] != true
        || read.get("windowsOmitted").is_some()
        || windows.is_empty()
        || at
            .as_ref()
            .is_none_or(|t| *t > now || now.0 - t.0 > 60 || (now.0 - t.0 == 60 && now.1 >= t.1))
        || (!read["paidUsage"]["resetsAt"].is_null() && !live(&read["paidUsage"]))
    {
        return Err(hold(
            "the client did not confirm fresh included usage",
            None,
        ));
    }
    let Some(seq) = ledger.sequence else {
        return Err(hold("the observation order is unknown", deciding));
    };
    for &(id, previous, order) in &ledger.latest {
        let candidate = windows.iter().find(|w| w["id"] == id);
        if candidate.is_none() && (live(previous) || previous["resetsAt"].is_null()) {
            return Err(hold("the client omitted an active window", Some(previous)));
        }
        if candidate.is_some() && order != Some(seq) {
            return Err(hold(
                "a newer or unordered observation superseded the guard reading",
                candidate,
            ));
        }
    }
    let mut warning = None;
    for w in windows {
        let id = w["id"].as_str().unwrap_or_default();
        if ledger.report.is_some()
            && !ledger
                .latest
                .iter()
                .any(|(key, _, order)| *key == id && *order == Some(seq))
        {
            return Err(hold("the window has no ordered observation", Some(w)));
        }
        let Some(used) = w["usedPercent"].as_f64() else {
            return Err(hold("window usage is unknown", Some(w)));
        };
        if !live(w)
            || !w["windowMinutes"].is_number()
            || !w["scope"].is_null()
            || w["state"] == "unknown"
        {
            return Err(hold(
                "the usage window is incomplete, reset or of unknown scope",
                Some(w),
            ));
        }
        if w["state"] == "reached" {
            return Err(hold("included-spent", Some(w)));
        }
        let reached = |name| {
            threshold(levers, id, name)
                .and_then(|(_, v)| v.as_f64())
                .is_some_and(|p| used >= p)
        };
        if reached("refuseAt") {
            return Err(hold("threshold", Some(w)));
        }
        let mut found = false;
        for (row, held) in &role.rows {
            if !matches(row, read, w) {
                continue;
            }
            found = true;
            if *held || margin(row).is_none_or(|(room, _)| room.is_some_and(|p| 100.0 - used < p)) {
                return Err(hold(MARGIN, Some(w)));
            }
        }
        if role.full && !found {
            return Err(hold("the role history is full", Some(w)));
        }
        if reached("warnAt")
            && warning.is_none_or(|old: &Value| {
                observation_key(&old["resetsAt"]) < observation_key(&w["resetsAt"])
            })
        {
            warning = Some(w);
        }
    }
    Ok(warning)
}
