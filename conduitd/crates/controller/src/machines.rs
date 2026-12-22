//! MCH-021. Only the embedding that requested a provider observation can return it.
//! Neither entry point is a request or a deserializable controller Input.
use super::*;
use crate::limits::instant;

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Report {
    /// Start of the unknown status for facts that have never been reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    initial: Option<String>,
    // Only admission can write the confirmed pin. Observations never set it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) admitted_runtime: Option<String>,
    outstanding: Option<Binding>,
    observed: BTreeMap<String, Observation>,
    mismatch: Option<Mismatch>,
    legacy: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) pin: Option<admission::Pin>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Mismatch {
    since: String,
    heartbeat: String,
    source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    platform: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Binding {
    id: String,
    revision: String,
    provider: String,
    issued: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    confirmation: Option<admission::Request>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Observation {
    value: Option<Value>,
    heartbeat: Option<String>,
    transition: String,
    source: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Fact {
    pub name: String,
    pub value: Value,
    pub observed_at: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ticket {
    pub machine: String,
    pub id: String,
}

fn controller(objects: &[Value]) -> Option<&Value> {
    objects
        .iter()
        .find(|o| o["kind"] == "Machine" && o["first_start"] == true && o.get("spec").is_none())
}

fn subject<'a>(state: &'a State, id: &str) -> std::result::Result<(&'a Value, &'a str), Fault> {
    let Some(m) = state
        .objects
        .iter()
        .find(|o| o["id"] == id && o["kind"] == "Machine")
    else {
        return Err(("MCH-021", "No Machine has that ID."));
    };
    if m.get("spec").is_some() {
        return Err(("LIF-012", "A template has no Machine status."));
    }
    if m["state"] == "retired" {
        return Err(("LIF-015", "The Machine is retired."));
    }
    if m["first_start"] == true {
        return Err((
            "MCH-021",
            "Only the startup report supplies facts for the controller's Machine.",
        ));
    }
    let provider = match m.get("host") {
        Some(host) => access::object_by_id(state, host),
        None => controller(&state.objects),
    }
    .filter(|o| o["kind"] == "Machine" && o.get("spec").is_none())
    .and_then(|o| o["id"].as_str())
    .ok_or(("MCH-019", "The provider's Machine is missing."))?;
    Ok((m, provider))
}

pub(super) type Fault = (&'static str, &'static str);

fn result(state: &State, outcome: std::result::Result<Transition, Fault>) -> Transition {
    let mut t = match outcome {
        Ok(t) => t,
        Err((rule, why)) => {
            let mut t = Transition::empty(state.clone());
            let reason = if rule == "CLT-011" {
                "refused"
            } else {
                "invalid"
            };
            t.reply = json!({"accepted":false,"reason":reason,"diagnostics":[{
                "level":"error","ruleId":rule,"message":{"text":format!("Machine observation rejected under {rule}. {why} Nothing changed.")}
            }]});
            t
        }
    };
    let rule = t.reply["diagnostics"][0]["ruleId"]
        .as_str()
        .unwrap_or("MCH-021");
    t.decisions.push(decision(
        "machine-observation",
        &[rule],
        &["DL5"],
        json!({"accepted":t.reply["accepted"] != false}),
        vec![],
    ));
    t
}

/// Issue at most one outstanding observation per Machine. A newer issue supersedes
/// the old ticket, even when the clock readings are equal.
pub fn request_machine_observation(
    state: &State,
    machine: &str,
    evidence: &Evidence,
) -> Transition {
    request(state, machine, evidence, None)
}

/// A deliberate request by the embedding. An ordinary poll carries no such purpose.
pub fn request_guest_confirmation(
    state: &State,
    machine: &str,
    evidence: &Evidence,
    context: &Context,
    purpose: admission::Confirmation<'_>,
) -> Transition {
    let mut t = request(state, machine, evidence, Some((context, purpose)));
    if t.reply["diagnostics"][0]["ruleId"] == "CLT-011" {
        let choices = purpose.verification.acceptable();
        let message = &mut t.reply["diagnostics"][0]["message"]["text"];
        if let Some(text) = message.as_str() {
            let acceptable = if choices.is_empty() {
                format!(
                    "Require host-runtime and all policy steps {:?}.",
                    purpose.verification.required
                )
            } else {
                format!(
                    "Acceptable verification steps are {}.",
                    choices.join(" or ")
                )
            };
            *message = json!(format!("{text} {acceptable}"));
        }
    }
    t
}

fn request(
    state: &State,
    machine: &str,
    evidence: &Evidence,
    purpose: Option<(&Context, admission::Confirmation<'_>)>,
) -> Transition {
    result(
        state,
        (|| {
            let (m, provider) = subject(state, machine)?;
            let revision = m["revision"]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or(("OBS-001", "The Machine has no revision."))?;
            let time = instant(&evidence.time).ok_or(("OBS-002", "The issue time is invalid."))?;
            if state.machine_reports.get(machine).is_some_and(|r| {
                r.outstanding
                    .as_ref()
                    .is_some_and(|b| instant(&b.issued) > Some(time))
                    || r.observed.values().any(|o| {
                        instant(&o.transition) > Some(time)
                            || o.heartbeat.as_deref().and_then(instant) > Some(time)
                    })
            }) {
                return Err(("OBS-002", "The clock precedes a previous observation."));
            }
            let mut t = Transition::empty(state.clone());
            let next = &mut t.state;
            restore_history(next);
            admission::expire_with_feed(next, &mut t.feed, &evidence.time);
            let confirmation = purpose
                .map(|(c, p)| admission::prepare(next, m, provider, &evidence.time, c, p))
                .transpose()?;
            let id = Allocation {
                evidence,
                cursor: 0,
            }
            .next(next)
            .ok()
            .filter(|s| !s.is_empty())
            .ok_or(("MCH-021", "A fresh observation ID is required."))?;
            next.machine_reports
                .entry(machine.into())
                .or_default()
                .outstanding = Some(Binding {
                id: id.clone(),
                revision: revision.into(),
                provider: provider.into(),
                issued: evidence.time.clone(),
                confirmation,
            });
            t.reply = json!({"observation":{"machine":machine,"id":id},"provider":provider});
            Ok(t)
        })(),
    )
}

/// Validate origin, revision, times and every fact before consuming the ticket.
pub fn machine_report(
    state: &State,
    ticket: &Ticket,
    provider: &str,
    facts: &[Fact],
    evidence: &Evidence,
    c: &Context,
) -> Transition {
    let mut t = result(
        state,
        (|| {
            let (m, expected) = subject(state, &ticket.machine)?;
            let binding = state
                .machine_reports
                .get(&ticket.machine)
                .and_then(|r| r.outstanding.as_ref())
                .filter(|b| b.id == ticket.id)
                .ok_or((
                    "MCH-021",
                    "There is no outstanding observation with that ID for this Machine.",
                ))?;
            if binding.provider != provider || provider != expected {
                return Err(("MCH-021", "The provider does not match the observation."));
            }
            if m["revision"] != binding.revision {
                return Err(("OBS-001", "The Machine revision has changed."));
            }
            let ty = inventory::object_type(m, c)
                .map_err(|_| ("CTR-019", "The Machine Type is missing."))?;
            let mut t = Transition::empty(state.clone());
            let next = &mut t.state;
            let report = next.machine_reports.get_mut(&ticket.machine).unwrap();
            let source = format!(
                "urn:conduit:machine:{}",
                percent_encoding::utf8_percent_encode(provider, percent_encoding::NON_ALPHANUMERIC)
            );
            report.observe(
                m,
                &ty["spec"],
                facts,
                &binding.issued,
                &evidence.time,
                &source,
            )?;
            report.outstanding = None;
            // Sharing and every loss consume IDs from the same report.
            // A short supply discards the whole trial, including the ticket change.
            let mut allocation = Allocation {
                evidence,
                cursor: 0,
            };
            let runtime_changed = admission::reported(
                next,
                &mut t.feed,
                m,
                ticket,
                binding.confirmation.as_ref(),
                &mut allocation,
            )?;
            let observed = facts
                .iter()
                .map(|f| f.observed_at.as_str())
                .max()
                .unwrap_or(&evidence.time);
            crate::feed::machine(next, &mut t.feed, &ticket.machine, &source, observed);
            let mut reply = json!({"accepted":true});
            if binding.confirmation.is_some()
                && let Some(action) = admission::open(next, &m["id"], "admission")
            {
                reply["pendingAction"] = json!([action]);
            }
            if runtime_changed {
                let fault = (
                    "REC-007",
                    "Cannot record all Instance losses. Retry with fresh record IDs.",
                );
                crate::instances::runtime_changed_on(&mut t, &mut allocation, c, &ticket.machine)
                    .map_err(|_| fault)?;
            }
            t.reply = reply;
            Ok(t)
        })(),
    );
    // Reports return their own Transition outside step_reviewed. Commit
    // changes to the visibility of live Instances with the Machine status.
    if t.reply["accepted"] == true {
        crate::instances::connectivity(&mut t);
    }
    t
}

const NAMES: &[(&str, &str)] = &[
    ("hostname", "hostname"),
    ("os", "os"),
    ("arch", "arch"),
    ("runtime", "runtime"),
    ("runtimeVersion", "runtime-version"),
    ("capacity", "capacity"),
    ("reachable", "reachable"),
    ("runtimeIdentity", "runtime-identity"),
    ("providerId", "provider-id"),
    ("conduitdVersion", "conduitd-version"),
    ("neighbors", "neighbors"),
    ("socketHolders", "socket-holders"),
];

fn isolated(spec: &Value) -> bool {
    matches!(spec["isolation"].as_str(), Some("container" | "vm"))
}

fn applies(name: &str, spec: &Value) -> bool {
    match name {
        "neighbors" | "socketHolders" => isolated(spec),
        "conduitdVersion" => spec["kind"] == "computer",
        _ => NAMES.iter().any(|(n, _)| name == *n),
    }
}

fn text(v: &Value) -> bool {
    v.as_str().is_some_and(|s| !s.trim().is_empty())
}

fn valid(name: &str, v: &Value) -> bool {
    match name {
        "reachable" => v.is_boolean(),
        "capacity" => v.as_object().is_some_and(|map| {
            !map.is_empty()
                && map
                    .iter()
                    .all(|(k, v)| !k.is_empty() && v.as_f64().is_some_and(|n| n >= 0.0))
        }),
        "os" | "arch" => v.as_str().is_some_and(|s| {
            !s.is_empty()
                && s.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
        }),
        "neighbors" | "socketHolders" => {
            let mut seen = BTreeSet::new();
            v.as_array().is_some_and(|items| {
                items.iter().all(|item| {
                    text(&item["id"])
                        && seen.insert(item["id"].as_str().unwrap())
                        && item.get("name").is_none_or(text)
                        && item
                            .as_object()
                            .unwrap()
                            .keys()
                            .all(|k| matches!(k.as_str(), "id" | "name"))
                })
            })
        }
        _ => text(v),
    }
}

fn status(value: Option<&Value>) -> &'static str {
    match value {
        None => "unknown",
        Some(Value::Bool(false)) => "false",
        Some(_) => "true",
    }
}

impl Report {
    pub(super) fn registered(time: &str) -> Self {
        Self {
            initial: Some(time.into()),
            ..Self::default()
        }
    }

    pub(super) fn value(&self, key: &str) -> Option<&Value> {
        self.observed.get(key)?.value.as_ref()
    }

    pub(super) fn runtime_blocked(&self) -> bool {
        self.pin
            .as_ref()
            .is_some_and(|p| p.changed.is_some() || self.admitted_runtime.is_none())
    }

    pub(super) fn runtime_observation(&self) -> Option<(String, String, String)> {
        let o = self.observed.get("runtimeIdentity")?;
        Some((
            o.value.as_ref()?.as_str()?.into(),
            o.heartbeat.clone()?,
            o.source.clone(),
        ))
    }

    pub(super) fn facts(&self) -> Value {
        self.observed
            .iter()
            .filter_map(|(name, o)| o.value.as_ref().map(|v| (name.clone(), v.clone())))
            .collect::<serde_json::Map<_, _>>()
            .into()
    }

    fn observe(
        &mut self,
        m: &Value,
        spec: &Value,
        facts: &[Fact],
        issued: &str,
        now: &str,
        source: &str,
    ) -> std::result::Result<(), Fault> {
        let mut names = BTreeSet::new();
        if facts.iter().any(|f| !names.insert(&f.name)) {
            return Err(("MCH-021", "A fact was supplied twice."));
        }
        let clock = (
            "OBS-002",
            "The observation time is invalid or outside the request interval.",
        );
        let start = instant(issued).ok_or(clock)?;
        let end = instant(now).ok_or(clock)?;
        if start > end {
            return Err(clock);
        }
        for f in facts {
            if !applies(&f.name, spec) || !valid(&f.name, &f.value) {
                return Err(("MCH-021", "A fact is invalid for this Machine Type."));
            }
            if !(start..=end).contains(&instant(&f.observed_at).ok_or(clock)?) {
                return Err(clock);
            }
        }
        for &(name, _) in NAMES.iter().filter(|(name, _)| applies(name, spec)) {
            let old = self.observed.get(name);
            let fact = facts.iter().find(|f| f.name == name);
            let value = fact.map(|f| f.value.clone());
            let transition = match (old, fact) {
                (Some(o), _) if status(o.value.as_ref()) == status(value.as_ref()) => {
                    o.transition.clone()
                }
                (_, Some(f)) => f.observed_at.clone(),
                (Some(_), None) => now.into(),
                // First omission is not a change. An old document can lack
                // even the registration clock if it was purged before upgrade.
                (None, None) => match &self.initial {
                    Some(time) => time.clone(),
                    None => continue,
                },
            };
            let heartbeat = fact
                .map(|f| f.observed_at.clone())
                .or_else(|| old?.heartbeat.clone());
            self.observed.insert(
                name.into(),
                Observation {
                    value,
                    transition,
                    heartbeat,
                    source: source.into(),
                },
            );
        }
        // An omitted component cannot prove that a previous mismatch cleared.
        if let (Some(declared), Some(os), Some(arch)) = (
            m["platform"].as_str(),
            self.value("os").and_then(Value::as_str),
            self.value("arch").and_then(Value::as_str),
        ) {
            if format!("{os}/{arch}") == declared {
                self.mismatch = None;
            } else {
                let heartbeat = facts
                    .iter()
                    .filter(|f| matches!(f.name.as_str(), "os" | "arch"))
                    .max_by_key(|f| instant(&f.observed_at))
                    .unwrap()
                    .observed_at
                    .clone();
                self.mismatch = Some(Mismatch {
                    platform: Some(format!("{os}/{arch}")),
                    since: self
                        .mismatch
                        .as_ref()
                        .map_or_else(|| heartbeat.clone(), |m| m.since.clone()),
                    heartbeat,
                    source: source.into(),
                });
            }
        }
        Ok(())
    }

    pub(super) fn first_start(
        declaration: &Value,
        machine: &Machine,
        hostname: &str,
        time: &str,
    ) -> Result<Self> {
        let mut report = Report::registered(time);
        report.observe_start(declaration, machine, hostname, time)?;
        report.legacy = Some(json!({"hostname":hostname,"labels":machine.labels}));
        Ok(report)
    }

    fn observe_start(
        &mut self,
        declaration: &Value,
        machine: &Machine,
        hostname: &str,
        time: &str,
    ) -> Result<()> {
        let labels = &machine.labels;
        let mut facts = vec![];
        for (name, value) in [
            ("hostname", json!(hostname)),
            ("os", json!(labels["kubernetes.io/os"])),
            ("arch", json!(labels["kubernetes.io/arch"])),
            ("reachable", json!(machine.state == "reachable")),
            ("conduitdVersion", json!(machine.conduitd_version)),
        ] {
            if !value.is_null() {
                facts.push(Fact {
                    name: name.into(),
                    value,
                    observed_at: time.into(),
                });
            }
        }
        self.observe(
            declaration,
            &json!({"kind":"computer"}),
            &facts,
            time,
            time,
            "urn:conduit:first-start",
        )
        .map_err(|(rule, why)| format!("Startup report rejected under {rule}. {why}"))
    }
}

/// A restart supplies a new observation, never a new declaration or runner input.
pub(super) fn refresh_controller(
    state: &mut State,
    batch: &mut crate::feed::Batch,
    machine: &Machine,
    hostname: &str,
    time: &str,
) -> Result<()> {
    let m = controller(&state.objects)
        .ok_or("FST-001: the controller's Machine is missing at restart.")?;
    let id = m["id"]
        .as_str()
        .ok_or("FST-001: the controller's Machine has no ID.")?;
    let report = state
        .machine_reports
        .entry(id.into())
        .or_insert_with(|| historical_report(m, id, &state.records));
    // REC-009 journals a change. Replaying the identical heartbeat is a no-op.
    let previous = report.clone();
    report.observe_start(m, machine, hostname, time)?;
    if *report != previous {
        crate::feed::machine(state, batch, id, "controller", time);
    }
    Ok(())
}

/// Old stores put these two fields in status. Never pass a whole status or
/// substitute another Machine's evidence, even on a stop.
#[cfg(test)]
pub(super) fn legacy(state: &State, m: &Value) -> Result<Value> {
    let input = m["id"]
        .as_str()
        .and_then(|id| state.machine_reports.get(id))
        .and_then(|r| r.legacy.as_ref())
        .unwrap_or(&m["status"]);
    if !text(&input["hostname"])
        || input["labels"]["kubernetes.io/hostname"] != input["hostname"]
        || !text(&input["labels"]["kubernetes.io/os"])
        || !text(&input["labels"]["kubernetes.io/arch"])
        || !input["labels"]
            .as_object()
            .is_some_and(|labels| labels.values().all(Value::is_string))
    {
        return Err("Missing reported Machine hostname or labels (MCH-021). No runner instruction was issued.".into());
    }
    Ok(json!({"hostname":input["hostname"],"labels":input["labels"]}))
}

/// The store markers did not change. Convert a pre-conversion condition on read,
/// including a sign-in hold, before anyone can act on it.
pub(super) fn read_objects<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<Vec<Value>, D::Error> {
    let mut objects = Vec::<Value>::deserialize(d)?;
    fn normalize(c: &mut Value) {
        for key in ["type", "reason", "status"] {
            let Some(value) = c.get_mut(key).filter(|v| {
                v.as_str()
                    .is_some_and(|s| s.starts_with(char::is_uppercase))
            }) else {
                continue;
            };
            let mut converted = String::new();
            for ch in value.as_str().unwrap().chars() {
                if ch.is_ascii_uppercase() && !converted.is_empty() {
                    converted.push('-');
                }
                converted.push(ch.to_ascii_lowercase());
            }
            *value = json!(converted);
        }
    }
    for o in &mut objects {
        if let Some(current) = o
            .pointer_mut("/status/conditions")
            .and_then(Value::as_array_mut)
        {
            for c in current {
                normalize(c);
            }
        }
        if let Some(old) = o.get_mut("past_conditions").and_then(Value::as_array_mut) {
            for c in old.iter_mut().filter_map(|past| past.get_mut("condition")) {
                normalize(c);
            }
        }
    }
    Ok(objects)
}

struct Fitness<'a> {
    cause: Option<&'a Value>,
    reason: Option<&'static str>,
    local: bool,
    reachable: Option<bool>,
    disconnected: bool,
}

fn fitness<'a>(s: &'a State, m: &'a Value) -> Fitness<'a> {
    let mut fit = Fitness {
        cause: None,
        reason: None,
        local: false,
        reachable: None,
        disconnected: false,
    };
    let mut seen = BTreeSet::new();
    let mut current = m;
    let mut immediate = None;
    loop {
        if !seen.insert(current["id"].as_str()) {
            fit.reason = Some("has a host cycle");
            fit.cause = immediate;
            break;
        }
        let report = current["id"]
            .as_str()
            .and_then(|id| s.machine_reports.get(id));
        let reachable = report
            .and_then(|r| r.value("reachable"))
            .and_then(Value::as_bool);
        let disconnected =
            current["status"]["disconnected"] == true || current["state"] == "disconnected";
        fit.disconnected |= disconnected;
        if immediate.is_none() || reachable == Some(false) {
            fit.reachable = reachable;
        }
        if disconnected {
            fit.reachable = Some(false);
        }
        let reason = if current["state"] == "retired" {
            Some("is retired")
        } else if disconnected {
            Some("is disconnected")
        } else if report.is_some_and(Report::runtime_blocked) {
            Some("has a permanent runtime identity change (MCH-026)")
        } else if report.is_some_and(|r| r.mismatch.is_some()) {
            Some("has a reported platform mismatch")
        } else if reachable == Some(false) && current["first_start"] != true {
            // MCH-011 excludes the controller's own Machine.
            Some("is unreachable")
        } else if current["state"] != "ready" {
            Some("is not yet admitted")
        } else {
            None
        };
        if let Some(reason) = reason {
            fit.local |= immediate.is_none();
            fit.reason.get_or_insert(reason);
            fit.cause = immediate;
        }
        let Some(host) = current.get("host") else {
            break;
        };
        let Some(parent) = access::object_by_id(s, host)
            .filter(|o| o["kind"] == "Machine" && o.get("spec").is_none())
        else {
            fit.reason = Some("has a missing host");
            fit.cause = immediate;
            break;
        };
        immediate.get_or_insert(parent);
        current = parent;
    }
    fit
}

pub(super) fn available(state: &State, machine: &Value) -> bool {
    fitness(state, machine).reason.is_none()
}

/// Return the usable binding. Revocation or a verified identity change blocks
/// use permanently while status retains the signed pin.
pub fn admitted_runtime<'a>(state: &'a State, machine: &str) -> Option<&'a str> {
    let report = state.machine_reports.get(machine)?;
    if report.runtime_blocked() {
        return None;
    }
    report.admitted_runtime.as_deref().filter(|s| !s.is_empty())
}

