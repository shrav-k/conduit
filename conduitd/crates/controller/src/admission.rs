//! Guest actions belong to the controller. The host's local reading and the
//! client's signed decision enter at different boundaries. Neither is an Input.
use super::*;
use crate::{limits::instant, machines::Fault};
use sha2::{Digest, Sha256};

#[cfg(test)]
#[path = "admission_tests.rs"]
mod tests;

const HOST: &str = "host-runtime";
const INVALID_HOST: Fault = (
    "MCH-026",
    "Confirmation requires the admitted, available host's built-in machine role.",
);
const INVALID_GUEST: Fault = (
    "MCH-022",
    "Only a registered container-host or sandbox with a declared host can request guest confirmation.",
);
const INVALID_TIME: Fault = (
    "PND-003",
    "The guest action needs a valid clock and a future deadline.",
);
const ALLOCATION: Fault = (
    "PND-001",
    "A new guest action requires a fresh controller ID.",
);

/// Resolved by the embedding from the Type and controller policy, never from
/// the provider's preference order. Each alternative is a complete combination.
#[derive(Clone, Copy)]
pub struct Verification<'a> {
    pub strongest_first: &'a [&'a [&'a str]],
    pub supported: &'a [&'a str],
    pub required: &'a [&'a str],
}

impl Default for Verification<'_> {
    fn default() -> Self {
        Self {
            strongest_first: &[&[HOST]],
            supported: &[HOST],
            required: &[HOST],
        }
    }
}

impl Verification<'_> {
    pub(super) fn acceptable(self) -> Vec<String> {
        self.strongest_first
            .iter()
            .filter(|steps| {
                steps.contains(&HOST) && self.required.iter().all(|s| steps.contains(s))
            })
            .map(|steps| steps.join(" + "))
            .collect()
    }

    fn select(self) -> std::result::Result<Vec<String>, Fault> {
        self.strongest_first.iter().find(|steps| {
            steps.contains(&HOST)
                && self.required.iter().all(|s| steps.contains(s))
                && steps.iter().all(|s| !s.is_empty() && self.supported.contains(s))
        }).map(|steps| steps.iter().map(|s| s.to_string()).collect())
        .ok_or(("CLT-011", "No mutually supported verification meets policy. The admitted host must verify the runtime."))
    }
}

#[derive(Clone, Copy, Default)]
pub struct Confirmation<'a> {
    pub deadline: Option<&'a str>,
    pub raised_by: Option<&'a str>,
    pub verification: Verification<'a>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct Request {
    installation: String,
    epoch: u64,
    host_revision: String,
    refreshing: Option<String>,
    deadline: Option<String>,
    raised_by: Option<String>,
    steps: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Pin {
    pub runtime: String,
    action: String,
    exclusive: bool,
    neighbors: BTreeSet<String>,
    pub changed: Option<Change>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Change {
    pub runtime: String,
    pub at: String,
    pub source: String,
}

pub(super) fn machine_action(action: &Value) -> bool {
    action["kind"] == "admission"
        || action["kind"] == "notice"
            && action["subject"]
                .as_array()
                .is_some_and(|s| s.len() == 1 && s[0]["kind"] == "Machine")
}

pub(super) fn open(s: &State, machine: &Value, kind: &str) -> Option<String> {
    s.pending_actions.iter().find_map(|(id, entry)| {
        let a = &entry["action"];
        (a["kind"] == kind
            && machine_action(a)
            && a["subject"][0]["id"] == *machine
            && a.get("answer").is_none())
        .then(|| id.clone())
    })
}

/// DL19. Called with the embedding's clock, including recovery with no clients.
/// The stored answer is the durable end, independent of purgeable records.
pub fn expire_with_feed(s: &mut State, batch: &mut feed::Batch, now: &str) {
    let mut expired = Vec::new();
    let Some(clock) = instant(now) else { return };
    for entry in s.pending_actions.values_mut() {
        let a = &mut entry["action"];
        if machine_action(a)
            && a.get("answer").is_none()
            && a["expiry"]
                .as_str()
                .and_then(instant)
                .is_some_and(|end| end <= clock)
        {
            a["answer"] = json!({"value":"expired","at":a["expiry"]});
            expired.push(a.clone());
        }
    }
    for action in expired {
        feed::pending(s, batch, &action, &Value::Null, true);
    }
}

#[cfg(test)]
fn expire(s: &mut State, now: &str) {
    expire_with_feed(s, &mut feed::Batch::default(), now);
}

fn expiry(now: &str, cap: Option<&str>) -> std::result::Result<String, Fault> {
    let week = pending::week_after(now).ok_or(INVALID_TIME)?;
    if let Some(deadline) = cap {
        let end = instant(deadline).ok_or(INVALID_TIME)?;
        if Some(end) <= instant(now) {
            return Err(INVALID_TIME);
        }
        if Some(end) < instant(&week) {
            return Ok(deadline.into());
        }
    }
    Ok(week)
}

fn installation(s: &State) -> Option<&str> {
    s.core_status()?["trustDomain"]
        .as_str()
        .filter(|v| !v.is_empty())
}

fn declared_host<'a>(s: &'a State, m: &Value) -> Option<&'a Value> {
    access::object_by_id(s, m.get("host")?)
        .filter(|h| h["kind"] == "Machine" && h["first_start"] == true && h.get("spec").is_none())
}

