//! Deterministic transitions. No filesystem, clock, network, process or ambient allocation.
//! The caller supplies the built-in templates, names, time, machine evidence and unique IDs.
//! Unsupported cases and broken embedding inputs are errors, never Conduit reasons.
//! Clippy enforces this: `clippy.toml`, beside this crate's `Cargo.toml`, names the functions,
//! types and macros that reach outside the core, and the attributes below forbid allowing them.
//! Unsafe code is forbidden too, so that no foreign function can be declared.
#![forbid(unsafe_code)]
#![forbid(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::disallowed_types
)]

pub mod access;
pub mod admission;
pub mod archives;
mod assignment;
pub mod authority;
mod client_ids;
mod clients;
pub mod confirmation;
pub mod feed;
pub mod grants;
mod guard;
mod guard_ask;
#[cfg(test)]
mod guard_tests;
pub mod source;
pub use clients::file_failed as client_file_failed;
mod exclusion;
#[cfg(test)]
mod exclusion_tests;
pub mod explain;
pub mod instances;
pub mod inventory;
pub mod lifecycle;
mod limits;
#[cfg(test)]
mod limits_tests;
pub mod login_resource;
#[cfg(test)]
mod login_resource_tests;
pub mod machines;
pub mod packages;
mod pending;
mod proposals;
mod record_fault;
pub use record_fault::{Delivery, RecordFault};
pub mod placement;
pub mod records;
pub mod registration;
mod stop;
#[cfg(test)]
mod stop_tests;
pub use stop::StopState;
pub mod requests;
#[cfg(test)]
mod reserved_tests;
mod retirement;
mod revisions;
pub mod schemas;
mod secrets;
mod sign_in;
mod usage;
pub mod work;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

type Result<T> = std::result::Result<T, String>;

/// Assigned runner variables, embedded from the single names source at build time.
/// This keeps resolution pure and lets the shell use the very same names (MAN-018).
pub fn run_variables() -> &'static BTreeMap<String, String> {
    static NAMES: std::sync::OnceLock<BTreeMap<String, String>> = std::sync::OnceLock::new();
    NAMES.get_or_init(|| {
        let names = conduit_loader::read_bytes(
            conduit_loader::Syntax::Yaml,
            include_bytes!("../../../../spec/names.yaml"),
        )
        .expect("built-in names must be valid")[0]
            .to_json();
        [
            "controllerUrlVariable",
            "identityDirVariable",
            "homeDirVariable",
            "isolationVariable",
        ]
        .into_iter()
        .map(|key| {
            (
                key.into(),
                names[key].as_str().expect("assigned variable").into(),
            )
        })
        .collect()
    })
}

/// Values read at the edge from the specification, not a second copy of its assigned names.
#[derive(Clone, Debug)]
pub struct Context {
    pub builtin: Option<packages::Project>,
    pub core_package: String,
    pub meta_prefix: String,
    pub templates: BTreeMap<String, Value>,
    pub record_source: String,
    /// Availability only. The shell owns the private receiver and its values.
    pub own_launch_receiver: bool,
    /// Availability only: whether the machine role holds an enforcer that can
    /// take a consumer's credential into private custody (SEC-010). The shell
    /// owns the enforcer and the value; production registers none.
    pub credential_enforcer: bool,
    pub core_environment: schemas::Environment,
}

#[derive(Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct State {
    /// LIF-035: writer observations for this transition only. Never accepted on the wire.
    #[serde(skip)]
    pub resource_data: BTreeMap<String, ResourceData>,
    /// One daemon fixture transition only. Never accepted from an input or store.
    #[cfg(feature = "test-hooks")]
    #[serde(skip)]
    pub test_confirmed_interface_retirement: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop: Option<StopState>,
    #[serde(default)]
    pub trust: authority::Trust,
    pub started: bool,
    #[serde(deserialize_with = "machines::read_objects")]
    pub objects: Vec<Value>,
    pub records: Vec<Value>,
    #[serde(default)]
    pub instances: instances::History,
    #[serde(default)]
    pub journal: Vec<feed::Entry>,
    #[serde(default)]
    pub journals: BTreeMap<String, feed::Journal>,
    #[serde(default)]
    pub cursor_seal: Option<feed::Seal>,
    pub allocated_ids: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tombstones: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub machine_reports: BTreeMap<String, machines::Report>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub pending_actions: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub sign_in_holds: BTreeMap<String, Value>,
    /// LGN-009: observations are controller state and survive a purge of their end records.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub limit_observations: BTreeMap<String, limits::Observations>,
    /// LGN-010 / DL2: absent in old stores; reports outlast their records.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub guard_reports: BTreeMap<String, guard::Kept>,
    /// LGN-006 / DL2: only active asks, absent in earlier stores.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub guard_asks: BTreeMap<String, guard_ask::Ask>,
    /// LGN-006 / DL2: fixed no-report periods, independent of active asks.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub guard_no_reports: BTreeMap<String, guard_ask::NoReport>,
    /// CON-041: usage by grant ID outlives closure, tombstone lift and record purge.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub assignment_usage: BTreeMap<String, assignment::Usage>,
    /// PRV-017 / REC-004: an active install outlives its purgeable records.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub source_requests: BTreeMap<String, source::Pending>,
    /// ACC-029 / ACC-053 / ACC-055: immutable kind and owner facts for IDs named by bounds.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub bound_targets: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub record_gaps: Vec<Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub invocations: Vec<Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub installed_packages: Vec<archives::InstalledPackage>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub preinstalled_snapshots: Vec<packages::Snapshot>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResourceData {
    Retained,
    Unknown,
}

// REC-008 limits record content to authorized readers. In particular a
// provider Type can retain a full fetch URI and the returned archive.
impl std::fmt::Debug for State {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("State")
            .field("started", &self.started)
            .field("objects", &self.objects.len())
            .field("records", &self.records.len())
            .finish_non_exhaustive()
    }
}

fn first_epoch() -> u64 {
    1
}

impl State {
    /// Store validation must see every match, even in a damaged document.
    pub fn core_pools(&self) -> impl Iterator<Item = &Value> {
        self.objects
            .iter()
            .filter(|o| o["kind"] == "Pool" && o["name"] == "core" && o.get("spec").is_none())
    }

    pub fn core_status(&self) -> Option<&Value> {
        self.core_pools().next()?.get("status")
    }

    fn epoch(&self) -> Result<u64> {
        // Direct controller inputs may start with a bare Pool and no status.
        // A started store must have status and epoch before reaching step.
        match self.core_status() {
            None => Ok(first_epoch()),
            Some(status) => status["epoch"]
                .as_u64()
                .filter(|e| *e > 0)
                .ok_or_else(|| "invalid controller epoch (FST-007)".into()),
        }
    }

    pub fn selected_package_item(
        &self,
        object: &Value,
        selected: &Value,
    ) -> Option<(&archives::InstalledPackage, &Value)> {
        let (address, name) = selected["selection"].as_str()?.rsplit_once('#')?;
        let held = object["held"]["contexts"].get(selected["scope"].as_str()?)?;
        self.installed_packages.iter().find_map(|installed| {
            let package = &installed.package;
            if address != package.address
                || held["version"] != package.version
                || held["digest"] != package.digest
            {
                return None;
            }
            let item = package.project.manifest.as_ref()?["implementations"].get(name)?;
            Some((installed, item))
        })
    }

