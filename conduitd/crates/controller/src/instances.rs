//! Durable Instance identities, immutable launch attribution and observations.
//! The UUID order is also the history order. No object-name or label index survives removal.
mod decision;
pub(crate) use decision::{Event, Operation, StopReply};
use decision::{Intent, Snapshot, Supervisor, decide};

use crate::{Allocation, Context, Result, State, Transition, access, feed};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct History {
    high_water: Option<String>,
    // Independent of the row and of the shared allocator (which also
    // issues record IDs). Older histories have only the rows themselves.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    issued: BTreeSet<String>,
    rows: BTreeMap<String, Row>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Key {
    pub instance: String,
    pub object: String,
    pub machine: String,
    pub epoch: u64,
    pub provider: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime: Option<String>,
    pub placement: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Phase {
    Starting,
    Running,
    Stopping,
    Unknown,
    Ended,
    Lost,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Loss {
    ProgramGone,
    RuntimeChanged,
    MachineLost,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Cause {
    Stopped,
    Retired,
    Exited,
    OutOfMemory,
    StartFailed,
    MachineStopped,
    ControllerRestarted,
    LeaseEnded,
    ConduitClosed,
    Expired,
    ProxyExited,
}
impl Cause {
    fn message(self) -> &'static str {
        match self {
            Self::Stopped => "Root stopped this Instance.",
            Self::Retired => "Retirement stopped this Instance.",
            Self::Exited => "The program exited.",
            Self::OutOfMemory => "The provider reported that the program ran out of memory.",
            Self::StartFailed => "The program failed to start and no work remains.",
            Self::MachineStopped => "The Machine's runtime stopped.",
            Self::ControllerRestarted => {
                "The controller restarted with this Instance still recorded as live."
            }
            Self::LeaseEnded => "The machine role stopped this Instance when its lease ended.",
            Self::ConduitClosed => "A Conduit required by this Instance closed.",
            Self::Expired => "This Instance reached its maximum lifetime.",
            Self::ProxyExited => "The egress proxy exited and its Instance was stopped.",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct End {
    pub end_cause: Cause,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<serde_json::Number>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signal: Option<serde_json::Number>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub requested_by: Option<String>,
}
impl End {
    pub fn new(end_cause: Cause) -> Self {
        Self {
            end_cause,
            exit_code: None,
            signal: None,
            requested_by: None,
        }
    }
    fn valid(&self, ran: bool) -> bool {
        !(ran && self.end_cause == Cause::StartFailed)
            && self
                .exit_code
                .as_ref()
                .is_none_or(|v| v.as_f64().is_some_and(|n| n.fract() == 0.0))
            && self
                .signal
                .as_ref()
                .is_none_or(|v| v.as_f64().is_some_and(|n| n.fract() == 0.0 && n > 0.0))
            && (self.end_cause == Cause::Stopped) == self.requested_by.is_some()
            && self.requested_by.as_ref().is_none_or(|id| !id.is_empty())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(
    deny_unknown_fields,
    tag = "state",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum Observation {
    Starting,
    Running { provider_id: Option<String> },
    Unknown,
    Gone { evidence: Loss },
    Ended { end: End },
}
impl Observation {
    pub fn end(cause: Cause) -> Self {
        Self::Ended {
            end: End::new(cause),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Row {
    pub key: Key,
    label: String,
    owner: Value,
    revision: Value,
    pub(crate) item: Value,
    pub(crate) setup: Value,
    pub(crate) caller: Value,
    pub(crate) sender: Value,
    pub(crate) invocation: Value,
    attempt: Value,
    pub(crate) grant: Value,
    local: bool,
    built_in_role: bool,
    started_at: String,
    resource: bool,
    events: Vec<Event>,
    #[serde(flatten)]
    snapshot: Snapshot,
    #[serde(default)]
    home: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    login_home: Option<String>,
}

// Only immutable access to the checked projection. All updates go through append.
impl std::ops::Deref for Row {
    type Target = Snapshot;
    fn deref(&self) -> &Snapshot {
        &self.snapshot
    }
}

impl Row {
    // Emission and claim must both use the provider selected at placement.
    pub(crate) fn bound_provider<'a>(&self, s: &'a State) -> Option<&'a Value> {
        let pin = &self.grant["providerRevision"];
        access::object_by_id(s, &json!(self.key.provider)).filter(|p| {
            p["state"] == "ready"
                && pin.is_string()
                && p["revision"] == *pin
                && crate::machines::admitted_runtime(s, &self.key.machine)
                    == self.key.runtime.as_deref()
        })
    }

    fn supervisor(&self) -> Supervisor {
        Supervisor {
            local: self.local,
            built_in: self.built_in_role,
            resource: self.resource,
        }
    }
    // FLEET-002: the Agent's launch owner survives retirement. A Resource
    // belongs to a Pool and has no Fleet of its own.
    pub(crate) fn fleet(&self) -> Option<&str> {
        self.owner.as_str().filter(|_| !self.resource)
    }

    fn append(&mut self, batch: &mut feed::Batch, event: Event) {
        let before = self.visible(self.disconnected);
        self.events.push(event);
        self.snapshot = decide(&self.events, self.supervisor());
        // REC-009 follows the inspection state. Debt, repeated observations
        // and a last stop after an end can change history without changing it.
        if self.visible(self.disconnected) != before {
            feed::instance(batch, self);
        }
    }
}

pub(crate) fn append(t: &mut Transition, key: &Key, event: Event) -> Result<()> {
    t.state
        .instances
        .rows
        .get_mut(&key.instance)
        .filter(|r| r.key == *key)
        .ok_or("INST-008: event does not identify the original Instance")?
        .append(&mut t.feed, event);
    Ok(())
}

pub(crate) fn retired(t: &mut Transition, subject: &Value) {
    if let Some(r) = t
        .state
        .instances
        .rows
        .values_mut()
        .rev()
        .find(|r| subject == &r.key.object)
    {
        r.append(&mut t.feed, Event::Retired);
    }
}

/// A launch that reached the role can leave a durable Resource home even
/// when an initializer failed. Agent working files are removed at retirement.
pub(crate) fn holds_home(s: &State, subject: &Value) -> bool {
    s.instances.rows.values().any(|r| {
        (subject == &r.key.object && r.home)
            || r.login_home.as_ref().is_some_and(|id| subject == id)
    })
}

pub(crate) fn retain_home(s: &mut State, key: &Key) -> Result<()> {
    let agent = s.objects.iter().find(|o| o["id"] == key.object);
    let row = s
        .instances
        .rows
        .get_mut(&key.instance)
        .filter(|r| r.key == *key && r.phase == Phase::Starting)
        .ok_or("INST-009: home creation requires the current starting Instance")?;
    if let Some(agent) = agent
        && let Some(id) = crate::login_resource::id(agent).and_then(Value::as_str)
    {
        row.login_home = Some(id.to_owned());
    }
    row.home = true;
    Ok(())
}

// LIF-036. Walk backward by the durable ID, never by a reusable label.
pub(crate) fn last_stop_target<'a>(
    s: &'a State,
    object: &Value,
    before: &Value,
) -> Option<&'a Row> {
    let rows = &s.instances.rows;
    let candidates = match before.as_str() {
        Some(id) => rows.range(..id.to_owned()),
        None => rows.range::<String, _>(..),
    };
    candidates
        .rev()
        .map(|(_, row)| row)
        .find(|r| object == &r.key.object)
}

pub(crate) fn unsettled_stop(s: &State, subject: &Value) -> Option<Value> {
    s.instances.rows.values().any(|row| {
        row.key.object == *subject
            && (row.owed || row.teardown == Some(false) || row.phase == Phase::Stopping)
    }).then(|| json!({"level":"error","ruleId":"INST-001","message":{"text":"An unresolved stop blocks reuse and a new start. Wait for the stop to settle."}}))
}

pub(crate) fn latest<'a>(s: &'a State, object: &Value) -> Option<&'a Row> {
    s.instances
        .rows
        .values()
        .rev()
        .find(|r| object == &r.key.object)
}

#[derive(Debug, PartialEq)]
pub(crate) enum Missing {
    Id,
    Label,
    Ambiguous,
}
impl Missing {
    pub(crate) fn diagnostic(self, selector: &Value) -> Value {
        let name = selector.as_str().unwrap_or_default();
        let detail = match self {
            Self::Id => format!("No Instance has ID {name}."),
            Self::Label => format!(
                "Label {name} names no live Instance. Inspect the object or use an Instance ID."
            ),
            Self::Ambiguous => {
                format!("Label {name} names more than one live Instance. Use an Instance ID.")
            }
        };
        json!({"level":"error","ruleId":"INST-012","message":{"text":format!("INST-012: {detail}")}})
    }
}

pub(crate) fn resolve<'a>(
    history: &'a History,
    selector: &Value,
    mut visible: impl FnMut(&str) -> Result<bool>,
) -> Result<std::result::Result<&'a Row, Missing>> {
    let name = selector.as_str().unwrap_or_default();
    if let Some(r) = history.rows.get(name) {
        return Ok(if visible(&r.key.object)? {
            Ok(r)
        } else {
            Err(Missing::Id)
        });
    }
    if !name.contains('@') {
        return Ok(Err(Missing::Id));
    }
    let mut selected = None;
    for r in history
        .rows
        .values()
        .filter(|r| r.live() && r.label == name)
    {
        if visible(&r.key.object)? && selected.replace(r).is_some() {
            return Ok(Err(Missing::Ambiguous));
        }
    }
    Ok(selected.ok_or(Missing::Label))
}

pub(crate) fn inspect<'a>(
    s: &'a State,
    actor: &Value,
    selector: &Value,
    c: &Context,
) -> Result<std::result::Result<&'a Row, Missing>> {
    resolve(&s.instances, selector, |id| {
        match access::object_by_id(s, &json!(id)) {
            Some(object) => access::may_inspect(s, actor, object, c),
            None => Ok(false),
        }
    })
}

fn bits(id: &str) -> Option<u128> {
    let n = u128::from_str_radix(&id.replace('-', ""), 16).ok()?;
    (encode(n) == id && n >> 76 & 15 == 7 && n >> 62 & 3 == 2).then_some(n)
}

fn encode(n: u128) -> String {
    let h = format!("{n:032x}");
    format!(
        "{}-{}-{}-{}-{}",
        &h[..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..]
    )
}

// DL15. A logical millisecond after the previous allocation also handles a clock
// rollback. The placement record already consumes independent supplied entropy.
fn allocate(s: &mut State, time: &str, placement: &str) -> Result<String> {
    let ms = chrono::DateTime::parse_from_rfc3339(time)
        .map_err(|_| "INST-012: start time is not RFC 3339")?
        .timestamp_millis();
    let mut ms = u64::try_from(ms).map_err(|_| "INST-012: start predates the Unix epoch")?;
    if let Some(last) = &s.instances.high_water {
        let n = bits(last).ok_or("INST-012: invalid high-water ID")?;
        ms = ms.max((n >> 80) as u64 + 1);
    }
    if ms >= 1 << 48 {
        return Err("INST-012: Instance time range exhausted".into());
    }
    let entropy = Sha256::digest(placement.as_bytes());
    let random = u128::from_be_bytes(entropy[..16].try_into().unwrap());
    let n = (u128::from(ms) << 80)
        | (7 << 76)
        | (random & (0xfff << 64))
        | (2 << 62)
        | (random & ((1 << 62) - 1));
    let id = encode(n);
    if !s.allocated_ids.insert(id.clone()) {
        return Err("INST-012: repeated Instance ID".into());
    }
    s.instances.issued.insert(id.clone());
    s.instances.high_water = Some(id.clone());
    Ok(id)
}

fn built_in(s: &State, machine: &Value) -> bool {
    machine["first_start"] == true || crate::machines::controller_hosts(s, machine)
}

pub fn validate(s: &State) -> Result<()> {
    check_history(s).map_err(|reason| format!("INST-012: {reason}. Restore a consistent store."))
}

pub(crate) fn check_history(s: &State) -> Result<()> {
    let h = &s.instances;
    if h.high_water.as_ref() != h.rows.keys().next_back() {
        return Err("the Instance high-water mark differs from the last allocated ID".into());
    }
    let mut live = BTreeSet::new();
    let mut attempts = BTreeSet::new();
    let epoch = s.epoch()?;
    for (id, r) in &h.rows {
        let k = &r.key;
        let require = |ok: bool, reason: &str| {
            if ok {
                Ok(())
            } else {
                Err(format!("Instance {id}: {reason}"))
            }
        };
        require(&k.instance == id, "key differs from its row ID")?;
        require(bits(id).is_some(), "ID is not UUIDv7")?;
        require(
            s.allocated_ids.contains(id),
            "ID missing from the allocation set",
        )?;
        if k.epoch == 0 || k.epoch > epoch {
            return Err(format!(
                "Instance {id}: invalid epoch {} for controller epoch {epoch}",
                k.epoch
            ));
        }
        require(!k.provider.is_empty(), "missing provider")?;
        require(
            matches!(r.events.first(), Some(Event::Start { .. }))
                && !r
                    .events
                    .iter()
                    .skip(1)
                    .any(|e| matches!(e, Event::Start { .. })),
            "history must begin with its only start",
        )?;
        require(
            r.snapshot == decide(&r.events, r.supervisor()),
            "state differs from Instance event history",
        )?;
        require(
            !r.restart
                || (latest(s, &json!(k.object)) == Some(r)
                    && access::object_by_id(s, &json!(k.object))
                        .is_some_and(|o| o["state"] != "retired")),
            "restart superseded by another Instance",
        )?;
        require(
            access::object_by_id(s, &json!(k.object))
                .is_none_or(|o| r.resource == (o["kind"] == "Resource")),
            "subject kind changed",
        )?;
        require(
            if r.local {
                k.provider == k.machine && k.runtime.is_none()
            } else {
                k.provider != k.machine && k.runtime.as_ref().is_some_and(|pin| !pin.is_empty())
            },
            "inconsistent Machine provider or runtime identity",
        )?;
        require(!k.machine.is_empty(), "missing Machine")?;
        require(!k.object.is_empty(), "missing object")?;
        require(!k.placement.is_empty(), "missing placement")?;
        if !attempts.insert(&k.placement) {
            return Err(format!(
                "Instance {id}: placement {} used twice",
                k.placement
            ));
        }
        require(
            !live.contains(&k.object),
            "another live Instance precedes this row",
        )?;
        require(
            (r.phase == Phase::Ended) == r.end.is_some(),
            "end and phase disagree",
        )?;
        require(
            (r.phase == Phase::Lost) == r.loss.is_some(),
            "loss and phase disagree",
        )?;
        require(
            r.end.as_ref().is_none_or(|e| e.valid(r.ran)),
            "inconsistent end evidence",
        )?;
        require(
            r.phase != Phase::Running || r.ran,
            "running without evidence",
        )?;
        require(
            r.grant["placement"] == k.placement,
            "placement differs from grant",
        )?;
        require(
            r.grant["target"] == k.machine,
            "grant targets another Machine",
        )?;
        require(
            r.grant["permitted"] == true,
            "grant does not permit placement",
        )?;
        require(
            r.provider_id
                .as_ref()
                .is_none_or(|p| !p.is_empty() && !p.chars().any(char::is_control)),
            "invalid provider ID",
        )?;
        require(
            chrono::DateTime::parse_from_rfc3339(&r.started_at).is_ok(),
            "invalid start time",
        )?;
        require(
            r.observed_at
                .as_deref()
                .is_none_or(|v| chrono::DateTime::parse_from_rfc3339(v).is_ok()),
            "invalid observation time",
        )?;
        for (value, name) in [
            (&r.sender, "missing sender"),
            (&r.caller, "missing caller"),
            (&r.setup, "missing setup"),
            (&r.invocation, "missing invocation"),
        ] {
            require(value.as_str().is_some_and(|v| !v.is_empty()), name)?;
        }
        require(r.item.is_object(), "invalid held item")?;
        if r.live() {
            live.insert(&k.object);
        }
        if r.live() {
            require(
                access::object_by_id(s, &json!(k.object))
                    .is_none_or(|o| access::id(&o["machine"]) == &k.machine),
                "object moved to another Machine",
            )?;
            if let Some(m) = access::object_by_id(s, &json!(k.machine)) {
                require(
                    built_in(s, m) == r.built_in_role,
                    "Machine role differs from the reservation",
                )?;
            }
        }
    }
    Ok(())
}

pub(crate) fn project(s: &State, r: &Row) -> Value {
    let mut v = render(r);
    v["state"] = json!(r.visible(unreachable(s, &r.key)));
    v
}

fn render(r: &Row) -> Value {
    let k = &r.key;
    let phase = r.phase;
    let mut v = json!({"id":k.instance,"label":r.label,"object":k.object,"machine":k.machine,"state":phase,"startedAt":r.started_at});
    if r.local {
        v["isolation"] = json!("native");
    }
    if let Some(at) = &r.observed_at {
        v["observedAt"] = json!(at);
        v["source"] = if r
            .end
            .as_ref()
            .is_some_and(|e| e.end_cause == Cause::ControllerRestarted)
        {
            json!("controller")
        } else {
            json!(k.provider)
        };
    }
    if let Some(id) = &r.provider_id {
        v["providerId"] = json!(id);
    }
    if let Some(end) = &r.end {
        v.as_object_mut().unwrap().extend(
            serde_json::to_value(end)
                .unwrap()
                .as_object()
                .unwrap()
                .clone(),
        );
        v["endMessage"] = json!(end.end_cause.message());
    }
    if let Some(evidence) = &r.loss {
        v["evidence"] = json!(evidence);
    }
    v
}

fn record(t: &mut Transition, a: &mut Allocation<'_>, c: &Context, key: &Key) -> Result<()> {
    let r = &t.state.instances.rows[&key.instance];
    let mut data = render(r);
    data.as_object_mut().unwrap().remove("id");
    data["instance"] = json!(key.instance);
    data["subject"] = json!(key.object);
    data["owner"] = r.owner.clone();
    data["placement"] = json!(key.placement);
    data["setup"] = r.setup.clone();
    data["epoch"] = json!(key.epoch);
    data["provider"] = json!(key.provider);
    data["action"] = json!("instance-state");
    t.records
        .push(a.record(&mut t.state, &mut t.feed, c, "object-change", data)?);
    Ok(())
}

pub(crate) fn reserve(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    provider: &str,
) -> Result<Key> {
    let s = &mut t.state;
    let v = &s.invocations[i];
    let o = access::object_by_id(s, &v["object"]).ok_or("INST-001: missing subject")?;
    if !matches!(o["kind"].as_str(), Some("Resource" | "Agent")) {
        return Err("INST-001: only a Resource or Agent can run".into());
    }
    if o.get("spec").is_some() {
        return Err("INST-001: a template cannot run".into());
    }
    if !v["setup"]["item"]["item"].is_object() {
        return Err("INST-001: no implementation item selected".into());
    }
    if v["placement"]["permitted"] != true {
        return Err("CON-036: placement not permitted".into());
    }
    if let Some(incumbent) = s
        .instances
        .rows
        .values()
        .find(|r| r.key.object == o["id"] && r.blocks_start())
    {
        return Err(format!(
            "INST-004: Instance {} still occupies the start slot",
            incumbent.key.instance
        ));
    }
    let m = access::object_by_id(s, &o["machine"]).ok_or("INST-001: missing Machine")?;
    if m["kind"] != "Machine" || m["id"] != v["placement"]["target"] {
        return Err("CON-036: placement does not match Machine".into());
    }
    let local = m["first_start"] == true;
    let runtime = if local {
        None
    } else {
        Some(
            crate::machines::admitted_runtime(s, m["id"].as_str().unwrap_or_default())
                .ok_or("MCH-009: no admitted runtime identity (MCH-026)")?
                .to_owned(),
        )
    };
    let supervisor = Supervisor {
        local,
        built_in: built_in(s, m),
        resource: o["kind"] == "Resource",
    };
    let events = vec![Event::Start {
        automatic: v.get("provider_restart").is_some(),
        retired: o["state"] == "retired",
    }];
    let mut row = Row {
        key: Key {
            instance: String::new(),
            object: o["id"].as_str().ok_or("INST-008: no object ID")?.into(),
            machine: m["id"].as_str().ok_or("INST-008: no Machine ID")?.into(),
            provider: provider.into(),
            runtime,
            epoch: s.epoch()?,
            placement: v["placement"]["placement"]
                .as_str()
                .ok_or("CON-036: no placement ID")?
                .into(),
        },
        label: format!(
            "{}@{}",
            o["name"].as_str().ok_or("missing object name")?,
            m["name"].as_str().ok_or("missing Machine name")?
        ),
        revision: o["revision"].clone(),
        owner: access::id(&o["owner"]).clone(),
        setup: v["provider_restart"]
            .get("setup")
            .unwrap_or(&v["id"])
            .clone(),
        caller: v["caller"].clone(),
        sender: v["sender"].clone(),
        invocation: v["id"].clone(),
        attempt: v["attempt"].clone(),
        grant: v["placement"].clone(),
        item: v["setup"]["item"].clone(),
        local,
        built_in_role: supervisor.built_in,
        resource: supervisor.resource,
        started_at: a.evidence.time.clone(),
        snapshot: decide(&events, supervisor),
        events,
        home: false,
        login_home: None,
    };
    if !local {
        // Hold the provider revision with the placement that chose it.
        row.grant["providerRevision"] = access::object_by_id(s, &json!(provider))
            .ok_or("INST-005: placement requires the original provider")?["revision"]
            .clone();
    }
    take(t, &json!(row.key.object));
    let s = &mut t.state;
    row.key.instance = allocate(s, &a.evidence.time, &row.key.placement)?;
    let key = row.key.clone();
    s.invocations[i]["instance"] = json!(key.instance);
    feed::instance(&mut t.feed, &row);
    s.instances.rows.insert(key.instance.clone(), row);
    record(t, a, c, &key)?;
    Ok(key)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ObservationResult {
    Applied,
    Stale,
    Final,
    Inapplicable,
}

/// Cleanup can confirm the whole unit even after the program has exited.
pub fn recorded_key<'a>(s: &'a State, instance: &str) -> Option<&'a Key> {
    s.instances.rows.get(instance).map(|r| &r.key)
}

pub fn live_for_provider(s: &State, provider: &str) -> Vec<Key> {
    s.instances
        .rows
        .values()
        .filter(|r| r.live() && r.key.provider == provider && !r.local)
        .map(|r| r.key.clone())
        .collect()
}

// A confirmed change concerns every Instance on the old runtime. An error
// returned by a provider never supplies this independent admission evidence.
pub(crate) fn runtime_changed(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    key: &Key,
    runtime: Option<&str>,
) -> Result<bool> {
    let Some(runtime) = runtime.filter(|id| !id.trim().is_empty()) else {
        return Ok(false);
    };
    if key.runtime.as_deref().is_none_or(|old| old == runtime)
        || key.runtime.as_deref() != crate::machines::admitted_runtime(&t.state, &key.machine)
        || key.epoch != t.state.epoch()?
        || by_id(&t.state, &json!(key.instance)).is_none_or(|r| r.key != *key || !r.live())
    {
        return Ok(false);
    }
    let at = &a.evidence.time;
    if let Some(pin) = t
        .state
        .machine_reports
        .get_mut(&key.machine)
        .and_then(|r| r.pin.as_mut())
    {
        pin.changed = Some(crate::admission::Change {
            runtime: runtime.into(),
            at: at.clone(),
            source: key.provider.clone(),
        });
    }
    feed::machine(&t.state, &mut t.feed, &key.machine, &key.provider, at);
    runtime_changed_on(t, a, c, &key.machine)?;
    Ok(true)
}

/// A report may also open one notice. Each live reservation needs a record.
pub fn report_id_supply(s: &State, machine: &str) -> usize {
    1 + s
        .instances
        .rows
        .values()
        .filter(|r| r.live() && r.key.machine == machine)
        .count()
}

// The verified report identifies the Machine directly, even before its
// first reservation. Never select a representative Instance or a new provider.
pub(crate) fn runtime_changed_on(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    machine: &str,
) -> Result<()> {
    let keys = t
        .state
        .instances
        .rows
        .values()
        .filter(|r| r.live() && r.key.machine == machine)
        .map(|r| r.key.clone())
        .collect::<Vec<_>>();
    for k in keys {
        observe(
            t,
            a,
            c,
            &k,
            Observation::Gone {
                evidence: Loss::RuntimeChanged,
            },
        )?;
    }
    crate::machines::revoke_runtime(&mut t.state, machine);
    Ok(())
}

/// Only the exact committed unit can be stopped. Missing history is
/// uncertain even if the runner currently has no matching handle.
pub fn stop_ended(s: &State, key: &Key) -> Result<Option<bool>> {
    match s.instances.rows.get(&key.instance) {
        Some(r) if r.key != *key || !r.local => Err(
            "INST-008: stop does not match this native Instance. Check the original placement."
                .into(),
        ),
        Some(r) => Ok(Some(r.native_stop_ended())),
        None if s.instances.issued.contains(&key.instance) => Ok(None),
        None => Err("INST-012: no such Instance was issued. Check its ID.".into()),
    }
}

pub(crate) fn by_id<'a>(s: &'a State, id: &Value) -> Option<&'a Row> {
    s.instances.rows.get(id.as_str()?)
}