fn host<'a>(s: &'a State, m: &Value) -> Option<&'a Value> {
    declared_host(s, m).filter(|h| machines::available(s, h))
}

pub(super) fn prepare(
    s: &State,
    m: &Value,
    provider: &str,
    now: &str,
    c: &Context,
    p: Confirmation<'_>,
) -> std::result::Result<Request, Fault> {
    let ty = inventory::object_type(m, c).map_err(|_| INVALID_GUEST)?;
    if !matches!(
        ty["spec"]["kind"].as_str(),
        Some("container-host" | "sandbox")
    ) || m["state"] != "registered"
        || m.get("host").is_none()
        || machines::admitted_runtime(s, m["id"].as_str().ok_or(INVALID_GUEST)?).is_some()
    {
        return Err(INVALID_GUEST);
    }
    let host = host(s, m)
        .filter(|h| h["id"] == provider)
        .ok_or(INVALID_HOST)?;
    expiry(now, p.deadline)?;
    if let Some(id) = p.raised_by
        && !s
            .invocations
            .iter()
            .any(|v| v["id"] == id && v["state"] == "in-progress")
    {
        return Err(("PND-001", "The raising invocation is not in progress."));
    }
    Ok(Request {
        installation: installation(s).ok_or(INVALID_HOST)?.into(),
        epoch: s.epoch().map_err(|_| INVALID_HOST)?,
        host_revision: host["revision"].as_str().ok_or(INVALID_HOST)?.into(),
        refreshing: open(s, &m["id"], "admission"),
        deadline: p.deadline.map(str::to_owned),
        raised_by: p.raised_by.map(str::to_owned),
        steps: p.verification.select()?,
    })
}

fn raise(
    s: &mut State,
    batch: &mut feed::Batch,
    m: &Value,
    kind: &str,
    cap: Option<&str>,
    a: &mut Allocation<'_>,
) -> std::result::Result<String, Fault> {
    let id = a.next(s).map_err(|_| ALLOCATION)?;
    if id.is_empty() || s.pending_actions.contains_key(&id) {
        return Err(ALLOCATION);
    }
    let end = expiry(&a.evidence.time, cap)?;
    let action =
        json!({"id":id,"kind":kind,"subject":[inventory::object(m)],"expiry":end,"evidence":[]});
    feed::pending(s, batch, &action, &Value::Null, false);
    s.pending_actions
        .insert(id.clone(), json!({"action":action}));
    Ok(id)
}

fn snapshot(m: &Value, report: &machines::Report, steps: &Value, host: &Value) -> Value {
    let facts = report.facts();
    let platform = facts["os"]
        .as_str()
        .zip(facts["arch"].as_str())
        .map(|(os, arch)| format!("{os}/{arch}"));
    json!({"guest":inventory::object(m),"revision":m["revision"],"host":host["id"],
        "hostRevision":host["revision"],"declaredPlatform":m["platform"],"reportedPlatform":platform,
        "exclusive":m["exclusive"] == true,"facts":facts,"steps":steps})
}

/// Validate and consume an observation as one transition. An ordinary report
/// can invalidate an open review, never start a new one or resurrect an old one.
/// Return true only for the first verified change of the admitted runtime.
pub(super) fn reported(
    s: &mut State,
    batch: &mut feed::Batch,
    m: &Value,
    ticket: &machines::Ticket,
    request: Option<&Request>,
    a: &mut Allocation<'_>,
) -> std::result::Result<bool, Fault> {
    let evidence = a.evidence;
    expire_with_feed(s, batch, &evidence.time);
    let id = &ticket.machine;
    if let Some(req) = request {
        if installation(s) != Some(&req.installation)
            || s.epoch().ok() != Some(req.epoch)
            || host(s, m).is_none_or(|h| h["revision"] != req.host_revision)
        {
            return Err(INVALID_HOST);
        }
        if m["state"] != "registered" {
            return Err(INVALID_GUEST);
        }
    }
    if s.machine_reports[id].pin.is_some() {
        let report = s.machine_reports.get_mut(id).unwrap();
        let changed = if let Some((runtime, at, source)) = report.runtime_observation()
            && let Some(pin) = &mut report.pin
            && pin.changed.is_none()
            && runtime != pin.runtime
        {
            pin.changed = Some(Change {
                runtime,
                at,
                source,
            });
            true
        } else {
            false
        };
        sharing(s, batch, m, a)?;
        return Ok(changed);
    }
    let action = match open(s, &m["id"], "admission") {
        Some(action) => action,
        None => {
            let Some(req) = request else { return Ok(false) };
            if req.refreshing.is_some()
                || s.machine_reports[id].value("runtimeIdentity").is_none()
                || req
                    .deadline
                    .as_deref()
                    .is_some_and(|end| instant(end) <= instant(&evidence.time))
            {
                return Ok(false);
            }
            let action = raise(s, batch, m, "admission", req.deadline.as_deref(), a)?;
            if let Some(invocation) = &req.raised_by {
                s.pending_actions.get_mut(&action).unwrap()["raisedBy"] = json!(invocation);
            }
            action
        }
    };
    let steps = match request {
        Some(req) => json!(req.steps),
        None => s.pending_actions[&action]["snapshot"]["steps"].clone(),
    };
    let host = access::object_by_id(s, &m["host"]).ok_or(INVALID_HOST)?;
    let current = snapshot(m, &s.machine_reports[id], &steps, host);
    let entry = s.pending_actions.get_mut(&action).unwrap();
    if entry["snapshot"] != current {
        let revision = entry["revision"]
            .as_u64()
            .unwrap_or(0)
            .checked_add(1)
            .ok_or(ALLOCATION)?;
        if revision > 1 {
            let old = json!({"revision":entry["revision"],"items":items(entry)});
            entry["history"]
                .as_array_mut()
                .ok_or(INVALID_GUEST)?
                .push(old);
        } else {
            entry["history"] = json!([]);
        }
        entry["revision"] = json!(revision);
        entry["snapshot"] = current;
        entry["observation"] = json!(ticket.id);
        entry["observedAt"] = json!(evidence.time);
        entry.as_object_mut().unwrap().remove("proof");
    }
    Ok(false)
}