    /// Keep the State serialization layout while allowing the store to supply its
    /// archive-backed package representation without cloning or serializing members.
    pub fn with_installed_packages<'a, P: Serialize>(
        &'a self,
        installed_packages: &'a [P],
    ) -> impl Serialize + 'a {
        // Keep this exhaustive so a new State field cannot silently be lost on disk.
        let State {
            #[cfg(feature = "test-hooks")]
                test_confirmed_interface_retirement: _,
            stop,
            trust,
            started,
            objects,
            records,
            instances,
            journal,
            journals,
            cursor_seal,
            allocated_ids,
            tombstones,
            machine_reports,
            pending_actions,
            sign_in_holds,
            limit_observations,
            guard_reports,
            guard_asks,
            guard_no_reports,
            assignment_usage,
            source_requests,
            bound_targets,
            record_gaps,
            invocations,
            installed_packages: _,
            preinstalled_snapshots,
            resource_data: _,
        } = self;
        #[derive(Serialize)]
        struct StateRef<'a, P> {
            #[serde(skip_serializing_if = "Option::is_none")]
            stop: &'a Option<StopState>,
            trust: &'a authority::Trust,
            started: bool,
            objects: &'a [Value],
            records: &'a [Value],
            instances: &'a instances::History,
            #[serde(skip_serializing_if = "<[feed::Entry]>::is_empty")]
            journal: &'a [feed::Entry],
            #[serde(skip_serializing_if = "BTreeMap::is_empty")]
            journals: &'a BTreeMap<String, feed::Journal>,
            #[serde(skip_serializing_if = "Option::is_none")]
            cursor_seal: &'a Option<feed::Seal>,
            allocated_ids: &'a BTreeSet<String>,
            #[serde(skip_serializing_if = "BTreeMap::is_empty")]
            tombstones: &'a BTreeMap<String, Value>,
            #[serde(skip_serializing_if = "BTreeMap::is_empty")]
            machine_reports: &'a BTreeMap<String, machines::Report>,
            #[serde(skip_serializing_if = "BTreeMap::is_empty")]
            pending_actions: &'a BTreeMap<String, Value>,
            #[serde(skip_serializing_if = "BTreeMap::is_empty")]
            sign_in_holds: &'a BTreeMap<String, Value>,
            #[serde(skip_serializing_if = "BTreeMap::is_empty")]
            limit_observations: &'a BTreeMap<String, limits::Observations>,
            #[serde(skip_serializing_if = "BTreeMap::is_empty")]
            guard_reports: &'a BTreeMap<String, guard::Kept>,
            #[serde(skip_serializing_if = "BTreeMap::is_empty")]
            guard_asks: &'a BTreeMap<String, guard_ask::Ask>,
            #[serde(skip_serializing_if = "BTreeMap::is_empty")]
            guard_no_reports: &'a BTreeMap<String, guard_ask::NoReport>,
            #[serde(skip_serializing_if = "BTreeMap::is_empty")]
            assignment_usage: &'a BTreeMap<String, assignment::Usage>,
            #[serde(skip_serializing_if = "BTreeMap::is_empty")]
            source_requests: &'a BTreeMap<String, source::Pending>,
            #[serde(skip_serializing_if = "BTreeMap::is_empty")]
            bound_targets: &'a BTreeMap<String, Value>,
            #[serde(skip_serializing_if = "<[Value]>::is_empty")]
            record_gaps: &'a [Value],
            #[serde(skip_serializing_if = "<[Value]>::is_empty")]
            invocations: &'a [Value],
            #[serde(skip_serializing_if = "<[P]>::is_empty")]
            installed_packages: &'a [P],
            #[serde(skip_serializing_if = "<[packages::Snapshot]>::is_empty")]
            preinstalled_snapshots: &'a [packages::Snapshot],
        }
        StateRef {
            stop,
            trust,
            started: *started,
            objects,
            records,
            instances,
            journal,
            journals,
            cursor_seal,
            allocated_ids,
            tombstones,
            machine_reports,
            pending_actions,
            sign_in_holds,
            limit_observations,
            guard_reports,
            guard_asks,
            guard_no_reports,
            assignment_usage,
            source_requests,
            bound_targets,
            record_gaps,
            invocations,
            installed_packages,
            preinstalled_snapshots,
        }
    }
}

impl Serialize for State {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        self.with_installed_packages(&self.installed_packages)
            .serialize(serializer)
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Evidence {
    #[serde(default, rename = "stateBytes")]
    pub state_bytes: Option<u64>,
    pub time: String,
    pub ids: Vec<String>,
    #[serde(default)]
    pub revisions: Vec<String>,
    #[serde(default)]
    pub suffixes: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Machine {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, rename = "type", skip_serializing_if = "Option::is_none")]
    pub machine_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platform: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lease: Option<String>,
    #[serde(
        default,
        rename = "conduitdVersion",
        skip_serializing_if = "Option::is_none"
    )]
    pub conduitd_version: Option<String>,
    pub hostname: String,
    pub labels: BTreeMap<String, String>,
    pub state: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub sender: String,
    pub caller: String,
    pub conduit: String,
    /// The actual Conduit target, distinct from an object named in operation inputs.
    pub target: String,
    /// Qualified operation reference, as held by the target.
    pub operation: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Input {
    ExportRecords {
        #[serde(default)]
        unreadable: Vec<String>,
    },
    Invoke {
        evidence: Evidence,
        request: access::AccessRequest,
        #[serde(default)]
        key: Option<String>,
        #[serde(default)]
        archive: Option<archives::ArchiveInput>,
    },
    Complete {
        evidence: Evidence,
        invocation: String,
        attempt: u64,
        completion: requests::Completion,
    },
    Respond {
        evidence: Evidence,
        invocation: String,
        attempt: u64,
        identity: access::Identity,
        #[serde(default)]
        responses: Value,
        #[serde(default)]
        meta: Value,
    },
    GuardAskDeadline {
        evidence: Evidence,
        invocation: String,
        attempt: u64,
    },
    SignInWaitEnded {
        evidence: Evidence,
        invocation: String,
        attempt: u64,
    },
    Cancel {
        evidence: Evidence,
        invocation: String,
        #[serde(default)]
        confirmation: Option<Value>,
    },
    SetupReport {
        evidence: Evidence,
        invocation: String,
        report: lifecycle::Report,
    },
    Stop {
        evidence: Evidence,
        #[serde(default)]
        means: Option<String>,
        #[serde(default, rename = "graceEnded")]
        grace_ended: bool,
    },
    ControllerBoot {
        evidence: Evidence,
    },
    InstanceObserved {
        evidence: Evidence,
        key: instances::Key,
        observation: instances::Observation,
        /// A host reading distinct from the reservation's admitted runtime.
        #[serde(default, rename = "runtimeIdentity")]
        runtime_identity: Option<String>,
    },
    RestartResource {
        evidence: Evidence,
        object: String,
    },
    Recover {
        evidence: Evidence,
    },
    InstanceHome {
        key: instances::Key,
    },
    InstanceTeardown {
        evidence: Evidence,
        #[serde(rename = "groupAbsent")]
        group_absent: bool,
        key: instances::Key,
    },
    ExpireOutputs {
        invocation: String,
    },
    Access {
        evidence: Evidence,
        request: access::AccessRequest,
    },
    ListTools {
        identity: access::Identity,
    },
    InstallArchive {
        archive: archives::ArchiveInput,
        snapshots: Vec<packages::Snapshot>,
        builtin: packages::Project,
    },
    RegisterProject {
        snapshots: Vec<packages::Snapshot>,
        builtin: packages::Project,
        project: packages::Project,
        evidence: Evidence,
        request: Request,
    },
    ResolveProject {
        snapshots: Vec<packages::Snapshot>,
        builtin: packages::Project,
        project: packages::Project,
    },
    ToolDefinition {
        consumer: String,
        conduit: String,
        operation: String,
    },
    CheckAuthored {
        environment: schemas::Environment,
        scope: String,
        documents: Vec<Value>,
    },
    EvaluateSchema {
        environment: schemas::Environment,
        scope: String,
        schema: Value,
        value: Value,
        mode: String,
    },
    RoleProviderStop {
        evidence: Evidence,
        instance: String,
        reason: Option<String>,
        outputs: Option<Value>,
        subject: String,
        target: String,
        outcome: Option<String>,
        #[serde(default, rename = "extensionRejected")]
        extension_rejected: bool,
    },
    RoleRefusedEpoch {
        evidence: Evidence,
        #[serde(rename = "instructionKind")]
        kind: String,
        received: u64,
        highest: u64,
    },
    FirstStart {
        #[serde(default = "first_epoch")]
        epoch: u64,
        evidence: Evidence,
        machine: Machine,
        #[serde(rename = "trustDomain")]
        trust_domain: String,
    },
    Submit {
        evidence: Evidence,
        request: Request,
        documents: Vec<Value>,
    },
    Request {
        evidence: Evidence,
        request: Request,
        /// Already-resolved object named by this lifecycle operation, not its target.
        object: String,
    },
}