pub(super) fn unready(s: &State, object: &Value) -> Option<String> {
    let placement = object.get("machine")?;
    // Only a resolved placement has readiness. Preserve placement diagnostics
    // (including INST-009) and require an actual Machine at the runner boundary.
    let m = access::object_by_id(s, placement)?;
    let fit = fitness(s, m);
    let reason = fit.reason?;
    let name = m["name"].as_str().unwrap_or("unknown");
    if let Some(host) = fit.cause.filter(|_| !fit.local) {
        let host = host["name"].as_str().unwrap_or("unknown");
        Some(format!(
            "Machine {name} cannot be used while its host {host} {reason}"
        ))
    } else {
        Some(format!("Machine {name} {reason}"))
    }
}

pub(super) fn placed_on(o: &Value, m: &Value) -> bool {
    matches!(o["kind"].as_str(), Some("Agent" | "Resource"))
        && o.get("spec").is_none()
        && access::id(&o["machine"]) == &m["id"]
}

fn sharing(report: &Report) -> Value {
    let mut view = json!({"neighbors":report.value("neighbors").and_then(Value::as_array).map(|v| json!(v.len())).unwrap_or(json!("unknown")),
        "socketHolders":report.value("socketHolders").cloned().unwrap_or(json!("unknown"))});
    if let Some(latest) = ["neighbors", "socketHolders"]
        .iter()
        .filter_map(|key| report.observed.get(*key))
        .filter(|o| o.value.is_some())
        .max_by_key(|o| o.heartbeat.as_deref().and_then(instant))
    {
        view["observedAt"] = json!(latest.heartbeat);
        view["source"] = json!(latest.source);
    }
    view
}