fn sharing(
    s: &mut State,
    batch: &mut feed::Batch,
    m: &Value,
    a: &mut Allocation<'_>,
) -> std::result::Result<(), Fault> {
    let id = m["id"].as_str().ok_or(INVALID_GUEST)?;
    let report = s.machine_reports.get_mut(id).ok_or(INVALID_GUEST)?;
    let Some(mut neighbors) = report.value("neighbors").and_then(Value::as_array).cloned() else {
        return Ok(());
    };
    let Some(pin) = report.pin.as_mut().filter(|p| p.exclusive) else {
        return Ok(());
    };
    neighbors.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
    let ids: BTreeSet<_> = neighbors
        .iter()
        .filter_map(|n| n["id"].as_str().map(str::to_owned))
        .collect();
    let added = !ids.is_subset(&pin.neighbors);
    pin.neighbors = ids;
    if neighbors.is_empty() {
        return Ok(());
    }
    let notice = match open(s, &m["id"], "notice") {
        Some(notice) => notice,
        None if added => raise(s, batch, m, "notice", None, a)?,
        None => return Ok(()),
    };
    s.pending_actions.get_mut(&notice).unwrap()["action"]["evidence"] = json!([pending::fact(
        json!({"machine":inventory::object(m),"neighbors":neighbors}),
        "The host provider's workload inventory",
        "These neighbors share the marked Machine."
    )]);
    Ok(())
}

/// Protected data stays beside the action, never inside a wire action or a
/// request record. An immutable review names both the version and its digest.
fn items(entry: &Value) -> Vec<Value> {
    let v = &entry["snapshot"];
    let mut labels = json!({});
    for name in ["os", "arch", "hostname"] {
        if let Some(value) = v["facts"].get(name) {
            labels[format!("kubernetes.io/{name}")] = value.clone();
        }
    }
    let mut result = vec![
        pending::fact(
            json!({"machine":v["guest"],"exclusive":v["exclusive"],"platform":v["declaredPlatform"]}),
            "The registered Machine document",
            "This is the guest and the sharing mark under review.",
        ),
        pending::fact(
            json!({"host":v["host"],"reportedPlatform":v["reportedPlatform"],"facts":v["facts"],
            "labels":labels,"observation":entry["observation"],"observedAt":entry["observedAt"]}),
            "The guest runtime on its declared host",
            "These are the provider's observations, including any reported hostname and runtime identity.",
        ),
        pending::fact(
            json!({"steps":v["steps"],"platformMatches":v["declaredPlatform"].is_string() && v["declaredPlatform"] == v["reportedPlatform"],
            "hostResponded":entry["proof"]["response"].is_object()}),
            "The controller's comparison with the host report",
            "These are the required checks and their current results.",
        ),
    ];
    if entry["proof"]["response"].is_object() {
        result.push(pending::fact(
            entry["proof"].clone(),
            "The admitted host's local runtime channel",
            "The authenticated host answered this challenge for this guest and runtime.",
        ));
    }
    result
}

#[derive(Debug, PartialEq)]
pub struct Rejection {
    pub reason: &'static str,
    pub rule: &'static str,
    pub message: &'static str,
}

type Checked<T> = std::result::Result<T, Rejection>;

const CLOSED: Rejection = Rejection {
    reason: "conflict",
    rule: "PND-003",
    message: "PND-003. The admission has ended or expired.",
};
const HOST_UNAVAILABLE: Rejection = Rejection {
    reason: "unavailable",
    rule: "MCH-025",
    message: "MCH-025. The guest's host is unavailable. Restore the host before admitting the guest.",
};
const CHANGED: Rejection = Rejection {
    reason: "refused",
    rule: "CNF-001",
    message: "CNF-001. The reviewed facts changed. Review a fresh observation and sign a new decision.",
};
const STALE: Rejection = Rejection {
    reason: "conflict",
    rule: "MCH-026",
    message: "MCH-026. The host proof is stale, spent or for different facts. Review a fresh observation.",
};
const MISSING: Rejection = Rejection {
    reason: "invalid",
    rule: "MCH-026",
    message: "MCH-026. Admission requires a response from the admitted host's local runtime channel.",
};
const BLOCKED: Rejection = Rejection {
    reason: "conflict",
    rule: "MCH-026",
    message: "MCH-026. The runtime changed permanently. Register the replacement under a new Machine document.",
};
const WRITE: Rejection = Rejection {
    reason: "unavailable",
    rule: "REC-007",
    message: "REC-007. The controller could not record the decision, so nothing was committed.",
};

