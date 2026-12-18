//! LGN-010: keep a login's report and its first end, independently of records.
#[path = "included.rs"]
mod included;
pub(crate) use included::profile;

use crate::{
    Context, Result, State, Transition, access, inventory, limits, login_resource, registration,
    requests, schemas, usage,
};
use chrono::{Duration, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// LGN-010's ends. The first end stands, even when another cause follows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum End {
    /// The keep time plus the report's validity has passed.
    ValidForEnded,
    /// Its one call was allowed.
    SingleUse,
    /// A later call kept a limits member for this login.
    NewerLimits,
    /// A control sent a value at the levers place succeeded. This creates no hold.
    LeversChanged,
}

/// The login's newest report, replaced only by a newer report. `keptAt` is its
/// end record's time, never `observedAt`; removing the record does not remove this.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Kept {
    report: Value,
    pub(crate) invocation: String,
    #[serde(rename = "keptAt")]
    pub(crate) kept_at: String,
    ended: Option<End>,
    // If a dispatch is proved unsent, an independent end still stands.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    after_single_use: Option<End>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    margins: Option<Margins>,
}

impl Kept {
    fn valid_until(&self) -> Option<String> {
        if self.report["singleUse"] == true {
            return None;
        }
        // OPS-007 already validated this bounded integer, including JSON's 3600.0.
        let seconds = self.report["validForSeconds"].as_f64()? as i64;
        let (kept, _) = limits::instant(&self.kept_at)?;
        let until = kept
            .checked_add_signed(Duration::seconds(seconds))?
            .with_timezone(&Utc);
        // Adding whole seconds preserves every fractional digit, including those
        // beyond Chrono's nanoseconds. Write the resulting absolute time in UTC.
        let fraction = self
            .kept_at
            .split_once('.')
            .and_then(|(_, suffix)| suffix.split(|ch: char| !ch.is_ascii_digit()).next())
            .unwrap_or_default();
        let fraction = if fraction.is_empty() {
            String::new()
        } else {
            format!(".{fraction}")
        };
        Some(format!("{}{fraction}Z", until.format("%Y-%m-%dT%H:%M:%S")))
    }

    fn end_at(&self, time: &str) -> Option<End> {
        self.ended.or_else(|| {
            // An unused warning does not extend the lifetime of its evidence.
            if self.report["singleUse"] == true
                && self.margins.is_some()
                && stamp(&self.report["observedAt"])
                    .zip(limits::instant(time))
                    .is_some_and(|(at, now)| now.0 - at.0 >= Duration::seconds(60))
            {
                return Some(End::ValidForEnded);
            }
            self.valid_until()
                .as_deref()
                .and_then(limits::instant)
                .zip(limits::instant(time))
                .filter(|(until, now)| until <= now)
                .map(|_| End::ValidForEnded)
        })
    }
}

pub(crate) fn newest<'a>(state: &'a State, login: &str) -> Option<&'a Value> {
    state
        .guard_reports
        .get(login)
        .filter(|k| k.report.is_object())
        .map(|kept| &kept.report)
}

pub(crate) fn kept_by(state: &State, login: &str, invocation: &str) -> bool {
    state
        .guard_reports
        .get(login)
        .is_some_and(|kept| kept.report.is_object() && kept.invocation == invocation)
}

pub(crate) fn current<'a>(state: &'a State, login: &str, time: &str) -> Option<&'a Value> {
    state
        .guard_reports
        .get(login)
        .filter(|kept| kept.report.is_object() && kept.end_at(time).is_none())
        .map(|kept| &kept.report)
}

/// All three dispatch paths record and spend in the same transition.
/// Discovery is a prerequisite, never the use itself.
pub(crate) fn spend(state: &mut State, i: usize, time: &str) {
    let v = &state.invocations[i];
    if v["contract"]["spec"]["startsModelWork"] == true
        && let Some(login) = login_resource::id(&v["held_target"]).and_then(Value::as_str)
    {
        let login = login.to_owned();
        begin(state, i, &login, time);
        if current(state, &login, time).is_some_and(|r| r["singleUse"] == true) {
            state.invocations[i]["singleUse"] =
                json!({"login":login,"report":state.guard_reports[&login].invocation});
            end(&mut state.guard_reports, &login, time, End::SingleUse, None);
        }
    }
}

pub(crate) fn invalidate_permissions(state: &mut State, time: &str, c: &Context) {
    let refresh: Vec<_> = state
        .guard_reports
        .iter()
        .filter(|(login, k)| {
            k.report["allow"] == true
                && k.ended.is_none()
                && decision(state, login, None, time, c).failure.is_some()
        })
        .map(|(login, _)| login.clone())
        .collect();
    for login in refresh {
        end(
            &mut state.guard_reports,
            &login,
            time,
            End::ValidForEnded,
            None,
        );
    }
}