pub(crate) fn observe(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    key: &Key,
    observation: Observation,
) -> Result<ObservationResult> {
    observe_at(t, a, c, key, observation, None)
}

pub(crate) fn observe_at(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    key: &Key,
    observation: Observation,
    observed_at: Option<&str>,
) -> Result<ObservationResult> {
    use ObservationResult::*;
    let epoch = t.state.epoch()?;
    // The current admission writer can establish Machine-wide loss even
    // for an older reservation. The role input checks its epoch before
    // entering runtime_changed_on.
    let verified_change = matches!(
        observation,
        Observation::Gone {
            evidence: Loss::RuntimeChanged
        }
    );
    let Some(row) = t
        .state
        .instances
        .rows
        .get_mut(&key.instance)
        .filter(|r| r.key == *key && (verified_change || key.epoch == epoch))
    else {
        t.decisions.push(crate::decision("ignore-stale-instance-observation",
            &["INST-013","MCH-036"], &[], json!({"instance":key.instance,
            "epoch":key.epoch,"currentEpoch":epoch,"reason":"Instance key or epoch does not match"}),vec![]));
        return Ok(Stale);
    };
    let before = row.snapshot.clone();
    if let Observation::Running {
        provider_id: Some(id),
    } = &observation
        && (!decision::valid_id(id) || row.provider_id.as_ref().is_some_and(|old| old != id))
    {
        t.decisions.push(crate::decision("ignore-conflicting-provider-id", &["INST-017"], &[],
            json!({"instance":key.instance,"reason":"The provider ID is invalid or changed for the same Instance."}), vec![]));
    }
    if let Observation::Ended { end } = &observation
        && (!end.valid(row.ran) || (!row.live() && row.end.as_ref() != Some(end)))
    {
        t.decisions.push(crate::decision("ignore-conflicting-instance-end",&["INST-014"],&[],
            json!({"instance":key.instance,"reason":"The reported end conflicts with the Instance history."}),vec![]));
    }
    row.append(
        &mut t.feed,
        Event::Observed {
            observation: observation.clone(),
            at: observed_at.unwrap_or(&a.evidence.time).into(),
        },
    );
    if !before.live() {
        return Ok(Final);
    }
    if matches!(observation, Observation::Ended { .. }) && row.end.is_none()
        || matches!(observation, Observation::Starting) && row.phase != Phase::Starting
        || matches!(observation, Observation::Running { .. }) && row.phase != Phase::Running
    {
        return Ok(Inapplicable);
    }
    if before.phase != row.phase || before.provider_id != row.provider_id {
        record(t, a, c, key)?;
    }
    Ok(Applied)
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LaunchBlock {
    Reservation,
    Epoch,
    Machine,
    Placement,
    Delivery,
}

impl LaunchBlock {
    pub fn reason(self) -> (&'static str, &'static str) {
        match self {
            Self::Reservation => (
                "INST-004",
                "The Instance reservation no longer permits this operation.",
            ),
            Self::Epoch => ("MCH-036", "The Machine epoch changed before dispatch."),
            Self::Machine => (
                "MCH-011",
                "The placed Machine or its original runtime binding is unavailable. Check the Machine and its provider before retrying.",
            ),
            Self::Placement => ("CON-036", "The Machine grant changed before launch."),
            Self::Delivery => (
                "SEC-025",
                "A private delivery channel is required before launch.",
            ),
        }
    }
}

/// Recheck the same grant, execution identity and Machine at delivery.
pub fn current(s: &State, intent: &Value) -> std::result::Result<(), LaunchBlock> {
    let key: Key = serde_json::from_value(intent["instanceKey"].clone())
        .map_err(|_| LaunchBlock::Reservation)?;
    if key.object != intent["subject"]
        || key.placement != intent["placement"]
        || key.instance != intent["inputs"]["instance"]
        || key.machine != intent["inputs"]["machine"]
        || key.object != intent["inputs"]["object"]
    {
        return Err(LaunchBlock::Reservation);
    }
    if key.epoch != intent["epoch"] {
        return Err(LaunchBlock::Epoch);
    }
    may_spawn(
        s,
        &key,
        intent["invocation"]
            .as_str()
            .ok_or(LaunchBlock::Reservation)?,
    )
}

/// Teardown evidence masks liveness. The serving boot owns the terminal cause.
pub(crate) fn teardown(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    key: &Key,
    absent: bool,
) -> Result<bool> {
    let epoch = t.state.epoch()?;
    let Some(row) = t
        .state
        .instances
        .rows
        .get_mut(&key.instance)
        .filter(|r| r.key == *key && key.epoch == epoch)
    else {
        return Ok(false);
    };
    let before = row.snapshot.clone();
    row.append(&mut t.feed, Event::Teardown { absent });
    if row.snapshot == before {
        return Ok(false);
    }
    let facts = json!({"action":"instance-teardown","subject":key.object,"machine":key.machine,"instance":key.instance,"groupAbsent":absent,"placement":key.placement});
    t.records
        .push(a.record(&mut t.state, &mut t.feed, c, "object-change", facts)?);
    Ok(true)
}

/// Only a final observation for this exact key can decide a refusal before commit.
/// Ended and Lost never become Running again (INST-013). A live Instance can
/// still become dispatchable, so leave its decision to the delivery writer.
pub fn probe_refusal(s: &State, key: &Key) -> Option<LaunchBlock> {
    let row = s.instances.rows.get(&key.instance)?;
    if row.key != *key || row.live() {
        return None;
    }
    workload(s, key).err()
}

/// The wire writer supplies the exact session it selected, even across discovery.
pub fn workload(s: &State, key: &Key) -> std::result::Result<(), LaunchBlock> {
    dispatch(s, key, Operation::Workload, "", None, false)
}

pub fn may_spawn(s: &State, key: &Key, invocation: &str) -> std::result::Result<(), LaunchBlock> {
    dispatch(s, key, Operation::Start, invocation, None, false)
}

fn unreachable(s: &State, key: &Key) -> bool {
    access::object_by_id(s, &json!(key.object))
        .is_none_or(|o| crate::machines::unready(s, o).is_some())
}

pub(crate) fn connectivity(t: &mut Transition) {
    let s = &mut t.state;
    let changes: Vec<_> = s
        .instances
        .rows
        .values()
        .filter(|r| r.live())
        .filter_map(|r| {
            let down = unreachable(s, &r.key);
            (down != r.disconnected).then(|| (r.key.instance.clone(), down))
        })
        .collect();
    for (id, down) in changes {
        s.instances.rows.get_mut(&id).unwrap().append(
            &mut t.feed,
            if down {
                Event::Disconnected
            } else {
                Event::Reconnected
            },
        );
    }
}

pub(crate) fn lost(s: &State, subject: &Value) -> bool {
    latest(s, &subject["id"]).is_some_and(|r| r.loss == Some(Loss::MachineLost))
        || access::object(s, &subject["machine"]).is_some_and(|m| m["state"] == "retired")
}

// Both readiness and a shutdown cut can claim a provider operation. Correlate
// the recorded reservation and any retained wire intent before dispatch.
pub(crate) fn provider_claim(
    s: &State,
    v: &Value,
    operation: Operation,
    waiting: Option<&Value>,
) -> std::result::Result<Key, LaunchBlock> {
    let facts = &v["provider_call"];
    let k = &by_id(s, &v["instance"])
        .ok_or(LaunchBlock::Reservation)?
        .key;
    if k.object != v["object"]
        || facts.get("denial").is_some()
        || facts["target"] != k.provider
        || facts["subject"] != k.object
        || facts["machine"] != k.machine
        || facts["instance"] != k.instance
        || facts["attempt"] != k.placement
        || waiting.is_some_and(|intent| {
            intent["instanceKey"] != json!(k)
                || intent["epoch"].as_u64() != s.epoch().ok()
                || intent["invocation"] != v["id"]
                || intent["subject"] != k.object
                || intent["provider"] != k.provider
                || intent["revision"] != facts["revision"]
                || intent["inputs"]["instance"] != k.instance
                || intent["inputs"]["object"] != k.object
                || intent["inputs"]["machine"] != k.machine
        })
    {
        return Err(LaunchBlock::Reservation);
    }
    dispatch(
        s,
        k,
        operation,
        v["id"].as_str().unwrap_or_default(),
        Some(&facts["revision"]),
        v["retirement"]["unregister"] == true,
    )?;
    Ok(k.clone())
}

// The launch key never changes. A new last stop belongs to the boot that
// dispatched that removal, even for an Instance retained from an earlier one.
pub(crate) fn request_epoch(v: &Value, key: &Key) -> u64 {
    if v["retirement"]["unregister"] == true {
        v["retirement"]["stopEpoch"].as_u64().unwrap_or_default()
    } else {
        key.epoch
    }
}

pub(crate) fn dispatch(
    s: &State,
    key: &Key,
    operation: Operation,
    invocation: &str,
    revision: Option<&Value>,
    unregister: bool,
) -> std::result::Result<(), LaunchBlock> {
    let subject = json!(key.object);
    let row = if unregister && operation == Operation::Stop {
        by_id(s, &json!(key.instance))
    } else {
        latest(s, &subject)
    }
    .ok_or(LaunchBlock::Reservation)?;
    let machine = access::object_by_id(s, &json!(key.machine));
    let binding = machine.is_some()
        && if row.local {
            key.runtime.as_deref() == crate::machines::admitted_runtime(s, &key.machine)
        } else {
            row.bound_provider(s)
                .is_some_and(|p| revision.is_none_or(|rev| p["revision"] == *rev))
        };
    let epoch = if unregister && operation == Operation::Stop {
        s.invocations
            .iter()
            .find(|v| {
                v["id"] == invocation && v["object"] == key.object && v["state"] == "in-progress"
            })
            .map(|v| request_epoch(v, key))
    } else {
        Some(key.epoch)
    };
    row.dispatch(Intent {
        operation,
        current_epoch: epoch.is_some_and(|e| s.epoch().ok() == Some(e)),
        current_key: row.key == *key
            && (operation != Operation::Start || row.invocation == invocation),
        binding,
        unreachable: unreachable(s, key),
        unregister,
        declared_lost: machine.is_some_and(|m| m["state"] == "retired"),
        grant: operation != Operation::Start
            || crate::placement::current(s, &json!(invocation), &subject, &json!(key.placement)),
    })
}

pub(crate) fn stopping(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    key: &Key,
) -> Result<()> {
    append(t, key, Event::StopReserved)?;
    if t.state.instances.rows[&key.instance].live() {
        record(t, a, c, key)?;
    }
    Ok(())
}

impl StopReply {
    // INST-005, INST-008, INST-010. The outcome alone proves neither
    // that the provider recorded its obligation nor that the unit is gone.
    pub(crate) fn provider(key: &Key, current: bool, outcome: &str, outputs: &Value) -> Self {
        match (current, outcome, outputs["state"].as_str()) {
            (true, "succeeded", Some("stopped")) if outputs["instance"] == key.instance => {
                Self::Succeeded
            }
            (true, "unknown", Some("owed")) if outputs["instance"] == key.instance => Self::Owed,
            (true, "failed", _) => Self::Failed,
            _ => Self::Unknown,
        }
    }
}

pub(crate) fn stop_reply(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    key: &Key,
    reply: StopReply,
) -> Result<&'static str> {
    let before = t.state.instances.rows[&key.instance].phase;
    append(
        t,
        key,
        Event::StopReply {
            reply,
            at: a.evidence.time.clone(),
        },
    )?;
    let row = &t.state.instances.rows[&key.instance];
    let outcome = row.retirement.unwrap().outcome();
    if before != row.phase {
        record(t, a, c, key)?;
    }
    Ok(outcome)
}