#[derive(Clone, Debug, Serialize)]
pub struct Decision {
    pub action: String,
    pub promises: Vec<String>,
    /// Implementation-defined choices are never promise IDs or diagnostic rule IDs.
    pub implementation_choices: Vec<String>,
    pub facts: Value,
    pub affected: Vec<String>,
    /// The portable project adapter needs the registration notes even when
    /// signed creation replaces the registration reply with an approval receipt.
    #[serde(skip)]
    pub registration_diagnostics: Option<Box<Value>>,
}

/// A final core reply for callers waiting on one dispatched request attempt.
/// It remains available even when the invocation is removed or a previous result restored.
#[derive(Clone, Debug, Serialize)]
pub struct RequestReply {
    pub invocation: String,
    pub attempt: u64,
    pub reply: Value,
}

/// IFC-049: an interim answer to one dispatched request attempt, which asks the Interface
/// that sent it for input. The invocation stays in progress. The shell relays it and keeps
/// its requestState. `sign-in.v1` gives one when it relays its URL action.
#[derive(Clone, Debug, Serialize)]
pub struct InputRequired {
    pub invocation: String,
    pub attempt: u64,
    /// The one input request:
    /// {"method": "elicitation/create", "params": {"mode": "url", "message": M, "url": U}}.
    pub request: Value,
    /// The result's own `_meta`, such as IFC-049's signInLogin, or null for none.
    pub meta: Value,
    /// RFC 3339: the end of the URL action's wait (DL18), from which its requestState is refused.
    pub expires: String,
}

#[derive(Clone, Serialize)]
pub struct Transition {
    pub state: State,
    /// The writer consumes this proposal with the State it belongs to.
    #[serde(skip)]
    pub feed: feed::Batch,
    pub decisions: Vec<Decision>,
    pub records: Vec<Value>,
    pub external_intents: Vec<Value>,
    pub reply: Value,
    pub request_replies: Vec<RequestReply>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub input_required: Vec<InputRequired>,
    // Completion validation is also needed if the shell has to replay the end.
    #[serde(skip)]
    validated_reason: Option<(String, Value)>,
}

impl std::fmt::Debug for Transition {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Transition")
            .field("state", &self.state)
            .field("records", &self.records.len())
            .finish_non_exhaustive()
    }
}

impl Transition {
    /// Start a local state change with no external work or pending replies.
    pub fn empty(state: State) -> Self {
        Self {
            state,
            decisions: vec![],
            records: vec![],
            external_intents: vec![],
            reply: Value::Null,
            request_replies: vec![],
            input_required: vec![],
            feed: Default::default(),
            validated_reason: None,
        }
    }
}

fn decision(
    action: &str,
    promises: &[&str],
    choices: &[&str],
    facts: Value,
    affected: Vec<String>,
) -> Decision {
    Decision {
        action: action.into(),
        promises: promises.iter().map(|s| (*s).into()).collect(),
        implementation_choices: choices.iter().map(|s| (*s).into()).collect(),
        facts,
        affected,
        registration_diagnostics: None,
    }
}

struct Allocation<'a> {
    evidence: &'a Evidence,
    cursor: usize,
}
impl Allocation<'_> {
    fn next(&mut self, state: &mut State) -> Result<String> {
        let id = self
            .evidence
            .ids
            .get(self.cursor)
            .ok_or("exhausted ID allocations")?
            .clone();
        if !state.allocated_ids.insert(id.clone()) {
            return Err("reused ID allocation".into());
        }
        self.cursor += 1;
        Ok(id)
    }
    fn record(
        &mut self,
        state: &mut State,
        feed: &mut feed::Batch,
        context: &Context,
        event: &str,
        data: Value,
    ) -> Result<Value> {
        let mut data = data;
        if matches!(
            event,
            "invocation-dispatched"
                | "object-change"
                | "invocation-ended"
                | "request-ended"
                | "access-decision"
        ) && data["identityStatus"] != "not-established"
            && let Some(id) = data["invocation"].as_str()
            && let Some(v) = state.invocations.iter().rev().find(|v| v["id"] == id)
        {
            crate::confirmation::attach_record(&mut data, v);
        }
        self.record_from(state, feed, &context.record_source, event, data)
    }
    fn record_from(
        &mut self,
        state: &mut State,
        feed: &mut feed::Batch,
        source: &str,
        event: &str,
        data: Value,
    ) -> Result<Value> {
        let mut record = json!({"specversion":"1.0", "epoch":state.epoch()?, "id": self.next(state)?,
            "source":source, "type": event, "time":self.evidence.time, "data":data});
        if let Some(subject) = record["data"].as_object_mut().unwrap().remove("subject") {
            record["subject"] = subject;
        }
        feed::record(state, feed, &record);
        state.records.push(record.clone());
        Ok(record)
    }
}

impl Context {
    fn qualified(&self, name: &str) -> String {
        format!("{}#{name}", self.core_package)
    }
    pub fn identity_descriptor(&self, object: &Value) -> Result<Value> {
        let schema = &self
            .core_environment
            .scopes
            .values()
            .flat_map(|s| s.contracts.values())
            .find(|d| d["kind"] == "Operation" && d["metadata"]["name"] == "start-instance.v1")
            .ok_or("INST-001: missing Instance contract")?["spec"]["inputSchema"]["properties"]["identity"]
            ["properties"];
        let vars = run_variables();
        Ok(
            json!({"materializeFor":object,"environmentNames":[vars["controllerUrlVariable"],vars["identityDirVariable"]],"fileNames":schema["workload"]["required"]}),
        )
    }
    pub fn is_run_operation(&self, operation: &str) -> bool {
        operation.rsplit_once('#').is_some_and(|(address, name)| {
            address == self.core_package && name == "start-instance.v1"
        })
    }
    fn template(&self, name: &str) -> Result<&Value> {
        self.templates
            .get(name)
            .ok_or_else(|| format!("missing built-in template {name}"))
    }
}

pub fn platform_pair(labels: &Value) -> Option<String> {
    let os = labels["kubernetes.io/os"].as_str()?;
    let arch = labels["kubernetes.io/arch"].as_str()?;
    Some(format!("{os}/{arch}"))
}

pub fn object_machine_platforms(object: &Value, context: &Context) -> Result<Vec<Value>> {
    let ty = inventory::object_type(object, context)?;
    Ok(ty["spec"]["machine"]["platforms"]
        .as_array()
        .cloned()
        .unwrap_or_default())
}

pub fn platform_mismatch_message(
    item: &str,
    machine: &str,
    pair: Option<&str>,
    platforms: &[Value],
) -> String {
    let listed = platforms
        .iter()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>();
    format!(
        "{item} lists platforms {}; Machine {machine} is {}",
        listed.join(", "),
        pair.unwrap_or("none")
    )
}