/// LGN-002: resolve a Resource Type's control from its publication, as a qualified
/// reference. Other targets, including Agent Types with only loginTypes, have none.
pub(crate) fn control(login: &Value, c: &Context) -> Result<Option<Value>> {
    if login["kind"] != "Resource" || login["type"].as_str().is_none() {
        return Ok(None);
    }
    let published = registration::publication_object(login, c)?;
    let (env, scope, ty) = schemas::operation(
        &published,
        login["type"].as_str().ok_or("login Type absent")?,
        &c.core_package,
    )?;
    let Some(control) = ty["spec"]["guard"]["control"].as_str() else {
        return Ok(None);
    };
    let mut scoped = published;
    scoped["contract_scope"] = json!(scope);
    let (control_env, control_scope, control_doc) =
        schemas::operation(&scoped, control, &c.core_package)?;
    let control = format!(
        "{}#{}",
        control_env.scopes[&control_scope].address,
        control_doc["metadata"]["name"]
            .as_str()
            .ok_or("control name absent")?
    );
    let type_name = format!(
        "{}#{}",
        env.scopes[&scope].address,
        ty["metadata"]["name"].as_str().ok_or("Type name absent")?
    );
    Ok(Some(
        json!({"type":type_name,"pointer":ty["spec"]["guard"]["levers"],"control":control}),
    ))
}

pub(crate) struct Report {
    sequence: Option<u64>,
    profile: Value,
    sent: Option<Value>,
    answers: Value,
    report: Value,
    login: String,
}

impl Report {
    pub(crate) fn take(
        completion: &requests::Completion,
        invocation: &Value,
        c: &Context,
    ) -> Option<Self> {
        if invocation["operation"] != c.qualified("guard-hook.v1")
            || !invocation["conduit"].is_null()
            || invocation["discovery"] == "pending"
        {
            return None;
        }
        let target = &invocation["held_target"];
        if !login_type(target, c).is_some_and(|ty| ty["spec"].get("guard").is_some()) {
            return None;
        }
        let requests::Completion::Result { result } = completion else {
            return None;
        };
        Some(Self {
            sequence: invocation["guard_sequence"].as_u64(),
            profile: profile_key(&invocation["revision"], &invocation["arguments"]["levers"]),
            sent: invocation["arguments"].get("roleMargins").cloned(),
            answers: result["structuredContent"]["roleMargins"].clone(),
            report: result["structuredContent"].get("guard")?.clone(),
            login: target["id"].as_str()?.into(),
        })
    }

    pub(crate) fn record_end(self, t: &mut Transition, first_record: usize, invocation: &str) {
        let Some((ended, stored)) = usage::end_records(
            &mut t.records[first_record..],
            &mut t.state.records,
            invocation,
        ) else {
            return;
        };
        // OPS-007's output validation, not the implementation's claimed outcome,
        // decides whether this is a successful report.
        if ended["data"]["outcome"] != "succeeded" {
            return;
        }
        let Some(kept_at) = ended["time"].as_str() else {
            return;
        };
        let levers_changed = t
            .state
            .guard_asks
            .get(&self.login)
            .is_some_and(|ask| ask.invocation == invocation && ask.levers_changed);
        ended["data"]["guard"] = self.keep(
            &mut t.state.guard_reports,
            invocation,
            kept_at,
            levers_changed,
        );
        stored.clone_from(ended);
    }

    // Keep a successful report and its role answers. The ledger is untouched.
    fn keep(
        self,
        reports: &mut BTreeMap<String, Kept>,
        invocation: &str,
        kept_at: &str,
        levers_changed: bool,
    ) -> Value {
        let mut margins = reports.get_mut(&self.login).and_then(|k| k.margins.take());
        if let Some(sent) = &self.sent {
            let m = margins.get_or_insert_with(Margins::default);
            m.update(sent, &self.answers);
            m.issued = self.sequence;
            m.profile = self.profile;
        } else if let Some(m) = &mut margins {
            m.answered = false;
            m.opening = None;
        }
        reports.insert(
            self.login,
            Kept {
                margins,
                report: self.report.clone(),
                invocation: invocation.into(),
                kept_at: kept_at.into(),
                after_single_use: None,
                ended: levers_changed.then_some(End::LeversChanged),
            },
        );
        self.report
    }
}

fn login_type(object: &Value, c: &Context) -> Option<Value> {
    if object["kind"] != "Resource" || object.get("spec").is_some() {
        return None;
    }
    inventory::object_type(object, c)
        .ok()
        .filter(|ty| ty["spec"].get("signIn").is_some())
}

/// An early end never replaces the first end, including an elapsed validity.
pub(crate) fn end(
    reports: &mut BTreeMap<String, Kept>,
    login: &str,
    time: &str,
    cause: End,
    except_invocation: Option<&str>,
) {
    let Some(kept) = reports.get_mut(login) else {
        return;
    };
    if except_invocation == Some(kept.invocation.as_str()) {
        return;
    }
    if kept.ended == Some(End::SingleUse) && cause != End::SingleUse {
        kept.after_single_use.get_or_insert(cause);
    }
    kept.ended = kept.end_at(time).or(Some(cause));
}

// Called only from the proved-unsent settlement of the same attempt.
pub(crate) fn undo_dispatch(state: &mut State, v: &Value) -> Result<()> {
    if let Some(single) = v.get("singleUse") {
        undo_single_use(state, single);
    }
    let Some(start) = v.get("margin_start") else {
        return Ok(());
    };
    let Some(kept) = login_resource::id(&v["held_target"])
        .and_then(Value::as_str)
        .and_then(|id| state.guard_reports.get_mut(id))
    else {
        return Ok(());
    };
    if let Some(m) = kept.margins.as_mut() {
        let count = start["limits"]["windows"].as_array().map_or(0, Vec::len) as u64;
        m.gaps = m
            .gaps
            .checked_sub(count)
            .ok_or("IMP-013: no gap reserved for this unsent attempt")?;
        if start["report"] == kept.invocation {
            m.uses = m.uses.saturating_sub(1);
            m.used = m.uses != 0;
        }
        for other in &mut state.invocations {
            if let Some(overlaps) = other
                .get_mut("margin_start")
                .and_then(|a| a.get_mut("overlaps"))
                .and_then(Value::as_array_mut)
            {
                overlaps.retain(|x| x[0] != v["id"] || x[1] != v["attempt"]);
                let overlapping = !overlaps.is_empty();
                other["margin_start"]["overlap"] =
                    json!(overlapping || other["margin_start"]["reused"] == true);
            }
        }
    }
    Ok(())
}