fn active<'s>(
    s: &'s State,
    action: &str,
    now: &str,
    needs_available_host: bool,
) -> Checked<(&'s Value, &'s Value)> {
    let entry = s.pending_actions.get(action).ok_or(CLOSED)?;
    let a = &entry["action"];
    if a["kind"] != "admission" || a["id"] != action || !entry["snapshot"].is_object() {
        return Err(CLOSED);
    }
    let id = a["subject"][0]["id"].as_str().ok_or(STALE)?;
    let report = s.machine_reports.get(id);
    if report.is_some_and(machines::Report::runtime_blocked) {
        return Err(BLOCKED);
    }
    if a.get("answer").is_some() || !pending::is_raised_at(a, now) {
        return Err(CLOSED);
    }
    let report = report.ok_or(STALE)?;
    if instant(now) < entry["observedAt"].as_str().and_then(instant) {
        return Err(STALE);
    }
    let guest = access::object_by_id(s, &a["subject"][0]["id"])
        .filter(|m| m["state"] == "registered" && m["kind"] == "Machine" && m.get("spec").is_none())
        .ok_or(STALE)?;
    let host = declared_host(s, guest).ok_or(STALE)?;
    // MCH-022 binds both answers to the declared host. Only admission
    // and its proof require the host to be available (MCH-025, MCH-026).
    if needs_available_host && !machines::available(s, host) {
        return Err(HOST_UNAVAILABLE);
    }
    if entry["snapshot"] != snapshot(guest, report, &entry["snapshot"]["steps"], host) {
        return Err(CHANGED);
    }
    Ok((entry, guest))
}

fn digest(value: &Value) -> Checked<String> {
    let bytes = serde_json_canonicalizer::to_vec(value).map_err(|_| STALE)?;
    Ok(format!("sha256:{:x}", Sha256::digest(bytes)))
}

/// The embedding routes this only to the host role. A challenge alone is not
/// proof and has no client wire encoding.
#[derive(Clone, PartialEq)]
pub struct HostChallenge(Value);

impl HostChallenge {
    pub fn host(&self) -> &str {
        self.0["host"].as_str().unwrap()
    }
    pub fn guest(&self) -> &str {
        self.0["guest"].as_str().unwrap()
    }
    pub fn runtime(&self) -> &str {
        self.0["runtimeIdentity"].as_str().unwrap()
    }
    pub fn nonce(&self) -> &str {
        self.0["nonce"].as_str().unwrap()
    }

    /// Recheck the answered challenge for a fresh comparison under the dispatch lock.
    /// Never issue a second challenge in place of the one root reviewed.
    pub fn for_dispatch(s: &State, action: &str, now: &str) -> Option<Self> {
        let (entry, _) = active(s, action, now, true).ok()?;
        entry["proof"]["response"].as_object()?;
        check_binding(s, entry, now).ok()?;
        Some(Self(entry["proof"]["challenge"].clone()))
    }

    pub fn bind(&self, reading: RuntimeReading) -> HostResponse {
        HostResponse {
            challenge: self.clone(),
            reading,
        }
    }
}

fn binding(s: &State, entry: &Value, id: &str, issued: &str, until: &str) -> Checked<Value> {
    let v = &entry["snapshot"];
    let runtime = v["facts"]["runtimeIdentity"].as_str().ok_or(MISSING)?;
    Ok(
        json!({"nonce":id,"installation":installation(s).ok_or(STALE)?,"epoch":s.epoch().map_err(|_| STALE)?,
        "host":v["host"],"guest":v["guest"]["id"],"runtimeIdentity":runtime,"channel":"local",
        "observation":entry["observation"],"action":entry["action"]["id"],"revision":entry["revision"],
        "snapshotDigest":digest(v)?,"steps":v["steps"],"issued":issued,"expiry":until}),
    )
}

/// Only the most recent challenge can be answered. Its deadline is also
/// bounded by the action. No challenge or response is a client signature.
pub fn challenge(s: &State, action: &str, evidence: &Evidence) -> Checked<(State, HostChallenge)> {
    let now = &evidence.time;
    let (entry, _) = active(s, action, now, true)?;
    let proposed = chrono::DateTime::parse_from_rfc3339(now)
        .map_err(|_| STALE)?
        .checked_add_signed(chrono::TimeDelta::minutes(5))
        .ok_or(STALE)?
        .to_rfc3339_opts(chrono::SecondsFormat::AutoSi, true);
    let expiry = entry["action"]["expiry"].as_str().ok_or(STALE)?;
    let end = if instant(&proposed) < instant(expiry) {
        &proposed
    } else {
        expiry
    };
    let mut next = s.clone();
    let nonce = Allocation {
        evidence,
        cursor: 0,
    }
    .next(&mut next)
    .map_err(|_| STALE)?;
    if nonce.is_empty() {
        return Err(STALE);
    }
    let challenge = binding(s, entry, &nonce, now, end)?;
    let updated = next.pending_actions.get_mut(action).unwrap();
    if entry["proof"]["response"].is_object() {
        updated["history"]
            .as_array_mut()
            .ok_or(STALE)?
            .push(json!({"revision":entry["revision"],"items":items(entry)}));
    }
    updated["proof"] = json!({"challenge":challenge});
    Ok((next, HostChallenge(challenge)))
}