pub fn selected_relative_program(object: &Value, selected: &Value) -> bool {
    let Some((_, name)) = selected["selection"]
        .as_str()
        .and_then(|q| q.rsplit_once('#'))
    else {
        return false;
    };
    let scope = selected["scope"].as_str().unwrap_or("");
    object["held"]["contexts"][scope]["relative_programs"]
        .as_array()
        .is_some_and(|names| names.iter().any(|value| value == name))
}

/// One atomic transition. Errors leave the caller's state untouched, including allocations.
pub fn step(state: &State, input: Input, context: &Context) -> Result<Transition> {
    // DL6: the borrowed entry leaves its caller's State intact on every error.
    step_owned(state.clone(), input, context)
}

/// DL2/DL6: consume the caller's State; an error consumes it as well.
pub fn step_owned(state: State, input: Input, context: &Context) -> Result<Transition> {
    step_reviewed(state, input, context, None)
}

/// Same transition for both transports. Only the daemon holding the writer
/// can supply a verifier. It is never part of serialized request inputs.
pub fn step_reviewed(
    state: State,
    input: Input,
    context: &Context,
    review: Option<confirmation::Review<'_>>,
) -> Result<Transition> {
    step_reviewed_with_source(
        state,
        input,
        context,
        review,
        &mut source::Exchange::Offline,
    )
}

/// The shell commits the decision before exposing its continuation.
pub fn step_with_source(
    state: State,
    input: Input,
    context: &Context,
    exchange: &mut source::Exchange,
) -> Result<Transition> {
    step_reviewed_with_source(state, input, context, None, exchange)
}

/// Only verified archive contents can contribute terms to a signed install.
pub fn step_reviewed_with_source(
    mut state: State,
    input: Input,
    context: &Context,
    review: Option<confirmation::Review<'_>>,
    exchange: &mut source::Exchange,
) -> Result<Transition> {
    instances::validate(&state)?;
    let input = source::resume(input, exchange)?;
    let request = reply_context(&input);
    // Internal transitions also observe controller time, even without a client reply.
    let observed = match &input {
        Input::RestartResource { evidence, .. }
        | Input::RoleProviderStop { evidence, .. }
        | Input::RoleRefusedEpoch { evidence, .. } => Some(&evidence.time),
        _ => request.as_ref().map(|(time, _)| time),
    };
    if let Some(time) = observed {
        assignment::observe(&mut state, time);
    }
    let completion = completion_caller(&state, &input);
    let mut transition = step_body(state, input, context, review, exchange)?;
    transition.state.resource_data.clear();
    #[cfg(feature = "test-hooks")]
    {
        transition.state.test_confirmed_interface_retirement = None;
    }
    // MCH-036: stamp all six Executor instructions before the Shell commits.
    // A waiting provider call already has its original epoch.
    if !transition.external_intents.is_empty() {
        let epoch = transition.state.epoch()?;
        for intent in &mut transition.external_intents {
            intent
                .as_object_mut()
                .ok_or("invalid machine instruction (MCH-036)")?
                .entry("epoch")
                .or_insert(json!(epoch));
        }
    }
    if let Some((time, caller)) = request {
        let caller_for_attempt = |stored: &RequestReply| {
            completion
                .as_ref()
                .filter(|(id, attempt, _)| stored.invocation == *id && stored.attempt == *attempt)
                .map(|(_, _, caller)| caller.as_str())
        };
        // A filter refusal has no invocation in the primary reply. Its matching
        // waiting reply still identifies the attempt that produced it.
        let primary_caller = transition.request_replies.iter().find_map(|stored| {
            caller_for_attempt(stored).filter(|_| stored.reply == transition.reply)
        });
        mark_unanswered(
            &transition.state,
            &mut transition.reply,
            None,
            primary_caller.or(caller.as_deref()),
            None,
            &time,
            context,
        )?;
        for stored in &mut transition.request_replies {
            let completed_caller = caller_for_attempt(stored);
            mark_unanswered(
                &transition.state,
                &mut stored.reply,
                Some(&stored.invocation),
                None,
                completed_caller,
                &time,
                context,
            )?;
        }
    }
    explain::first_text(&mut transition.reply, context);
    for stored in &mut transition.request_replies {
        explain::first_text(&mut stored.reply, context);
    }
    instances::connectivity(&mut transition);
    instances::check_history(&transition.state).map_err(|e|format!("INST-012: this transition would break the Instance history ({e}). Nothing was committed."))?;
    Ok(transition)
}

fn completion_caller(state: &State, input: &Input) -> Option<(String, u64, String)> {
    let Input::Complete {
        invocation,
        attempt,
        completion: requests::Completion::Result { .. },
        ..
    } = input
    else {
        return None;
    };
    let entry = state
        .invocations
        .iter()
        .find(|entry| entry["id"] == invocation.as_str() && entry["attempt"] == *attempt)?;
    let holder = pending::own_interface(state, &entry["caller"], &entry["sender"])?;
    Some((invocation.clone(), *attempt, holder["id"].as_str()?.into()))
}

fn reply_context(input: &Input) -> Option<(String, Option<String>)> {
    let (evidence, caller) = match input {
        Input::Invoke {
            evidence, request, ..
        } => {
            let caller = match &request.identity {
                access::Identity::Object { id, .. } if request.serving.is_none() => Some(id),
                _ => None,
            };
            (evidence, caller)
        }
        Input::RegisterProject {
            evidence, request, ..
        }
        | Input::Submit {
            evidence, request, ..
        }
        | Input::Request {
            evidence, request, ..
        } => (
            evidence,
            (request.caller == request.sender).then_some(&request.caller),
        ),
        Input::Access { evidence, .. }
        | Input::Complete { evidence, .. }
        | Input::Respond { evidence, .. }
        | Input::Cancel { evidence, .. }
        | Input::SetupReport { evidence, .. }
        | Input::Stop { evidence, .. }
        | Input::Recover { evidence }
        | Input::SignInWaitEnded { evidence, .. }
        | Input::GuardAskDeadline { evidence, .. }
        | Input::InstanceTeardown { evidence, .. }
        | Input::InstanceObserved { evidence, .. }
        | Input::ControllerBoot { evidence }
        | Input::FirstStart { evidence, .. } => (evidence, None),
        _ => return None,
    };
    Some((evidence.time.clone(), caller.cloned()))
}

fn mark_unanswered(
    state: &State,
    reply: &mut Value,
    invocation: Option<&str>,
    caller: Option<&str>,
    completed_caller: Option<&str>,
    time: &str,
    context: &Context,
) -> Result<()> {
    if reply.get("isError").is_none() {
        return Ok(());
    }
    let invocation = invocation
        .or_else(|| reply["_meta"][format!("{}invocation", context.meta_prefix)].as_str());
    let entry = invocation.and_then(|id| state.invocations.iter().find(|entry| entry["id"] == id));
    let holder = if let Some(entry) = entry {
        pending::own_interface(state, &entry["caller"], &entry["sender"])
    } else {
        let fallback = if invocation.is_some() {
            completed_caller
        } else {
            caller
        };
        fallback.and_then(|id| {
            let id = json!(id);
            pending::own_interface(state, &id, &id)
        })
    };
    if let Some(holder) = holder {
        let count = pending::raised_views(holder, state, time, context)?.len();
        if count != 0 {
            reply["_meta"][format!("{}unanswered", context.meta_prefix)] = json!(count);
        }
    }
    Ok(())
}