pub(crate) fn boot(t: &mut Transition, a: &mut Allocation<'_>, c: &Context) -> Result<()> {
    validate(&t.state)?;
    let mut ends = Vec::new();
    for row in t.state.instances.rows.values_mut() {
        if row.live() || row.restart {
            let live = row.live();
            if live
                && !t
                    .state
                    .objects
                    .iter()
                    .any(|o| o["id"] == row.key.object && o["state"] != "retired")
            {
                row.append(&mut t.feed, Event::Retired);
            }
            row.append(
                &mut t.feed,
                Event::Boot {
                    at: a.evidence.time.clone(),
                },
            );
            if live && !row.live() {
                ends.push(row.key.clone());
            }
        }
    }
    for key in ends {
        record(t, a, c, &key)?;
    }
    t.reply = json!({"restored":true});
    Ok(())
}

pub fn pending(s: &State) -> Vec<String> {
    s.instances
        .rows
        .values()
        .filter(|r| r.restart)
        .map(|r| r.key.object.clone())
        .collect()
}

#[cfg(any(test, feature = "test-hooks"))]
pub(crate) fn queued(s: &State, subject: &Value) -> bool {
    latest(s, subject).is_some_and(|r| r.restart)
}

pub(crate) fn take(t: &mut Transition, subject: &Value) -> Option<()> {
    let row = t
        .state
        .instances
        .rows
        .values_mut()
        .rev()
        .find(|r| subject == &r.key.object)?;
    if !row.restart {
        return None;
    }
    row.append(&mut t.feed, Event::Consumed);
    Some(())
}