/// Recover pre-report documents inside a writing transition. Do this before
/// purge can remove the only original clock. Opening a store commits nothing.
pub(super) fn restore_history(s: &mut State) {
    for m in &s.objects {
        if m["kind"] != "Machine" || m.get("spec").is_some() {
            continue;
        }
        let Some(id) = m["id"].as_str() else { continue };
        if !s.machine_reports.contains_key(id) {
            s.machine_reports
                .insert(id.into(), historical_report(m, id, &s.records));
        }
    }
}

fn historical_report(m: &Value, id: &str, records: &[Value]) -> Report {
    let first = m["first_start"] == true;
    let time = records
        .iter()
        .find(|record| {
            record["type"] == "object-change"
                && record["data"]["target"] == id
                && if first {
                    record["data"]["cause"] == "first-start"
                } else {
                    record["data"]["action"] == "registered"
                }
        })
        .and_then(|record| record["time"].as_str());
    let mut r = Report {
        initial: time.map(str::to_owned),
        ..Report::default()
    };
    if !first {
        return r;
    }
    let input = &m["status"];
    let labels = &input["labels"];
    r.legacy = Some(json!({"hostname":input["hostname"],"labels":labels}));
    let Some(time) = time else { return r };
    for (name, v) in [
        ("hostname", &input["hostname"]),
        ("os", &labels["kubernetes.io/os"]),
        ("arch", &labels["kubernetes.io/arch"]),
    ] {
        if text(v) {
            r.observed.insert(
                name.into(),
                Observation {
                    value: Some(v.clone()),
                    heartbeat: Some(time.into()),
                    transition: time.into(),
                    source: "urn:conduit:first-start".into(),
                },
            );
        }
    }
    r
}