fn step_body(
    state: State,
    input: Input,
    context: &Context,
    review: Option<confirmation::Review<'_>>,
    exchange: &mut source::Exchange,
) -> Result<Transition> {
    let stop_evidence = state.stop.and_then(|_| stop::evidence(&input).cloned());
    // DL2: vectors and the shell execute this same transition body.
    let mut transition = Transition::empty(state);
    if let Some(clock) = match &input {
        Input::FirstStart { evidence, .. } => Some(evidence),
        _ => stop::evidence(&input),
    } {
        admission::expire_with_feed(&mut transition.state, &mut transition.feed, &clock.time);
    }
    if stop::reject_input(&mut transition, &input, context)? {
        return Ok(transition);
    }
    if let Some(evidence) = stop::evidence(&input) {
        proposals::expire(&mut transition, &evidence.time, context)?;
    }
    match input {
        Input::ExportRecords { unreadable } => records::export(&mut transition, &unreadable)?,
        Input::Invoke {
            evidence,
            request,
            key,
            archive,
        } => {
            if archive.is_some()
                || review.is_some()
                || !matches!(exchange, source::Exchange::Offline)
            {
                requests::invoke_archive(
                    &mut transition,
                    &evidence,
                    &request,
                    key,
                    archive,
                    context,
                    review,
                    exchange,
                )?;
            } else {
                requests::invoke(&mut transition, &evidence, &request, key, context)?;
            }
        }
        Input::Complete {
            evidence,
            invocation,
            attempt,
            completion,
        } => requests::complete(
            &mut transition,
            &evidence,
            &invocation,
            attempt,
            completion,
            context,
        )?,
        Input::Respond {
            evidence,
            invocation,
            attempt,
            identity,
            responses,
            ..
        } => requests::respond(
            &mut transition,
            &evidence,
            &invocation,
            attempt,
            &identity,
            &responses,
            context,
        )?,
        Input::GuardAskDeadline {
            evidence,
            invocation,
            attempt,
        } => guard_ask::deadline(&mut transition, &evidence, &invocation, attempt, context)?,
        Input::SignInWaitEnded {
            evidence,
            invocation,
            attempt,
        } => crate::sign_in::sign_in_wait_ended(
            &mut transition,
            &evidence,
            &invocation,
            attempt,
            context,
        )?,
        Input::Cancel {
            evidence,
            invocation,
            confirmation,
        } => requests::cancel(
            &mut transition,
            &evidence,
            &invocation,
            confirmation,
            context,
        )?,
        Input::SetupReport {
            evidence,
            invocation,
            report,
        } => {
            lifecycle::report(&mut transition, &evidence, &invocation, report, context)?;
        }
        Input::Stop {
            evidence,
            means,
            grace_ended,
        } => stop::ask(&mut transition, &evidence, means, grace_ended, context)?,
        Input::ControllerBoot { evidence } => {
            instances::boot(
                &mut transition,
                &mut Allocation {
                    evidence: &evidence,
                    cursor: 0,
                },
                context,
            )?;
        }
        Input::InstanceObserved {
            evidence,
            key,
            observation,
            runtime_identity,
        } => {
            use instances::{Cause, Observation, ObservationResult};
            if let Observation::Ended { end } = &observation
                && !matches!(
                    end.end_cause,
                    Cause::Exited
                        | Cause::OutOfMemory
                        | Cause::MachineStopped
                        | Cause::LeaseEnded
                        | Cause::Expired
                        | Cause::ProxyExited
                )
            {
                return Err("INST-014: the machine role cannot establish this end cause. Only the controller can decide it.".into());
            }
            let a = &mut Allocation {
                evidence: &evidence,
                cursor: 0,
            };
            let accepted = if matches!(
                observation,
                Observation::Gone {
                    evidence: instances::Loss::RuntimeChanged
                }
            ) {
                instances::runtime_changed(
                    &mut transition,
                    a,
                    context,
                    &key,
                    runtime_identity.as_deref(),
                )?
            } else {
                instances::observe(&mut transition, a, context, &key, observation)?
                    == ObservationResult::Applied
            };
            transition.reply = json!({"accepted":accepted});
        }
        Input::RestartResource { evidence, object } => {
            secrets::recover_resource(&mut transition, &evidence, context, &json!(object))?
        }
        Input::Recover { evidence } => requests::recover(&mut transition, &evidence, context)?,
        Input::InstanceHome { key } => {
            instances::retain_home(&mut transition.state, &key)?;
            transition.reply = json!({"accepted":true});
        }
        Input::InstanceTeardown {
            evidence,
            key,
            group_absent,
        } => {
            let accepted = instances::teardown(
                &mut transition,
                &mut Allocation {
                    evidence: &evidence,
                    cursor: 0,
                },
                context,
                &key,
                group_absent,
            )?;
            transition.reply = json!({"accepted":accepted});
        }
        Input::ExpireOutputs { invocation } => requests::expire(&mut transition, &invocation)?,
        Input::Access { evidence, request } => {
            access::decide(&mut transition, &evidence, &request, context)?
        }
        Input::ListTools { identity } => access::list(&mut transition, &identity, context)?,
        Input::InstallArchive {
            archive,
            snapshots,
            builtin,
        } => {
            archives::install(
                &mut transition,
                archive,
                archives::InstallSource::Direct(snapshots),
                builtin,
                context,
            )?;
        }
        Input::RegisterProject {
            snapshots,
            builtin,
            project,
            evidence,
            request,
        } => {
            let mut documents = project.documents.clone();
            documents.sort_by_key(registration::document_order);
            let arguments = json!({"documents":documents,"manifest":project.manifest});
            let entries = packages::catalog_entries(&transition.state, snapshots);
            registration::register(
                &mut transition,
                entries,
                builtin,
                project,
                &evidence,
                &request,
                context,
            )?;
            records::registration_boundary(
                &mut transition,
                &evidence,
                &request,
                arguments,
                context,
            )?;
        }
        Input::ResolveProject {
            snapshots,
            builtin,
            project,
        } => {
            let snapshots = packages::catalog_entries(&transition.state, snapshots);
            let mut resolution =
                packages::Catalog::new(builtin.clone(), snapshots.clone(), &context.core_package)?
                    .with_installed_packages(&transition.state.installed_packages)
                    .resolve(&project)?;
            registration::check_machine_documents(
                &transition.state,
                &builtin,
                &snapshots,
                &project,
                &mut resolution,
                context,
            )?;
            transition.reply = resolution.reply;
            transition.decisions = resolution.decisions;
        }
        Input::ToolDefinition {
            consumer,
            conduit,
            operation,
        } => {
            let (reply, d) = schemas::publish(
                &access::PublicationView::new(&transition.state, context),
                &consumer,
                &conduit,
                &operation,
                context,
            )?;
            transition.reply = reply;
            transition.decisions.push(d);
        }
        Input::CheckAuthored {
            environment,
            scope,
            documents,
        } => {
            let diagnostics =
                environment.check_documents(&scope, &documents, &context.core_package)?;
            transition.reply =
                json!({"accepted": diagnostics.is_empty(), "diagnostics": diagnostics});
            transition.decisions.push(decision(
                "check-authored-schemas",
                &[
                    "IFC-033", "SCH-009", "SCH-019", "SCH-016", "SCH-015", "SUB-005", "SUB-011",
                ],
                &[],
                json!({"scope":scope}),
                vec![],
            ));
        }
        Input::EvaluateSchema {
            environment,
            scope,
            schema,
            value,
            mode,
        } => {
            environment.check_profile(&scope, &schema, &context.core_package)?;
            let filled = match mode.as_str() {
                "supplied" | "operation-inputs" => environment.fill(
                    &scope,
                    &schema,
                    &value,
                    mode == "operation-inputs",
                    &context.core_package,
                )?,
                "output" => value,
                _ => return Err("unsupported schema evaluation mode".into()),
            };
            let valid = environment.valid(&scope, &schema, &filled, &context.core_package)?;
            transition.reply = json!({"valid":valid,"value":filled});
            transition.decisions.push(decision(
                "evaluate-authored-schema",
                &["SCH-001", "SCH-009", "SCH-015", "SCH-016"],
                &[],
                json!({"scope":scope,"mode":mode}),
                vec![],
            ));
        }
        Input::RoleProviderStop {
            evidence,
            instance,
            reason,
            outputs,
            subject,
            target,
            outcome,
            extension_rejected,
        } => {
            let op = context.qualified("stop-instance.v1");
            let mut facts = json!({"subject":subject,"target":target,"operation":op});
            lifecycle::record_extension_rejection(
                &mut transition,
                &mut facts,
                outcome.as_deref(),
                extension_rejected,
            )?;
            let key = instances::by_id(&transition.state, &json!(instance))
                .filter(|row| row.key.provider == target && row.key.object == subject)
                .ok_or("INST-008: no original Instance for provider stop")?
                .key
                .clone();
            facts["instance"] = json!(key.instance);
            facts["machine"] = json!(key.machine);
            facts["attempt"] = json!(key.placement);
            if let Some(reason) = reason {
                facts["reason"] = json!(reason);
            }
            if let Some(outcome) = outcome {
                if !matches!(outcome.as_str(), "succeeded" | "failed" | "unknown") {
                    return Err("Invalid provider stop outcome (IFC-055).".into());
                }
                instances::append(
                    &mut transition,
                    &key,
                    instances::Event::Receipt {
                        operation: instances::Operation::Stop,
                        outcome: outcome.clone(),
                    },
                )?;
                let outputs = outputs.unwrap_or_else(|| json!({}));
                let current = key.epoch == transition.state.epoch()?
                    && key.runtime.is_some()
                    && key.runtime.as_deref()
                        == machines::admitted_runtime(&transition.state, &key.machine);
                // A previous role's receipt is still recorded. Its expired binding
                // cannot create or settle a stop in the current epoch.
                if current {
                    let reply = instances::StopReply::provider(&key, current, &outcome, &outputs);
                    instances::append(
                        &mut transition,
                        &key,
                        instances::Event::RoleStopReply { reply },
                    )?;
                }
                facts["phase"] = json!("ended");
                facts["outcome"] = json!(outcome);
                facts["outputs"] = outputs;
            } else {
                instances::append(
                    &mut transition,
                    &key,
                    instances::Event::Claim {
                        operation: instances::Operation::Stop,
                    },
                )?;
                facts["phase"] = json!("made");
                facts["arguments"] =
                    json!({"object":subject,"instance":key.instance,"machine":key.machine});
            }
            requests::record(
                &mut transition,
                &mut Allocation {
                    evidence: &evidence,
                    cursor: 0,
                },
                context,
                "provider-call",
                facts,
            )?;
        }
        Input::RoleRefusedEpoch {
            evidence,
            kind,
            received,
            highest,
        } => {
            if !matches!(kind.as_str(), "instruction" | "lease") || received >= highest {
                return Err("invalid lower epoch report (MCH-036)".into());
            }
            let facts = json!({"kind":kind,"received":received,"highest":highest});
            transition.decisions.push(decision(
                "refuse-lower-epoch",
                &["MCH-036"],
                &[],
                facts.clone(),
                vec![],
            ));
            let mut a = Allocation {
                evidence: &evidence,
                cursor: 0,
            };
            transition.records.push(a.record(
                &mut transition.state,
                &mut transition.feed,
                context,
                "refuse-lower-epoch",
                facts,
            )?);
        }
        Input::FirstStart {
            epoch,
            evidence,
            machine,
            trust_domain,
        } => first_start(
            &mut transition,
            &evidence,
            machine,
            &trust_domain,
            epoch,
            context,
        )?,
        Input::Submit {
            evidence,
            request,
            documents,
        } => {
            let management_authority = authorized_path(&transition.state, &request, context)?;
            let management = transition
                .state
                .objects
                .iter()
                .find(|o| o["from"] == context.qualified("management"))
                .ok_or("management is absent")?;
            if request.operation != context.qualified("register.v1")
                || documents.is_empty()
                || management["id"] != request.target
            {
                return Err("unsupported submission".into());
            }
            // ACC-033 row 1 requires a second open Conduit for each existing,
            // non-retired owning Pool. Check it before protected-template diagnostics.
            let mut pool_authority = true;
            for document in &documents {
                if document["kind"] != "Resource" {
                    continue;
                }
                let owner = document["owner"]
                    .as_str()
                    .ok_or("unsupported submission owner reference")?;
                let pool = transition
                    .state
                    .objects
                    .iter()
                    .find(|o| o["kind"] == "Pool" && (o["name"] == owner || o["id"] == owner))
                    .ok_or("unsupported submission owner")?;
                if pool["state"] != "retired" {
                    pool_authority &= transition
                        .state
                        .objects
                        .iter()
                        .any(|o| permits(o, &request.sender, &pool["id"], &request.operation));
                }
            }
            if !management_authority || !pool_authority {
                transition.decisions.push(decision(
                    "refuse-unauthorized-registration",
                    &[
                        if management_authority {
                            "ACC-033"
                        } else {
                            "ACC-001"
                        },
                        "OPS-023",
                    ],
                    &[],
                    json!({"request":request}),
                    vec![],
                ));
                let rule = if management_authority {
                    "ACC-033"
                } else {
                    "ACC-001"
                };
                let route = explain::ids(&request, json!({"documents":documents}));
                end_request(
                    &mut transition,
                    &evidence,
                    &route,
                    None,
                    "refused",
                    rule,
                    context,
                )?;
                let diagnostic =
                    explain::diagnostic(&transition.state, &route, context, "refused", rule)?;
                transition.reply = json!({"reason":"refused","diagnostics":[diagnostic]});
                return Ok(transition);
            }
            let protected = PROTECTED_TEMPLATES;
            let mut diagnostics = vec![];
            for (index, document) in documents.iter().enumerate() {
                let from = document
                    .get("from")
                    .and_then(Value::as_str)
                    .ok_or("unsupported submission document")?;
                if !protected.iter().any(|name| from == context.qualified(name)) {
                    return Err("unsupported submission: not a protected core template".into());
                }
                diagnostics.push(json!({"ruleId":"FST-006", "level":"error",
                    "properties":{"document":index+1},
                    "locations":[{"logicalLocations":[{"fullyQualifiedName":"/from"}]}],
                    "message":{"text":format!("protected core template {from}")}}));
            }
            transition.decisions.push(decision(
                "reject-protected-instantiation",
                &["FST-006", "NAM-020", "SUB-003", "ACC-033", "OPS-023"],
                &[],
                json!({"documents":documents,"request":request}),
                vec![],
            ));
            end_request(
                &mut transition,
                &evidence,
                &explain::ids(&request, json!({})),
                None,
                "invalid",
                "FST-006",
                context,
            )?;
            transition.reply = json!({"reason":"invalid", "diagnostics":diagnostics});
        }
        Input::Request {
            evidence,
            request,
            object,
        } => {
            // ACC-056: missing permission decides before object protection.
            if !authorized_path(&transition.state, &request, context)? {
                transition.decisions.push(decision(
                    "refuse-unauthorized-request",
                    &["ACC-001", "OPS-023"],
                    &[],
                    json!({"request":request}),
                    vec![],
                ));
                let route = explain::ids(&request, json!({"object":object}));
                end_request(
                    &mut transition,
                    &evidence,
                    &route,
                    None,
                    "refused",
                    "ACC-001",
                    context,
                )?;
                let diagnostic =
                    explain::diagnostic(&transition.state, &route, context, "refused", "ACC-001")?;
                transition.reply = json!({"reason":"refused","diagnostics":[diagnostic]});
                return Ok(transition);
            }
            let named = transition
                .state
                .objects
                .iter()
                .find(|o| o["id"] == object)
                .ok_or("unsupported named object")?;
            let protected = named["first_start"] == true;
            let refuse = protected
                && (["retire.v1", "unregister.v1"]
                    .iter()
                    .any(|op| request.operation == context.qualified(op))
                    || named["kind"] == "Machine"
                        && request.operation == context.qualified("declare-lost.v1"));
            if !refuse {
                return Err("unsupported lifecycle request".into());
            }
            transition.decisions.push(decision(
                "protect-first-start-object",
                &["LIF-034", "ACC-033", "OPS-023"],
                &[],
                json!({"request":request, "object":object, "first_start":protected}),
                vec![object.clone()],
            ));
            let route = explain::ids(&request, json!({"object":object}));
            end_request(
                &mut transition,
                &evidence,
                &route,
                Some(&object),
                "refused",
                "LIF-034",
                context,
            )?;
            let diagnostic =
                explain::diagnostic(&transition.state, &route, context, "refused", "LIF-034")?;
            transition.reply = json!({"reason":"refused","diagnostics":[diagnostic]});
        }
    }
    if let Some(evidence) = stop_evidence {
        stop::after(&mut transition, &evidence, context)?;
    }
    Ok(transition)
}