fn check_binding(s: &State, entry: &Value, now: &str) -> Checked<()> {
    let ch = &entry["proof"]["challenge"];
    let nonce = ch["nonce"].as_str().ok_or(MISSING)?;
    let issued = ch["issued"].as_str().ok_or(STALE)?;
    let expiry = ch["expiry"].as_str().ok_or(STALE)?;
    if !s.allocated_ids.contains(nonce)
        || instant(issued).is_none()
        || instant(now) < instant(issued)
        || instant(now) >= instant(expiry)
        || instant(expiry) > entry["action"]["expiry"].as_str().and_then(instant)
        || entry.get("spent").is_some()
        || *ch != binding(s, entry, nonce, issued, expiry)?
    {
        return Err(STALE);
    }
    Ok(())
}

/// Supplied by the authenticated built-in role, independently of the report.
/// The role identifies the actual connection and completed checks. Never
/// deserialize a host identity, a channel or successful checks from a client.
pub struct LocalReading<'a> {
    pub host: &'a str,
    pub guest: &'a str,
    pub runtime: &'a str,
    pub channel: &'a str,
    pub completed: &'a [&'a str],
}

pub fn respond(
    s: &State,
    challenge: &HostChallenge,
    reading: LocalReading<'_>,
    now: &str,
) -> Checked<State> {
    let ch = &challenge.0;
    let id = ch["action"].as_str().ok_or(STALE)?;
    let (entry, _) = active(s, id, now, true).map_err(|_| STALE)?;
    let proof = &entry["proof"];
    if proof["challenge"] != *ch
        || proof.get("response").is_some()
        || reading.host != ch["host"]
        || reading.guest != ch["guest"]
        || reading.runtime != ch["runtimeIdentity"]
        || reading.channel != ch["channel"]
        || json!(reading.completed) != ch["steps"]
    {
        return Err(STALE);
    }
    check_binding(s, entry, now)?;
    let mut next = s.clone();
    next.pending_actions.get_mut(id).unwrap()["proof"]["response"] = json!({"binding":digest(ch)?,"host":reading.host,"guest":reading.guest,"runtimeIdentity":reading.runtime,
            "channel":reading.channel,"steps":reading.completed,"at":now});
    Ok(next)
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Review {
    action: String,
    guest: String,
    revision: u64,
    pub(super) digest: String,
    exclusive: bool,
}

/// Reference to exactly what an active root client can review, including a
/// closed snapshot. Access and signature checks precede the closure verdict.
pub(super) fn reference(s: &State, action: &str) -> Option<Review> {
    let entry = s.pending_actions.get(action)?;
    if entry["action"]["kind"] != "admission" || !entry["snapshot"].is_object() {
        return None;
    }
    let guest = entry["snapshot"]["guest"]["id"].as_str()?;
    let v = json!({"installation":installation(s),"epoch":s.epoch().ok()?,
        "action":entry["action"],"snapshot":entry["snapshot"],"observation":entry["observation"],
        "revision":entry["revision"],"items":items(entry),
        "changed":s.machine_reports.get(guest).and_then(|r|r.pin.as_ref()).and_then(|p|p.changed.as_ref())});
    Some(Review {
        action: action.into(),
        guest: guest.into(),
        revision: entry["revision"].as_u64()?,
        digest: digest(&v).ok()?,
        exclusive: entry["snapshot"]["exclusive"] == true,
    })
}

pub fn review(s: &State, action: &str, now: &str) -> Checked<Review> {
    active_review(s, action, now, false).map(|(_, review)| review)
}

fn active_review<'s>(
    s: &'s State,
    action: &str,
    now: &str,
    admit: bool,
) -> Checked<(&'s Value, Review)> {
    let (entry, _) = active(s, action, now, admit)?;
    Ok((entry, reference(s, action).ok_or(STALE)?))
}

pub(crate) fn handles(op: &str, c: &Context) -> bool {
    op == c.qualified("admit-machine.v1") || op == c.qualified("refuse-machine.v1")
}

/// DL22. Resolve all versions from the retained action, even after expiry or
/// record erasure. The client boundary checks program and generation as well.
pub fn evidence(s: &State, action: &str, client: &str, now: &str) -> Option<Value> {
    let a = s.trust.active().ok()?;
    let who = a.clients.get(client)?;
    if who.interface != a.root || a.client_status(who) != "active" {
        return None;
    }
    let entry = s.pending_actions.get(action)?;
    if entry["action"]["kind"] != "admission" || !entry["snapshot"].is_object() {
        return None;
    }
    let mut wrapped = Vec::new();
    for old in entry["history"].as_array()? {
        wrapped.extend(
            old["items"]
                .as_array()?
                .iter()
                .map(|item| json!({"item":item,"current":false})),
        );
    }
    let open =
        entry["action"].get("answer").is_none() && pending::is_raised_at(&entry["action"], now);
    for item in items(entry) {
        let current = open
            && (item["value"].get("challenge").is_none() || check_binding(s, entry, now).is_ok());
        wrapped.push(json!({"item":item,"current":current}));
    }
    Some(json!({"items":wrapped}))
}