pub(crate) fn undo_single_use(state: &mut State, single: &Value) {
    if let Some(kept) = single["login"]
        .as_str()
        .and_then(|id| state.guard_reports.get_mut(id))
        && single["report"] == kept.invocation
        && kept.ended == Some(End::SingleUse)
    {
        kept.ended = kept.after_single_use.take();
    }
}

pub(crate) fn control_succeeded(state: &mut State, invocation: &Value, time: &str, c: &Context) {
    if invocation["state"] != "succeeded" || invocation["reconciled_control"] == true {
        return;
    }
    let target = &invocation["held_target"];
    let Some(ty) = login_type(target, c) else {
        return;
    };
    let Some(place) = ty["spec"]["guard"]["levers"].as_str() else {
        return;
    };
    let Some(id) = target["id"].as_str() else {
        return;
    };
    if invocation["operation"] == c.qualified("sign-in-hook.v1")
        || invocation["operation"] == c.qualified("sign-out-hook.v1")
    {
        end(&mut state.guard_reports, id, time, End::ValidForEnded, None);
        if let Some(ask) = state.guard_asks.get_mut(id) {
            ask.levers_changed = true;
        }
        return;
    }
    // REV-007 stores nothing after retirement, even when an in-flight control succeeds.
    if access::object_by_id(state, &target["id"]).is_none_or(|o| o["state"] == "retired") {
        return;
    }
    let Some(changes) = invocation["contract"]["spec"]["changes"].as_object() else {
        return;
    };
    let supplied = invocation["control_inputs"].as_array();
    let Some(live) = state
        .objects
        .iter_mut()
        .find(|o| o["id"] == *id && o["revision"] == target["revision"])
    else {
        return;
    };
    let mut config = live["config"].clone();
    let mut changed = false;
    for (input, pointer) in changes {
        let Some(pointer) = pointer.as_str() else {
            continue;
        };
        if supplied.is_some_and(|inputs| inputs.iter().any(|name| name == input))
            && (pointer == place
                || pointer
                    .strip_prefix(place)
                    .is_some_and(|tail| tail.starts_with('/')))
            && let Some(value) = invocation["arguments"].get(input)
            && let Some(dest) = config.pointer_mut(pointer)
        {
            *dest = value.clone();
            changed = true;
        }
    }
    if changed {
        live["config"] = config;
        if let Some(ask) = state.guard_asks.get_mut(id) {
            ask.levers_changed = true;
        }
        end(&mut state.guard_reports, id, time, End::LeversChanged, None);
    }
}

pub(crate) fn status(
    state: &State,
    object: &Value,
    actor: &Value,
    time: &str,
    c: &Context,
) -> Option<Value> {
    if object.get("spec").is_some() {
        return None;
    }
    let login = match object["kind"].as_str()? {
        "Resource" => object,
        "Agent" => login_resource::resource(state, object)?,
        _ => return None,
    };
    let ty = login_type(login, c)?;
    if ty["spec"].get("guard").is_none() {
        return Some(json!({"checked":false}));
    }
    let visible =
        object["kind"] != "Agent" || access::may_inspect(state, actor, login, c).unwrap_or(false);
    let asking = if visible {
        state
            .guard_asks
            .get(login["id"].as_str()?)
            .filter(|ask| !kept_by(state, login["id"].as_str().unwrap(), &ask.invocation))
            .map(|ask| json!(ask.invocation))
            .unwrap_or(Value::Null)
    } else {
        Value::Null
    };
    let no_report = crate::guard_ask::no_report(state, login["id"].as_str()?, time)
        .map(|period| period.status(visible))
        .unwrap_or(Value::Null);
    let Some(kept) = state
        .guard_reports
        .get(login["id"].as_str()?)
        .filter(|k| k.report.is_object())
    else {
        return Some(
            json!({"checked":true,"report":null,"invocation":null,"keptAt":null,
            "validUntil":null,"state":"none","ended":null,"asking":asking,"noReport":no_report}),
        );
    };
    let ended = kept.end_at(time);
    let invocation = if visible {
        json!(kept.invocation)
    } else {
        Value::Null
    };
    // OBS-006: derive expiry without mutating the report or starting work.
    // The report remains whole for an Agent-only inspector, including its lever.
    Some(
        json!({"checked":true,"report":kept.report,"invocation":invocation,
        "keptAt":kept.kept_at,"validUntil":kept.valid_until(),
        "state":if ended.is_some() {"ended"} else {"current"},
        "ended":ended,"asking":asking,"noReport":no_report}),
    )
}

#[cfg(test)]
#[path = "guard_model_tests.rs"]
mod model_tests;