#[cfg(any(test, feature = "test-hooks"))]
#[doc(hidden)]
pub fn running(s: &mut State, c: &Context, subject: &str) -> Key {
    fixture_instance(s, c, subject, true)
}

#[cfg(any(test, feature = "test-hooks"))]
#[doc(hidden)]
pub fn starting(s: &mut State, c: &Context, subject: &str) -> Key {
    fixture_instance(s, c, subject, false)
}

#[cfg(any(test, feature = "test-hooks"))]
fn fixture_instance(s: &mut State, c: &Context, subject: &str, running: bool) -> Key {
    let mut t = Transition::empty(std::mem::take(s));
    let machine =
        access::id(&access::object_by_id(&t.state, &json!(subject)).unwrap()["machine"]).clone();
    let i = t.state.invocations.len();
    t.state.invocations.push(json!({"id":"original-setup","attempt":1,"object":subject,"sender":"root",
        "caller":"root","placement":{"target":machine,"placement":"original-grant","permitted":true},
        "setup":{"item":{"item":{"command":["test"]}}}}));
    let e = crate::Evidence {
        ids: vec!["original-start".into(), "original-observation".into()],
        time: "2026-11-01T00:00:00Z".into(),
        revisions: vec![],
        state_bytes: None,
        suffixes: vec![],
    };
    let mut a = Allocation {
        evidence: &e,
        cursor: 0,
    };
    let key = reserve(&mut t, &mut a, c, i, machine.as_str().unwrap()).unwrap();
    if running {
        observe(
            &mut t,
            &mut a,
            c,
            &key,
            Observation::Running { provider_id: None },
        )
        .unwrap();
    }
    t.state.invocations.pop();
    *s = t.state;
    key
}