/// A read grants no authority. It records which precise revision this client
/// saw, independently of other clients on the Interface.
pub fn mark_reviewed(s: &mut State, action: &str, client: &str) -> Result<()> {
    let a = s.trust.active()?;
    let who = a
        .clients
        .get(client)
        .ok_or("PND-017: missing evidence reader")?;
    if who.interface != a.root || a.client_status(who) != "active" {
        return Err("PND-017: only active root clients may review Machine evidence".into());
    }
    let review = reference(s, action).ok_or("PND-017: missing review")?;
    s.pending_actions.get_mut(action).unwrap()["readers"][client] =
        json!({"digest":review.digest,"generation":who.generation});
    Ok(())
}

pub fn reviewed(s: &State, action: &str, client: &str, digest: &Value) -> bool {
    let Ok(a) = s.trust.active() else {
        return false;
    };
    let Some(who) = a.clients.get(client) else {
        return false;
    };
    let Some(entry) = s.pending_actions.get(action) else {
        return false;
    };
    let read = &entry["readers"][client];
    digest.is_string()
        && who.interface == a.root
        && a.client_status(who) == "active"
        && read["generation"] == who.generation
        && read["digest"] == *digest
}

/// An independent reading from the built-in role. No wire decoder exists.
pub struct RuntimeReading {
    pub host: String,
    pub guest: String,
    pub runtime: String,
    pub channel: String,
    pub completed: Vec<String>,
}

/// The host returns the challenge it actually read for, even on the final comparison.
pub struct HostResponse {
    challenge: HostChallenge,
    reading: RuntimeReading,
}

impl HostResponse {
    fn checked(&self, challenge: &Value) -> Checked<&RuntimeReading> {
        if self.challenge.0 != *challenge {
            return Err(STALE);
        }
        Ok(&self.reading)
    }

    pub fn answer(&self, s: &State, challenge: &HostChallenge, now: &str) -> Checked<State> {
        self.checked(&challenge.0)?
            .with_reading(|reading| respond(s, challenge, reading, now))
    }
}

impl RuntimeReading {
    fn with_reading<T>(&self, f: impl FnOnce(LocalReading<'_>) -> T) -> T {
        let completed: Vec<_> = self.completed.iter().map(String::as_str).collect();
        f(LocalReading {
            host: &self.host,
            guest: &self.guest,
            runtime: &self.runtime,
            channel: &self.channel,
            completed: &completed,
        })
    }
}

struct VerifiedAnswer<'a> {
    review: &'a Review,
    operation: &'a str,
    actor: &'a str,
    invocation: &'a str,
    requester: &'a Value,
    approving_client: &'a str,
    signer: &'a str,
    key_class: &'a str,
}

fn verified_runtime(
    s: &State,
    entry: &Value,
    now: &str,
    live: Option<LocalReading<'_>>,
) -> Checked<String> {
    let proof = &entry["proof"];
    let response = proof.get("response").ok_or(MISSING)?;
    let ch = &proof["challenge"];
    check_binding(s, entry, now)?;
    let live = live.ok_or(MISSING)?;
    let at = response["at"].as_str().and_then(instant).ok_or(STALE)?;
    if response["binding"] != digest(ch)?
        || Some(at) > instant(now)
        || Some(at) < ch["issued"].as_str().and_then(instant)
        || ["host", "guest", "runtimeIdentity", "channel", "steps"]
            .iter()
            .any(|k| response[*k] != ch[*k])
        || live.guest != ch["guest"]
        || live.host != ch["host"]
        || live.channel != ch["channel"]
        || json!(live.completed) != ch["steps"]
    {
        return Err(STALE);
    }
    // A fresh reading on the right channel can invalidate the signed
    // facts. A replay or a substituted challenge failed the binding above.
    if live.runtime != ch["runtimeIdentity"] {
        return Err(CHANGED);
    }
    let v = &entry["snapshot"];
    if !v["declaredPlatform"].is_string() || v["reportedPlatform"] != v["declaredPlatform"] {
        return Err(Rejection {
            reason: "conflict",
            rule: "MCH-021",
            message: "MCH-021. Admission requires a matching reported platform.",
        });
    }
    Ok(live.runtime.into())
}

/// The writer checks both proofs before allocating a dispatch or spending
/// either. Only this module can construct a decision for the commit below.
pub(crate) struct Decision {
    review: Review,
    runtime: Option<String>,
    approving_client: String,
}