pub(super) fn project(
    s: &State,
    m: &Value,
    c: &Context,
    inspect: Option<&Value>,
    view: &mut Value,
) -> Result<()> {
    let ty = inventory::object_type(m, c)?;
    let spec = &ty["spec"];
    let fit = fitness(s, m);
    let admitted = m["first_start"] == true || m["state"] == "ready";
    let empty = Report::default();
    let report = m["id"]
        .as_str()
        .and_then(|id| s.machine_reports.get(id))
        .unwrap_or(&empty);
    view["available"] = json!(fit.reason.is_none());
    view["reachable"] = fit.reachable.map_or(json!("unknown"), Value::Bool);
    if let Some(isolation) = spec.get("isolation") {
        view["isolation"] = isolation.clone();
    }
    if fit.disconnected {
        view["disconnected"] = json!(true);
    }
    if isolated(spec) && admitted {
        view["sharing"] = sharing(report);
    }
    if admitted && let Some(pin) = &report.pin {
        view["pinnedRuntimeIdentity"] = json!(pin.runtime);
    }
    let Some(caller) = inspect else {
        return Ok(());
    };
    if let Some(host) = fit.cause {
        view["cause"] = inventory::object(host);
    }
    if m.get("host").is_none()
        && m["first_start"] != true
        && let Some(root) = controller(&s.objects)
    {
        view["under"] = inventory::object(root);
    }
    let mut blocking = vec![];
    let mut resources = vec![];
    for item in &s.objects {
        if item["kind"] == "Resource"
            && placed_on(item, m)
            && access::may_inspect(s, caller, item, c)?
        {
            resources.push(inventory::object(item));
        }
        if fit.reason.is_some()
            && item["kind"] == "Machine"
            && item.get("spec").is_none()
            && access::id(&item["host"]) == &m["id"]
            && access::may_inspect(s, caller, item, c)?
        {
            blocking.push(inventory::object(item));
        }
    }
    view["resources"] = json!(resources);
    view["blocking"] = json!(blocking);
    let mut conditions = vec![];
    let mut facts = json!({});
    for &(key, kind) in NAMES {
        if (!admitted && key != "reachable") || !applies(key, spec) {
            continue;
        }
        let observation = report.observed.get(key);
        // condition.v1 requires a real transition time. If an old store lost
        // that clock, a read cannot establish it.
        let Some(transition) = observation
            .map(|o| &o.transition)
            .or(report.initial.as_ref())
        else {
            continue;
        };
        let observed = observation.and_then(|o| o.value.as_ref());
        if let Some(v) = observed {
            facts[key] = v.clone();
        }
        let mut condition = json!({"type":format!("machine-{kind}"),"status":status(observed),
            "reason": if observed.is_some() {"observed"} else {"not-observed"},
            "message": if observed.is_some(){format!("The provider reported {key}.")}else{format!("No current observation of {key} is available.")},
            "lastTransitionTime":transition,
            "source":observation.map_or("urn:conduit:machine",|o| &o.source)});
        if let Some(t) = observation.and_then(|o| o.heartbeat.as_ref()) {
            condition["lastHeartbeatTime"] = json!(t);
        }
        conditions.push(condition);
    }
    if let Some(mismatch) = &report.mismatch {
        let declared = m["platform"].as_str().unwrap_or_default();
        let mut message =
            format!("The reported platform differs from the declared platform {declared}.");
        if admitted && let Some(platform) = &mismatch.platform {
            message =
                format!("The provider reports {platform} but the Machine declares {declared}.");
        }
        conditions.push(
            json!({"type":"machine-platform-mismatch","status":"true","reason":"platform-mismatch",
            "message":message,"lastTransitionTime":mismatch.since,"source":mismatch.source,
            "lastHeartbeatTime":mismatch.heartbeat}),
        );
    }
    if admitted
        && let Some(pin) = &report.pin
        && let Some(change) = &pin.changed
    {
        conditions.push(json!({"type":"machine-runtime-changed","status":"true",
            "reason":"runtime-changed","source":change.source,"lastTransitionTime":change.at,
            "lastHeartbeatTime":change.at,
            "message":format!("MCH-026 permanently blocks this Machine. The admitted runtime was {} and the provider reported {}. Register the replacement as a new Machine.",pin.runtime,change.runtime)}));
    }
    view["facts"] = facts;
    view["conditions"] = json!(conditions);
    Ok(())
}