#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) mod model;

// Match every holding, including Agent login mounts, to the same owner.
// A terminal process report by itself cannot pay a whole-unit stop debt.
pub(crate) fn storage_owner<'a>(
    s: &'a State,
    id: &Value,
    machine: &Value,
    provider: &str,
    local: bool,
) -> Option<Option<&'a Row>> {
    let mut owner = None;
    for r in s.instances.rows.values() {
        let direct = id == &r.key.object;
        let login = r.login_home.as_ref().is_some_and(|x| id == x);
        if !direct && !login {
            continue;
        }
        if r.blocks_start() || r.restart || r.phase != Phase::Ended {
            return None;
        }
        if !(direct && r.home || login) {
            continue;
        }
        if r.local != local
            || machine != &r.key.machine
            || r.key.provider != provider
            || !local && r.bound_provider(s).is_none()
            || !(r.teardown == Some(true)
                || r.events.iter().any(|e| {
                    matches!(
                        e,
                        Event::StopReply {
                            reply: StopReply::Succeeded,
                            ..
                        } | Event::RoleStopReply {
                            reply: StopReply::Succeeded
                        }
                    )
                })
                || r.end
                    .as_ref()
                    .is_some_and(|e| matches!(e.end_cause, Cause::Stopped | Cause::Retired)))
        {
            return None;
        }
        if direct && r.home {
            // Rows are ordered by monotonic Instance ID (INST-012). A clock
            // rollback can make a later holder's startedAt earlier.
            owner.get_or_insert(r);
        }
    }
    Some(owner)
}

pub(crate) fn discharge(s: &mut State, id: &Value) {
    for r in s.instances.rows.values_mut() {
        if id == &r.key.object {
            r.home = false
        }
        if r.login_home.as_ref().is_some_and(|x| id == x) {
            r.login_home = None
        }
    }
}