pub(crate) fn authorize(
    s: &mut State,
    route: &Value,
    proof: &confirmation::Verified,
    now: &str,
    c: &Context,
) -> Checked<Decision> {
    let id = route["arguments"]["action"].as_str().ok_or(CLOSED)?;
    let admit = route["operation"] == c.qualified("admit-machine.v1");
    let (entry, review) = active_review(s, id, now, admit)?;
    let runtime = if admit {
        let checked = match &proof.live {
            Some(response) => response
                .checked(&entry["proof"]["challenge"])
                .and_then(|reading| {
                    reading.with_reading(|live| verified_runtime(s, entry, now, Some(live)))
                }),
            None => verified_runtime(s, entry, now, None),
        };
        match checked {
            Ok(runtime) => Some(runtime),
            Err(error) => {
                // A real substitution voids the reviewed response. Returning
                // to the original value cannot make this approval usable.
                if error == STALE || error == CHANGED {
                    let entry = s.pending_actions.get_mut(id).ok_or(STALE)?;
                    let old = json!({"revision":entry["revision"],"items":items(entry)});
                    entry["history"].as_array_mut().ok_or(STALE)?.push(old);
                    entry["revision"] = json!(review.revision.checked_add(1).ok_or(STALE)?);
                    entry.as_object_mut().ok_or(STALE)?.remove("proof");
                }
                return Err(error);
            }
        }
    } else {
        None
    };
    Ok(Decision {
        review,
        runtime,
        approving_client: proof.approving_client.clone(),
    })
}

pub(crate) fn finish(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    invocation: &Value,
    approved: Decision,
) -> Result<()> {
    let record = &invocation["approvalRecord"];
    let decision = VerifiedAnswer {
        review: &approved.review,
        operation: invocation["operation"]
            .as_str()
            .ok_or("CNF-001: missing operation")?,
        actor: invocation["caller"]
            .as_str()
            .ok_or("CNF-001: missing caller")?,
        invocation: invocation["id"]
            .as_str()
            .ok_or("CNF-001: missing invocation")?,
        requester: &invocation["client"],
        approving_client: &approved.approving_client,
        signer: record["keyId"].as_str().ok_or("CNF-001: missing signer")?,
        key_class: record["keyClass"]
            .as_str()
            .ok_or("CNF-001: missing signer class")?,
    };
    apply(t, a, c, decision, approved.runtime).map_err(|r| r.message.to_owned())
}

#[cfg(test)]
fn commit(
    s: &State,
    decision: VerifiedAnswer<'_>,
    live: Option<LocalReading<'_>>,
    evidence: &Evidence,
    c: &Context,
) -> Checked<Transition> {
    let now = &evidence.time;
    let id = &decision.review.action;
    let admit = decision.operation == c.qualified("admit-machine.v1");
    let (entry, review) = active_review(s, id, now, admit)?;
    if review != *decision.review {
        return Err(CHANGED);
    }
    let runtime = admit
        .then(|| verified_runtime(s, entry, now, live))
        .transpose()?;
    let mut t = Transition::empty(s.clone());
    apply(
        &mut t,
        &mut Allocation {
            evidence,
            cursor: 0,
        },
        c,
        decision,
        runtime,
    )?;
    Ok(t)
}

fn apply(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    decision: VerifiedAnswer<'_>,
    runtime: Option<String>,
) -> Checked<()> {
    let now = &a.evidence.time;
    let id = &decision.review.action;
    let admit = decision.operation == c.qualified("admit-machine.v1");
    if admit != runtime.is_some()
        || (!admit && decision.operation != c.qualified("refuse-machine.v1"))
        || !access::management(&t.state, "root", c).is_ok_and(|root| root["id"] == decision.actor)
    {
        return Err(Rejection {
            reason: "refused",
            rule: "ACC-032",
            message: "ACC-032. Only root may decide a Machine admission.",
        });
    }
    let (entry, guest) = active(&t.state, id, now, admit)?;
    let (entry, guest) = (entry.clone(), guest.clone());
    let machine = &decision.review.guest;
    if let Some(runtime) = runtime {
        let report = t.state.machine_reports.get_mut(machine).ok_or(STALE)?;
        report.admitted_runtime = Some(runtime.clone());
        report.pin = Some(Pin {
            runtime,
            action: id.clone(),
            exclusive: decision.review.exclusive,
            changed: None,
            neighbors: BTreeSet::new(),
        });
        t.state
            .objects
            .iter_mut()
            .find(|m| m["id"] == *machine)
            .ok_or(STALE)?["state"] = json!("ready");
        feed::machine(&t.state, &mut t.feed, machine, "controller", now);
        requests::record(t, a, c, "object-change", json!({"target":machine,
            "action":"lifecycle-changed","previous":"registered","state":"ready","invocation":decision.invocation,"check":"confirmed"})).map_err(|_| WRITE)?;
    }
    let answer = json!({"value":if admit {"admitted"} else {"refused"},"actor":decision.actor,
        "at":now,"invocation":decision.invocation});
    let action = pending::store_answer(&mut t.state, &mut t.feed, entry["action"].clone(), answer);
    let mut data = json!({"subject":machine,"answer":action,"pendingAction":[id],"invocation":decision.invocation,
        "caller":decision.actor,"operation":decision.operation,
        "client":decision.requester,"approvingClient":decision.approving_client,"confirmer":decision.signer,
        "keyClass":decision.key_class,"check":"confirmed","exclusive":decision.review.exclusive});
    if let Some(invocation) = t
        .state
        .invocations
        .iter()
        .find(|v| v["id"] == decision.invocation)
    {
        for (from, to) in [
            ("target", "target"),
            ("conduit", "conduit"),
            ("key", "idempotencyKey"),
            ("attempt", "attempt"),
        ] {
            if let Some(value) = invocation.get(from).filter(|v| !v.is_null()) {
                data[to] = value.clone();
            }
        }
    }
    if let Some(channel) = entry["proof"]["response"].get("channel") {
        data["channel"] = channel.clone();
    }
    let stored = t.state.pending_actions.get_mut(id).unwrap();
    stored["decision"] = json!({"review":decision.review,"attribution":data});
    if admit {
        stored["spent"] = json!(now);
    }
    requests::record(t, a, c, "pending-action-answered", data).map_err(|_| WRITE)?;
    if admit {
        sharing(&mut t.state, &mut t.feed, &guest, a).map_err(|_| WRITE)?;
    }
    Ok(())
}