#[cfg(test)]
pub(crate) fn admit_fixture(state: &mut State, machine: &str, pin: &str) {
    state
        .machine_reports
        .entry(machine.into())
        .or_default()
        .admitted_runtime = Some(pin.into());
}

pub(crate) fn revoke_runtime(state: &mut State, machine: &str) {
    if let Some(report) = state.machine_reports.get_mut(machine) {
        report.admitted_runtime = None;
    }
}

pub fn guest_facts(state: &State, machine: &str) -> Option<Value> {
    let report = state.machine_reports.get(machine)?;
    let hostname = report.value("hostname")?;
    // Status reports individual facts. Use the standard Machine label
    // names only for current, label-shaped values from this same guest.
    let mut labels = json!({});
    for name in ["hostname", "os", "arch"] {
        if let Some(value) = report.value(name).and_then(Value::as_str)
            && !value.is_empty()
            && value.len() <= 63
            && value.as_bytes()[0].is_ascii_alphanumeric()
            && value.as_bytes()[value.len() - 1].is_ascii_alphanumeric()
            && value
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        {
            labels[format!("kubernetes.io/{name}")] = json!(value);
        }
    }
    Some(json!({"hostname":hostname, "labels":labels}))
}

pub fn guest_isolation(machine: &Value, core: &str) -> Option<&'static str> {
    ["container", "vm"]
        .into_iter()
        .find(|iso| registration::provider_guest(machine, iso, core))
}