#[cfg(test)]
#[test]
fn assignment_correction_preserves_the_first_independent_end() {
    let mut state = State::default();
    let time = "2026-12-10T00:00:00Z";
    let kept = Kept {
        report: json!({"singleUse":true}),
        invocation: "report".into(),
        kept_at: time.into(),
        ended: None,
        after_single_use: None,
        margins: None,
    };
    state.guard_reports.insert("login".into(), kept);
    let charge = json!({"login":"login","report":"report"});
    undo_single_use(&mut state, &charge);
    for cause in [End::SingleUse, End::NewerLimits, End::LeversChanged] {
        end(&mut state.guard_reports, "login", time, cause, None);
    }
    assert_eq!(state.guard_reports["login"].ended, Some(End::SingleUse));
    undo_single_use(&mut state, &charge);
    undo_single_use(&mut state, &charge);
    assert_eq!(state.guard_reports["login"].ended, Some(End::NewerLimits));
}

// IMP-013 evidence is private to a login. Windows are indexed by ID,
// reset (including unknown) and harness sequence. The latest and crossing
// indexes are updated only by append, never by a request path.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Ledger {
    #[serde(default)]
    sequence: u64,
    #[serde(default)]
    observations: BTreeMap<String, BTreeMap<String, BTreeMap<String, Value>>>,
    #[serde(default)]
    latest: BTreeMap<String, Value>,
    #[serde(default)]
    crossings: BTreeMap<String, Vec<Value>>,
    crossing: Option<Value>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Margins {
    #[serde(flatten)]
    ledger: Ledger,
    rows: Vec<Series>,
    gaps: u64,
    #[serde(default)]
    issued: Option<u64>,
    #[serde(default)]
    profile: Value,
    opening: Option<Value>,
    used: bool,
    #[serde(default)]
    uses: u64,
    answered: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Series {
    role: String,
    window: Value,
    hold: bool,
}

fn role(agent: &Value) -> String {
    crate::packages::bytes_digest(
        json!([agent["id"], agent["revision"], agent["config"]["model"]])
            .to_string()
            .as_bytes(),
    )
}

fn margins<'a>(state: &'a State, login: &str) -> Option<&'a Margins> {
    state.guard_reports.get(login)?.margins.as_ref()
}

pub(crate) fn margin_input(state: &State, login: &str, levers: &Value) -> Option<Value> {
    if !profile(levers) {
        return None;
    }
    Some(margins(state, login).map_or_else(|| json!([]), Margins::input))
}

impl Margins {
    fn input(&self) -> Value {
        Value::Array(self.rows.iter().map(|s| s.window.clone()).collect())
    }

    fn update(&mut self, sent: &Value, answers: &Value) {
        self.opening = None;
        self.used = false;
        self.uses = 0;
        self.answered = false;
        // A turn might have ended while the client read was outstanding.
        // Never apply a verdict to a different generation of observations.
        let Some(answers) = answers
            .as_array()
            .filter(|a| a.len() == self.rows.len() && *sent == self.input())
        else {
            return;
        };
        for (series, answer) in self.rows.iter_mut().zip(answers) {
            let pairs = series.window["pairs"].as_array_mut().unwrap();
            if answer["discardLast"] == true {
                pairs.pop();
                self.gaps += 1;
            }
            if pairs.len() > 8 {
                pairs.remove(0);
            }
            series.hold = answer["hold"] == true;
        }
        self.rows
            .retain(|s| !s.window["pairs"].as_array().unwrap().is_empty());
        self.answered = true;
    }
}

fn empty(invocation: &str, time: &str) -> Kept {
    Kept {
        report: Value::Null,
        invocation: invocation.into(),
        kept_at: time.into(),
        ended: None,
        after_single_use: None,
        margins: None,
    }
}

// Issue before discovery. A reply retains this position regardless of how
// many closes reach the writer before it returns.
pub(crate) fn issue(state: &mut State, login: &str, invocation: &str, time: &str) -> u64 {
    let kept = state
        .guard_reports
        .entry(login.into())
        .or_insert_with(|| empty(invocation, time));
    let ledger = &mut kept.margins.get_or_insert_default().ledger;
    ledger.sequence += 1;
    ledger.sequence
}

fn stamp(value: &Value) -> Option<(chrono::DateTime<chrono::FixedOffset>, &str)> {
    value.as_str().and_then(limits::instant)
}

impl Ledger {
    fn append(&mut self, invocation: &str, read: &Value, order: Option<u64>) {
        let Some(at) = stamp(&read["observedAt"]) else {
            return;
        };
        let sequence = order.unwrap_or_else(|| {
            self.sequence += 1;
            self.sequence
        });
        for w in read["windows"].as_array().unwrap() {
            let id = w["id"].as_str().unwrap();
            let epoch = stamp(&w["resetsAt"]);
            let sample = json!({"invocation":invocation,"id":id,"sequence":sequence,
                "observed":read["observedAt"],"resetsAt":w["resetsAt"],"usedPercent":w["usedPercent"],
                "usageAllowed":read["usageAllowed"],"paid":read["paidUsage"]["inUse"]});
            let epochs = self.observations.entry(id.into()).or_default();
            let samples = epochs
                .entry(w["resetsAt"].as_str().unwrap_or("unknown").into())
                .or_default();
            // Retention: the newest reading of each epoch is enough.
            if samples
                .keys()
                .all(|k| k.parse::<u64>().is_ok_and(|n| n < sequence))
            {
                samples.clear();
                samples.insert(sequence.to_string(), sample.clone());
            }
            if let Some(last) = self.latest.get(id) {
                let old = stamp(&last["resetsAt"]).or_else(|| stamp(&last["epoch"]));
                // A missing epoch still advances the order fence. A known
                // later epoch must actually have begun at observation time.
                if last["sequence"].as_u64().is_some_and(|n| n >= sequence)
                    || stamp(&last["observed"]).is_some_and(|prior| at < prior)
                    || epoch
                        .zip(old)
                        .is_some_and(|(end, prev)| end < prev || (end > prev && at < prev))
                {
                    continue;
                }
            }
            self.latest.insert(id.into(), sample);
        }
        self.prune(at);
    }