/// Both store backends enter here after epoch validation. Keep the original
/// pin independent of the current report and of purgeable lifecycle records.
pub fn validate_store(s: &State) -> Result<()> {
    const INVALID: &str =
        "MCH-026. The stored guest binding is inconsistent. Restore a consistent store.";
    let mut open = BTreeSet::new();
    for (id, entry) in &s.pending_actions {
        let a = &entry["action"];
        if !machine_action(a) {
            continue;
        }
        let machine = a["subject"][0]["id"].as_str().ok_or(INVALID)?;
        if a["id"] != *id
            || !s.allocated_ids.contains(id)
            || a["subject"].as_array().is_none_or(|v| v.len() != 1)
            || a["expiry"].as_str().and_then(instant).is_none()
            || a.get("answer").is_none() && !open.insert((machine, a["kind"].as_str()))
        {
            return Err(INVALID.into());
        }
        if a["kind"] == "notice" {
            continue;
        }
        if a["subject"][0] != entry["snapshot"]["guest"]
            || a["evidence"] != json!([])
            || entry["revision"].as_u64().is_none_or(|v| v == 0)
            || entry["observedAt"].as_str().and_then(instant).is_none()
            || !entry["history"].is_array()
            || !entry["observation"]
                .as_str()
                .is_some_and(|id| s.allocated_ids.contains(id))
        {
            return Err(INVALID.into());
        }
        if a["answer"]["value"] == "admitted"
            && !s
                .tombstones
                .values()
                .any(|t| t["object"] == a["subject"][0])
            && s.machine_reports
                .get(machine)
                .and_then(|r| r.pin.as_ref())
                .is_none_or(|p| p.action != *id)
        {
            return Err(INVALID.into());
        }
    }
    for (id, report) in &s.machine_reports {
        let Some(pin) = &report.pin else {
            if report.admitted_runtime.is_some()
                && s.objects
                    .iter()
                    .any(|m| m["id"] == *id && m["kind"] == "Machine")
            {
                return Err(INVALID.into());
            }
            continue;
        };
        let entry = s.pending_actions.get(&pin.action).ok_or(INVALID)?;
        let m = s
            .objects
            .iter()
            .find(|m| m["id"] == *id && m["kind"] == "Machine")
            .ok_or(INVALID)?;
        let v = &entry["snapshot"];
        let proof = &entry["proof"];
        let ch = &proof["challenge"];
        let response = &proof["response"];
        if entry["action"]["kind"] != "admission"
            || entry["action"]["answer"]["value"] != "admitted"
            || v["guest"]["id"] != *id
            || access::id(&m["host"]) != &v["host"]
            || m["state"] == "registered"
            || pin.exclusive != (m["exclusive"] == true)
            || pin.runtime.is_empty()
            || report
                .admitted_runtime
                .as_ref()
                .is_some_and(|active| active != &pin.runtime)
            || v["facts"]["runtimeIdentity"] != pin.runtime
            || response["runtimeIdentity"] != pin.runtime
            || entry["spent"] != entry["action"]["answer"]["at"]
            || !entry["spent"].is_string()
            || ch["action"] != pin.action
            || ch["guest"] != *id
            || ch["host"] != v["host"]
            || ch["channel"] != "local"
            || ch["revision"] != entry["revision"]
            || ch["observation"] != entry["observation"]
            || ch["steps"] != v["steps"]
            || ch["snapshotDigest"] != digest(v).map_err(|_| INVALID)?
            || !ch["nonce"]
                .as_str()
                .is_some_and(|nonce| s.allocated_ids.contains(nonce))
            || ch["installation"].as_str() != installation(s)
            || ch["epoch"]
                .as_u64()
                .is_none_or(|n| n == 0 || Some(n) > s.epoch().ok())
            || response["binding"] != digest(ch).map_err(|_| INVALID)?
            || ["host", "guest", "runtimeIdentity", "channel", "steps"]
                .iter()
                .any(|k| response[*k] != ch[*k])
            || pin
                .changed
                .as_ref()
                .is_some_and(|change| change.runtime == pin.runtime || change.runtime.is_empty())
        {
            return Err(INVALID.into());
        }
    }
    Ok(())
}