pub fn valid_machine_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 63
        && name.as_bytes()[0].is_ascii_lowercase()
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

pub fn valid_machine_lease(lease: &str) -> bool {
    let Some((last, digits)) = lease.as_bytes().split_last() else {
        return false;
    };
    b"smh".contains(last)
        && !digits.is_empty()
        && matches!(digits[0], b'1'..=b'9')
        && digits.iter().all(u8::is_ascii_digit)
}

/// Declared first-start facts come only from the supplied report, never the ambient host.
pub fn first_start_machine_declaration(
    machine: &Machine,
    context: &Context,
) -> Result<(String, String, String)> {
    let name = machine.name.as_deref().unwrap_or("local");
    if !valid_machine_name(name) {
        return Err(format!(
            "machine.name {name:?} is not a name (OBJ-001); nothing changed"
        ));
    }
    if ["management", "access", "core"].contains(&name) {
        return Err(format!(
            "machine.name {name}: management, access and core are root's local names (IFC-014); nothing changed"
        ));
    }
    let accepted = context.qualified("computer.v1");
    if machine
        .machine_type
        .as_ref()
        .is_some_and(|ty| ty != &accepted)
    {
        return Err(format!(
            "machine.type {}: only {accepted} is accepted (D-33); nothing changed",
            machine.machine_type.as_ref().unwrap()
        ));
    }
    let pair = format!(
        "{}/{}",
        machine
            .labels
            .get("kubernetes.io/os")
            .map_or("", String::as_str),
        machine
            .labels
            .get("kubernetes.io/arch")
            .map_or("", String::as_str)
    );
    if machine.platform.as_ref().is_some_and(|p| p != &pair) {
        return Err(format!(
            "machine.platform {} differs from report platform {pair} (OBJ-029); nothing changed",
            machine.platform.as_ref().unwrap()
        ));
    }
    let platforms = context
        .core_environment
        .scopes
        .get("core")
        .and_then(|scope| scope.contracts.get("computer.v1"))
        .and_then(|ty| ty["spec"]["platforms"].as_array())
        .ok_or("the core Type computer.v1 lacks its platform list (CTR-019); nothing changed")?;
    if !platforms.iter().any(|platform| platform == &pair) {
        let listed = platforms
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(", ");
        return Err(format!(
            "machine.platform {pair}: computer.v1 lists {listed} (OBJ-029); nothing changed"
        ));
    }
    let lease = machine.lease.as_deref().unwrap_or("5m");
    if !valid_machine_lease(lease) {
        return Err(format!(
            "machine.lease {lease:?}: expected a positive whole number followed by s, m or h (OBJ-029); nothing changed"
        ));
    }
    Ok((name.into(), pair, lease.into()))
}