    // Retention bounds the private ledger. Keep the epochs still live at the
    // latest observation, unknown epochs and each window's latest reading,
    // and the crossings of live or unknown epochs. Decisions read only the
    // `latest` and `crossing` indexes. The history serves REC-007 capture and
    // deduplication of the current invocation, always among the newest.
    fn prune(&mut self, at: (chrono::DateTime<chrono::FixedOffset>, &str)) {
        let live = |epoch: &str| epoch == "unknown" || limits::instant(epoch) > Some(at);
        for (id, epochs) in &mut self.observations {
            let current = self.latest.get(id).map(|l| l["resetsAt"].clone());
            epochs.retain(|epoch, _| {
                live(epoch) || current.as_ref().is_some_and(|r| r.as_str() == Some(epoch))
            });
        }
        self.crossings.retain(|epoch, _| live(epoch));
        for events in self.crossings.values_mut() {
            let excess = events.len().saturating_sub(CROSSINGS_KEPT);
            events.drain(..excess);
        }
    }

    fn deny(&mut self, invocation: &str, read: &Value, paid: bool, time: &str) {
        let at = stamp(&read["observedAt"]).or_else(|| limits::instant(time));
        let mut windows = Vec::new();
        if read["window"]["id"].is_string() {
            windows.push(read["window"].clone());
        } else if let Some(items) = read["windows"].as_array() {
            let reached = items.iter().any(|w| w["state"] == "reached");
            windows.extend(
                items
                    .iter()
                    .filter(|w| !reached || w["state"] == "reached")
                    .cloned(),
            );
        }
        // A report alone may borrow only a window covering its observation.
        // An expired window cannot identify the new epoch.
        if windows.is_empty() {
            windows.extend(
                self.latest
                    .values()
                    .filter(|w| stamp(&w["observed"]) <= at && stamp(&w["resetsAt"]) > at)
                    .cloned(),
            );
        }
        if windows.is_empty() {
            windows.push(Value::Null);
        }
        let reason = if paid {
            "paid-in-use"
        } else {
            "included-spent"
        };
        // Each barrier window keeps its latest crossing, so only a reset
        // reported at or after it can make an unknown epoch known.
        let seen = if stamp(&read["observedAt"]).is_some() {
            read["observedAt"].clone()
        } else {
            json!(time)
        };
        for w in windows {
            let reset = w
                .get("resetsAt")
                .filter(|v| stamp(v) > at)
                .cloned()
                .unwrap_or_default();
            let event = json!({"invocation":invocation,"observedAt":read["observedAt"],"reason":reason,
                "id":w["id"],"resetsAt":reset});
            self.crossings
                .entry(reset.as_str().unwrap_or("unknown").into())
                .or_default()
                .push(event);
            if let Some(last) = w["id"].as_str().and_then(|id| self.latest.get(id))
                && stamp(&reset).is_some_and(|end| {
                    stamp(&last["resetsAt"]).is_some_and(|new| new > end)
                        && stamp(&last["observed"]).is_some_and(|observed| observed >= end)
                })
            {
                continue;
            }
            let barrier = self.crossing.get_or_insert_with(|| {
                json!({"invocation":invocation,
                "observedAt":read["observedAt"],"reason":reason,"windows":[]})
            });
            let required = barrier["windows"].as_array_mut().unwrap();
            merge(
                required,
                json!({"id":w["id"],"resetsAt":reset,"observedAt":seen,
                       "knownAt":reset.is_string().then_some(&seen)}),
            );
        }
        if let Some(at) = at {
            self.prune(at);
        }
    }
}

// A barrier merge is a lattice join (item 747). Per window it keeps three
// independent maxima: the latest crossing (`observedAt`), the furthest known
// reset (`resetsAt`) and the latest report of a reset (`knownAt`). No
// arrival order or REC-007 replay lowers any of them, so a crossing is never
// lost or weakened. Equal instants spelled differently tie-break by text,
// so the join is the same in either order.
fn merge(required: &mut Vec<Value>, mut window: Value) {
    let known_at = |w: &mut Value| {
        if w.get("knownAt").is_none() {
            w["knownAt"] = if w["resetsAt"].is_string() {
                w["observedAt"].clone()
            } else {
                Value::Null
            };
        }
    };
    known_at(&mut window);
    let Some(old) = required.iter_mut().find(|x| x["id"] == window["id"]) else {
        required.push(window);
        return;
    };
    known_at(old);
    for key in ["resetsAt", "observedAt", "knownAt"] {
        if (stamp(&window[key]), window[key].as_str()) > (stamp(&old[key]), old[key].as_str()) {
            old[key] = window[key].take();
        }
    }
}