// Only a provider guest defaults to this computer. A separate computer
// without a host has its own role.
pub(crate) fn controller_hosts(s: &State, machine: &Value) -> bool {
    controller(&s.objects).is_some_and(|host| {
        machine.get("host").map_or_else(
            || {
                machine["type"]
                    .as_str()
                    .and_then(|t| t.split_once('#'))
                    .is_some_and(|(core, _)| guest_isolation(machine, core).is_some())
            },
            |h| access::id(h) == &host["id"],
        )
    })
}

pub(crate) fn execution_provider(
    state: &State,
    machine: &Value,
    c: &Context,
) -> std::result::Result<String, (&'static str, String)> {
    let name = machine["name"].as_str().unwrap_or("unknown");
    let refusal = |rule, why: &str| {
        (
            rule,
            format!(
                "Machine {name} {why} ({rule}). Check its admission and Machine provider before setup."
            ),
        )
    };
    let id = machine["id"]
        .as_str()
        .ok_or_else(|| refusal("MCH-009", "has no identity"))?;
    if machine["first_start"] == true {
        return Ok(id.into());
    }
    if machine["state"] != "ready" || admitted_runtime(state, id).is_none() {
        return Err(refusal(
            "MCH-009",
            "has no admitted runtime identity (MCH-026)",
        ));
    }
    if guest_isolation(machine, &c.core_package).is_none() || !controller_hosts(state, machine) {
        return Err(refusal(
            "MCH-019",
            "needs a supported guest Type and this computer as host",
        ));
    }
    let op = c.qualified("start-instance.v1");
    let mut providers = state.objects.iter().filter(|o| {
        o["kind"] == "Resource"
            && o.get("spec").is_none()
            && o["state"] != "retired"
            && o["resolved_implementations"].get(&op).is_some()
            && access::object_by_id(state, &o["owner"])
                .is_some_and(|p| p["kind"] == "Pool" && p["name"] == "core")
    });
    match (providers.next(), providers.next()) {
        (Some(p), None) if p["id"].is_string() => Ok(p["id"].as_str().unwrap().into()),
        _ => Err(refusal(
            "PRV-013",
            "requires exactly one core-owned Machine provider",
        )),
    }
}