fn report_hostname(machine: &Machine) -> Result<String> {
    let hostname = machine.hostname.trim().to_lowercase();
    if !["reachable", "unreachable"].contains(&machine.state.as_str())
        || hostname.is_empty()
        || hostname.len() > 63
        || machine.labels.get("kubernetes.io/hostname") != Some(&hostname)
        || !["kubernetes.io/os", "kubernetes.io/arch"]
            .iter()
            .all(|k| machine.labels.get(*k).is_some_and(|v| !v.is_empty()))
    {
        return Err("invalid first-start machine evidence (MCH-021)".into());
    }
    Ok(hostname)
}

const PROTECTED_TEMPLATES: [&str; 5] = ["core", "management", "access", "store", "root"];

fn first_start(
    t: &mut Transition,
    evidence: &Evidence,
    machine: Machine,
    trust_domain: &str,
    epoch: u64,
    context: &Context,
) -> Result<()> {
    // FST-007: the embedding supplies randomness; the pure core validates the namespace.
    if !valid_trust_domain(trust_domain) {
        return Err("malformed trustDomain (FST-007)".into());
    }
    if epoch != first_epoch() || (t.state.started && t.state.epoch()? != epoch) {
        return Err("first-start cannot change the initial epoch of 1 (FST-007)".into());
    }
    if t.state.started {
        if t.state
            .objects
            .iter()
            .find(|o| o["from"] == context.qualified("core"))
            .is_none_or(|o| o["status"]["trustDomain"] != trust_domain)
        {
            return Err("trustDomain never changes (FST-007)".into());
        }
        let hostname = report_hostname(&machine)?;
        machines::refresh_controller(
            &mut t.state,
            &mut t.feed,
            &machine,
            &hostname,
            &evidence.time,
        )?;
        t.decisions.push(decision(
            "keep-first-start-identities",
            &["FST-001", "FST-005", "FST-007", "MCH-021"],
            &["DL5", "DL6"],
            json!({"started":true}),
            t.state
                .objects
                .iter()
                .filter_map(|o| o["id"].as_str().map(str::to_owned))
                .collect(),
        ));
        t.reply = json!({"started":false});
        return Ok(());
    }
    if !t.state.objects.is_empty() {
        return Err("first start requires an empty object store (DL6)".into());
    }
    let hostname = report_hostname(&machine)?;
    let (machine_name, platform, lease) = first_start_machine_declaration(&machine, context)?;
    if evidence.revisions.len() != 10
        || evidence.revisions.iter().any(String::is_empty)
        || evidence.suffixes.len() != 4
        || evidence.suffixes.iter().any(|s| {
            s.len() != 5
                || !s
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
    {
        return Err("first start needs ten revisions and four five-character suffixes".into());
    }
    let mut allocations = Allocation {
        evidence,
        cursor: 0,
    };
    let mut ids = (0..8)
        .map(|_| allocations.next(&mut t.state))
        .collect::<Result<Vec<_>>>()?;
    let templates = [
        "core",
        "computer",
        "management",
        "access",
        "root",
        "root-management",
        "root-access",
        "root-pool",
    ];
    let names = [
        "core".into(),
        machine_name.clone(),
        "management".into(),
        "access".into(),
        "root".into(),
        format!("root-management-{}", evidence.suffixes[0]),
        format!("root-access-{}", evidence.suffixes[1]),
        format!("root-pool-{}", evidence.suffixes[2]),
    ];
    for (i, template_name) in templates.iter().enumerate() {
        let template = context.template(template_name)?;
        let mut object = json!({"id":ids[i], "revision":evidence.revisions[i], "kind":template["kind"],
            "name":names[i], "from":context.qualified(template_name), "state":"ready", "config":{}, "first_start":i < 5});
        if let Some(ty) = template["spec"].get("type") {
            object["type"] = ty.clone();
        }
        let mut promises = vec![
            "FST-001", "FST-002", "FST-003", "FST-005", "NAM-020", "REV-001",
        ];
        if [2, 3].contains(&i) {
            object["owner"] = json!(ids[0]);
        }
        if i == 1 {
            object["platform"] = json!(platform);
            t.state.machine_reports.insert(
                ids[i].clone(),
                machines::Report::first_start(&object, &machine, &hostname, &evidence.time)?,
            );
            feed::machine(
                &t.state,
                &mut t.feed,
                &ids[i],
                &context.record_source,
                &evidence.time,
            );
            object["lease"] = json!(lease);
            object["exclusive"] = json!(false);
            promises.extend(["MCH-023", "MCH-021", "MCH-018", "OBJ-029"]);
        }
        if i == 0 {
            object["status"] = json!({"trustDomain":trust_domain,"epoch":epoch});
            promises.push("FST-007");
        }
        if i >= 5 {
            let local_name = ["management", "access", "core"][i - 5];
            let declaration = &context.template("root")?["spec"]["conduits"][local_name];
            if declaration["from"] != context.qualified(template_name) {
                return Err("invalid built-in root declaration".into());
            }
            object["consumer"] = json!(ids[4]);
            object["target"] = json!(ids[if i == 7 { 0 } else { i - 3 }]);
            object["local_name"] = json!(local_name);
            grants::install(&mut object, &template["spec"])?;
            object["open"] = json!(true);
            object["provenance"] = json!({"cause":"first-start"});
            promises.extend([
                "CON-002",
                "OBJ-003",
                "ACC-044",
                "ACC-024",
                if i == 5 {
                    "ACC-032"
                } else if i == 6 {
                    "ACC-022"
                } else {
                    "FLEET-005"
                },
            ]);
        }
        t.decisions.push(decision("make-ready-first-start-object", &promises, if i >= 5 { &["DL6", "DL15"] } else { &["DL6"] },
            json!({"template":context.qualified(template_name), "machine":if i == 1 { json!(&machine) } else { Value::Null }}), vec![ids[i].clone()]));
        t.state.objects.push(object);
        for (action, previous, state) in [
            ("registered", Value::Null, "registered"),
            ("lifecycle-changed", json!("registered"), "ready"),
        ] {
            let mut data = json!({"target":ids[i],"cause":"first-start","action":action,"previous":previous,"state":state});
            if i == 1 && action == "lifecycle-changed" {
                data["check"] = json!("first-start");
            }
            let record =
                allocations.record(&mut t.state, &mut t.feed, context, "object-change", data)?;
            t.records.push(record);
        }
    }
    // Preserve IDs 1..24: allocate root's Machine default only after all eight originals' records.
    let template = context.template("root-machine")?;
    let id = allocations.next(&mut t.state)?;
    let mut path = json!({"id":id,"revision":evidence.revisions[8],"kind":"Conduit",
        "name":format!("root-machine-{}", evidence.suffixes[3]),"from":context.qualified("root-machine"),
        "state":"ready","first_start":false,"config":{},"consumer":ids[4],"target":ids[1],"local_name":machine_name,
        "open":true,"provenance":{"cause":"default"}});
    grants::install(&mut path, &template["spec"])?;
    t.state.objects.push(path);
    for (action, previous, state) in [
        ("registered", Value::Null, "registered"),
        ("lifecycle-changed", json!("registered"), "ready"),
    ] {
        t.records.push(allocations.record(&mut t.state, &mut t.feed, context, "object-change",
            json!({"target":id,"cause":"default","action":action,"previous":previous,"state":state}))?);
    }
    t.decisions.push(decision(
        "open-root-default",
        &["FST-002", "FST-003", "CON-036", "OBJ-003", "CON-002"],
        &["DL15"],
        json!({"target":ids[1]}),
        vec![id.clone()],
    ));
    ids.push(id);

    // Keep draws 1..27 stable, including both records of the Machine default.
    let store = allocations.next(&mut t.state)?;
    let template = context.template("store")?;
    t.state.objects.push(json!({"id":store,"revision":evidence.revisions[9],
        "kind":template["kind"],"name":"store","from":context.qualified("store"),
        "type":template["spec"]["type"],"config":{},"owner":ids[0],"state":"ready","first_start":true}));
    for (action, previous, state) in [
        ("registered", Value::Null, "registered"),
        ("lifecycle-changed", json!("registered"), "ready"),
    ] {
        t.records.push(allocations.record(&mut t.state, &mut t.feed, context, "object-change",
            json!({"target":store,"cause":"first-start","action":action,"previous":previous,"state":state}))?);
    }
    t.decisions.push(decision(
        "make-ready-first-start-object",
        &[
            "FST-001", "FST-002", "FST-003", "FST-005", "NAM-020", "REV-001",
        ],
        &["DL6"],
        json!({"template":context.qualified("store"),"machine":null}),
        vec![store.clone()],
    ));
    ids.push(store);
    t.decisions.push(decision(
        "keep-first-start-records",
        &["REC-001", "REC-002", "REC-003", "REC-005"],
        &["DL8"],
        json!({"cause":"first-start", "source":context.record_source}),
        ids,
    ));
    t.state.started = true;
    t.reply = json!({"started":true});
    Ok(())
}

/// FST-007's SPIFFE trust-domain alphabet and length.
pub fn valid_trust_domain(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 255
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b".-_".contains(&b))
}

fn permits(conduit: &Value, sender: &str, target: &Value, operation: &str) -> bool {
    conduit["kind"] == "Conduit"
        && access::id(&conduit["consumer"]) == &json!(sender)
        && access::id(&conduit["target"]) == target
        && conduit["open"] == true
        && conduit["state"] == "ready"
        && grants::includes(conduit, operation)
}

/// Internal established path for the registration boundary. Tool calls use access::decide.
fn authorized_path(state: &State, request: &Request, _context: &Context) -> Result<bool> {
    let Some(sender) = state
        .objects
        .iter()
        .find(|o| o["id"] == request.sender && o.get("spec").is_none())
    else {
        return Ok(false);
    };
    if request.sender != request.caller
        || sender["kind"] != "Agent" && sender["kind"] != "Interface"
    {
        return Ok(false);
    }
    Ok(state.objects.iter().any(|p| {
        p["id"] == request.conduit
            && permits(
                p,
                &request.sender,
                &json!(request.target),
                &request.operation,
            )
    }))
}

fn end_request(
    t: &mut Transition,
    evidence: &Evidence,
    route: &Value,
    object: Option<&str>,
    reason: &str,
    rule: &str,
    context: &Context,
) -> Result<()> {
    let refusal_tier = (reason == "refused")
        .then(|| explain::tier(&t.state, route, context))
        .transpose()?;
    let mut allocation = Allocation {
        evidence,
        cursor: 0,
    };
    for event in ["access-decision", "request-ended"] {
        let mut data = json!({"caller":route["caller"],
            "consumer":route["consumer"], "conduit":route["conduit"], "target":route["target"],
            "operation":route["operation"], "reason":reason, "ruleId":rule, "dispatched":false});
        if let Some(client) = route.get("client").filter(|client| !client.is_null()) {
            data["client"] = client.clone();
        }
        if let Some(restriction) = route.get("restriction") {
            data["restriction"] = restriction.clone();
        }
        if let Some(tier) = refusal_tier {
            data["refusalTier"] = json!(tier);
        }
        if let Some(object) = object {
            data["object"] = json!(object);
        }
        let record = allocation.record(&mut t.state, &mut t.feed, context, event, data)?;
        t.records.push(record);
    }
    placement::missing(t, &mut allocation, context, route)?;
    t.decisions.push(decision(
        "record-undispatched-request",
        &["REC-001", "REC-002", "REC-003", "OPS-005"],
        &["DL8"],
        json!({"reason":reason}),
        vec![
            route["target"]
                .as_str()
                .ok_or("missing request target")?
                .into(),
        ],
    ));
    Ok(())
}

#[cfg(test)]
mod machine_tests;
#[cfg(test)]
mod store_tests;