impl Ledger {
    // An unknown epoch holds until a known reset is observed (item 747). A
    // window's newest reading, observed at or after the window's latest
    // crossing and reporting a reset still ahead then, bounds that epoch:
    // the crossing's reset is no later. Joined through `merge`, so a bound
    // never lowers a reset. A crossing that names no window has no reset
    // to observe and keeps holding.
    fn settle(&mut self) {
        let Some(barrier) = self.crossing.as_mut() else {
            return;
        };
        let required = barrier["windows"].as_array_mut().unwrap();
        let bounds: Vec<_> = required
            .iter()
            .filter(|w| !included::known_reset(w))
            .filter_map(|w| {
                let last = self.latest.get(w["id"].as_str()?)?;
                let at = stamp(&last["observed"])?;
                (stamp(&last["resetsAt"])? > at && stamp(&w["observedAt"])? <= at).then(|| {
                    json!({"id":w["id"],"resetsAt":last["resetsAt"],
                        "observedAt":w["observedAt"],"knownAt":last["observed"]})
                })
            })
            .collect();
        for bound in bounds {
            merge(required, bound);
        }
    }
}

// Crossing events kept per epoch for REC-007 capture and deduplication.
const CROSSINGS_KEPT: usize = 8;

fn profile_key(revision: &Value, levers: &Value) -> Value {
    json!({"revision":revision,"levers":levers})
}

impl Margins {
    fn view<'a>(&'a self, report: &'a Value, confirming: bool) -> included::Ledger<'a> {
        included::Ledger {
            read: self.opening.as_ref().unwrap_or(&Value::Null),
            report: Some(report),
            sequence: self.issued,
            confirming,
            crossing: self.ledger.crossing.as_ref(),
            latest: self
                .ledger
                .latest
                .iter()
                .map(|(id, w)| (id.as_str(), w, w["sequence"].as_u64()))
                .collect(),
        }
    }
}

pub(crate) fn observe(
    reports: &mut BTreeMap<String, Kept>,
    login: &str,
    invocation: &str,
    value: &Value,
    measured: bool,
    time: &str,
) {
    if measured {
        reports
            .entry(login.into())
            .or_insert_with(|| empty(invocation, time))
            .margins
            .get_or_insert_default();
    }
    let Some(kept) = reports.get_mut(login) else {
        return;
    };
    let Some(m) = kept.margins.as_mut() else {
        return;
    };
    let own = kept.invocation == invocation && kept.report.is_object();
    m.ledger
        .append(invocation, value, if own { m.issued } else { None });
    let paid = value["paidUsage"]["inUse"] == true;
    if paid || value["usageAllowed"] == false {
        m.ledger.deny(invocation, value, paid, time);
    }
    m.ledger.settle();
    if own {
        m.rows
            .retain(|s| stamp(&s.window["resetsAt"]) > limits::instant(&kept.kept_at));
        m.opening = Some(value.clone());
        if m.ledger.crossing.is_some()
            && kept.ended.is_none()
            && m.answered
            && let Some(now) = included::observation_key(&json!(time))
            && included::decide(
                m.view(&kept.report, true),
                Default::default(),
                &m.profile["levers"],
                now,
            )
            .is_ok()
        {
            m.ledger.crossing = None;
        }
    }
}

// A successful report can supply negative evidence even without valid
// limits. Process it after its limits so an empty report cannot mask them.
pub(crate) fn observe_report(state: &mut State, login: &str, invocation: &str) {
    let Some(kept) = state
        .guard_reports
        .get_mut(login)
        .filter(|k| k.invocation == invocation)
    else {
        return;
    };
    let Some(m) = kept.margins.as_mut() else {
        return;
    };
    let r = &kept.report;
    let paid = r["paidUsage"]["inUse"] == true || r["reason"] == "paid-in-use";
    if (paid || r["reason"] == "included-spent")
        && !m
            .ledger
            .crossings
            .values()
            .flatten()
            .any(|e| e["invocation"] == invocation)
    {
        m.ledger.deny(invocation, r, paid, &kept.kept_at);
        m.ledger.settle();
    }
}

// REC-007 keeps only validated evidence. No permission, gap refund or
// selected waiter from the rejected trial can enter the retry queue.
pub(crate) struct Pending {
    login: String,
    invocation: String,
    ledger: Ledger,
}
impl Pending {
    pub(crate) fn capture(state: &State, id: &str) -> Option<Self> {
        state.guard_reports.iter().find_map(|(login, k)| {
            let ledger = &k.margins.as_ref()?.ledger;
            let seen = ledger.latest.values().any(|w| w["invocation"] == id)
                || ledger
                    .crossings
                    .values()
                    .flatten()
                    .any(|e| e["invocation"] == id);
            seen.then(|| Self {
                login: login.clone(),
                invocation: id.into(),
                ledger: ledger.clone(),
            })
        })
    }
    pub(crate) fn apply(&self, state: &mut State, time: &str) {
        let kept = state
            .guard_reports
            .entry(self.login.clone())
            .or_insert_with(|| empty(&self.invocation, time));
        let m = kept.margins.get_or_insert_default();
        let old = m.ledger.crossing.take();
        // Replacing the whole ledger with the trial's is sound only because
        // the daemon replays every held record before any later commit
        // (`retry_held` and `replay_held`), so no newer evidence can be lost.
        m.ledger = self.ledger.clone();
        // A rejected trial cannot clear a barrier, even one its own report
        // replaced with a new crossing. Join every earlier barrier window.
        // The trial already settled them against this same `latest`.
        match (&mut m.ledger.crossing, old) {
            (Some(new), Some(old)) => {
                let required = new["windows"].as_array_mut().unwrap();
                for window in old["windows"].as_array().unwrap() {
                    merge(required, window.clone());
                }
            }
            (crossing @ None, old) => *crossing = old,
            (Some(_), None) => {}
        }
        end(
            &mut state.guard_reports,
            &self.login,
            time,
            End::NewerLimits,
            None,
        );
    }
}

// A login whose live levers are the measured profile records every reading,
// a turn's included, before its first ask: any observed crossing is
// recorded (owner, 2026-12-16).
pub(crate) fn measured(state: &State, login: &str, c: &Context) -> bool {
    access::object_by_id(state, &json!(login)).is_some_and(|o| {
        login_type(o, c)
            .and_then(|ty| {
                o["config"]
                    .pointer(ty["spec"]["guard"]["levers"].as_str()?)
                    .cloned()
            })
            .is_some_and(|levers| profile(&levers))
    })
}

pub(crate) fn crossing<'a>(state: &'a State, login: &str) -> Option<&'a Value> {
    margins(state, login)?.ledger.crossing.as_ref()
}

pub(crate) struct Verdict {
    pub failure: Option<String>,
    // A fresh read may confirm a later epoch: ask instead of holding outright.
    pub retry: bool,
    // The known elapsed epochs the hook can check itself (its `crossing` input).
    pub reset: Option<Value>,
    pub crossed: bool,
}

// The live facts the decision needs, resolved from the store by `decision`.
pub(crate) struct Live<'a> {
    pub levers: &'a Value,
    // The login's live revision, absent if the login is gone.
    pub revision: Option<&'a Value>,
    // The approved Agent and its live object. Recovery has none.
    pub agent: Option<(&'a Value, Option<&'a Value>)>,
}

// Resolve policy from the live Type, never the shape of a stored permission.
// Recovery has no approved caller. Its measured permissions need a new ask.
pub(crate) fn decision(
    state: &State,
    login: &str,
    agent: Option<&Value>,
    time: &str,
    c: &Context,
) -> Verdict {
    let object = access::object_by_id(state, &json!(login));
    let ty = object.and_then(|o| login_type(o, c));
    let levers = object
        .and_then(|o| o["config"].pointer(ty.as_ref()?["spec"]["guard"]["levers"].as_str()?))
        .unwrap_or(&Value::Null);
    let live = Live {
        levers,
        revision: object.map(|o| &o["revision"]),
        agent: agent.map(|a| (a, access::object_by_id(state, &a["id"]))),
    };
    judge(state.guard_reports.get(login), &live, time)
}

// The one IMP-013 decision over a login's private ledger. Pure: every path
// (ask, release, discovery, recovery) reaches it through `decision`.
pub(crate) fn judge(kept: Option<&Kept>, live: &Live<'_>, time: &str) -> Verdict {
    let levers = live.levers;
    let m = kept.and_then(|k| k.margins.as_ref());
    let crossed = m.is_some_and(|m| m.ledger.crossing.is_some());
    if m.is_none() && !profile(levers) {
        return Verdict {
            failure: None,
            retry: false,
            reset: None,
            crossed: false,
        };
    }
    let blank = Margins::default();
    let m = m.unwrap_or(&blank);
    let key = live.agent.map(|(a, _)| role(a));
    let invalid = if live.agent.is_none() {
        Some("recovery requires a fresh included-usage check")
    } else if !profile(levers)
        || live
            .revision
            .is_none_or(|r| m.profile != profile_key(r, levers))
    {
        Some("the guard profile or its levers changed")
    } else if live
        .agent
        .is_some_and(|(_, current)| current.is_none_or(|c| Some(role(c)) != key))
    {
        Some("the approved Agent revision or model changed during the guard check")
    } else if !m.answered {
        Some("the guard did not answer the current role margin checks")
    } else {
        None
    };
    let role = included::Role {
        invalid,
        full: m.rows.len() >= 64,
        rows: m
            .rows
            .iter()
            .filter(|s| key.as_ref() == Some(&s.role))
            .map(|s| (&s.window, s.hold))
            .collect(),
    };
    let report = kept
        .filter(|k| k.report.is_object())
        .map_or(&Value::Null, |k| &k.report);
    let now = included::observation_key(&json!(time)).expect("validated evidence time");
    let ruling = included::decide(m.view(report, false), role, levers, now);
    let retry = ruling.as_ref().is_err_and(|h| h.retry_reset);
    // The hook receives only the known resets it must supersede.
    let reset = m
        .ledger
        .crossing
        .as_ref()
        .filter(|_| retry)
        .map(|e| {
            e["windows"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|w| w["id"].is_string() && included::known_reset(w))
                .map(|w| json!({"id":w["id"],"resetsAt":w["resetsAt"]}))
                .collect::<Vec<_>>()
        })
        .filter(|windows| !windows.is_empty())
        .map(|windows| json!({ "windows": windows }));
    Verdict {
        failure: ruling.err().map(|h| h.to_string()),
        retry,
        reset,
        crossed,
    }
}

pub(crate) fn margin_failure(
    state: &State,
    login: &str,
    agent: &Value,
    time: &str,
    c: &Context,
) -> Option<String> {
    decision(state, login, Some(agent), time, c).failure
}

impl Series {
    fn matches(&self, read: &Value, w: &Value) -> bool {
        included::matches(&self.window, read, w)
    }
}

// Reserve gaps at actual dispatch. A cancellation, crash, timeout or missing
// member then needs no special completion path and cannot supply a zero.
fn begin(state: &mut State, i: usize, login: &str, time: &str) {
    let Some(m) = state
        .guard_reports
        .get_mut(login)
        .and_then(|k| k.margins.as_mut())
    else {
        return;
    };
    let Some(read) = &m.opening else { return };
    m.ledger.sequence += 1;
    m.gaps += read["windows"].as_array().unwrap().len() as u64;
    // A reusable report may cover another start after a missing close.
    // Its original read is no longer a baseline for that later attempt.
    let reused = std::mem::replace(&mut m.used, true);
    m.uses += 1;
    let this = &state.invocations[i];
    let key = json!([this["id"], this["attempt"]]);
    let mut overlaps = Vec::new();
    for other in &mut state.invocations {
        if other["state"] == "in-progress"
            && other["margin_start"].is_object()
            && login_resource::id(&other["held_target"]).and_then(Value::as_str) == Some(login)
        {
            other["margin_start"]["overlap"] = json!(true);
            if let Some(peers) = other["margin_start"]["overlaps"].as_array_mut() {
                peers.push(key.clone());
            }
            overlaps.push(json!([other["id"], other["attempt"]]));
        }
    }
    let overlap = reused || !overlaps.is_empty();
    let v = &mut state.invocations[i];
    v["margin_start"] = json!({"invocation":v["id"],"attempt":v["attempt"],"time":time,
        "role":role(&v["held_target"]),"overlap":overlap,"reused":reused,"overlaps":overlaps,"limits":read,"sequence":m.ledger.sequence,"report":v["guard_invocation"]});
}

pub(crate) fn close(state: &mut State, v: &Value, end: &Value) {
    let start = &v["margin_start"];
    let Some(login) = login_resource::id(&v["held_target"]).and_then(Value::as_str) else {
        return;
    };
    let Some(m) = state
        .guard_reports
        .get_mut(login)
        .and_then(|k| k.margins.as_mut())
    else {
        return;
    };
    let before = &start["limits"];
    let after = &end["data"]["limits"];
    let agent = &v["held_target"];
    let key = role(agent);
    if start["overlap"] != false
        || start["invocation"] != v["id"]
        || start["attempt"] != v["attempt"]
        || end["data"]["invocation"] != v["id"]
        || end["data"]["attempt"] != v["attempt"]
        || start["role"] != key
        || agent["revision"] != v["revision"]
        || agent["config"]["model"].as_str().is_none_or(str::is_empty)
        || before["client"] != after["client"]
        || after["usageAllowed"] != true
        || after["paidUsage"]["inUse"] == true
        || after.get("windowsOmitted").is_some()
        || end["data"].get("usageDropped").is_some()
        || end["data"].get("usage").is_some_and(|usage| {
            usage["client"] != after["client"]
                || usage["models"].as_object().is_none_or(|models| {
                    models.len() != 1
                        || !models.contains_key(agent["config"]["model"].as_str().unwrap())
                })
        })
    {
        return;
    }
    let Some((at, finished)) = stamp(&after["observedAt"]).zip(stamp(&end["time"])) else {
        return;
    };
    // Keep all fractional digits. Equal observation stamps require the
    // invocation's own later sample in the controller sequence.
    if stamp(&start["time"]).is_none_or(|sent| at < sent)
        || stamp(&before["observedAt"]).is_none_or(|earlier| at < earlier)
        || at > finished
        || finished.0 - at.0 >= Duration::seconds(60)
    {
        return;
    }
    for window in before["windows"].as_array().unwrap() {
        let Some(last) = after["windows"].as_array().unwrap().iter().find(|w| {
            w["id"] == window["id"]
                && w["resetsAt"] == window["resetsAt"]
                && w["scope"] == window["scope"]
                && w["windowMinutes"] == window["windowMinutes"]
                && w["usedPercent"].is_number()
                && stamp(&w["resetsAt"]).is_some_and(|reset| reset > at)
        }) else {
            continue;
        };
        if !m
            .ledger
            .latest
            .get(window["id"].as_str().unwrap())
            .is_some_and(|sample| {
                sample["invocation"] == v["id"]
                    && sample["sequence"]
                        .as_u64()
                        .zip(start["sequence"].as_u64())
                        .is_some_and(|(close, dispatch)| close > dispatch)
            })
        {
            continue;
        }
        let pos = m
            .rows
            .iter()
            .position(|s| s.role == key && s.matches(before, window));
        let series = if let Some(i) = pos {
            &mut m.rows[i]
        } else {
            if m.rows.len() >= 64 {
                continue;
            }
            m.rows.push(Series {role:key.clone(),hold:false,window:json!({
                "client":before["client"],"id":window["id"],"resetsAt":window["resetsAt"],"pairs":[]
            })});
            m.rows.last_mut().unwrap()
        };
        let pairs = series.window["pairs"].as_array_mut().unwrap();
        if pairs.len() < 9 {
            pairs.push(json!([window["usedPercent"], last["usedPercent"]]));
            m.gaps -= 1;
        }
    }
}
