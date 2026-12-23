//! The kit's MCP server and its stop debt. The invariants:
//! - Only the backend proves absence, one (provider, Machine, object, Instance) tuple at a time:
//!   `stop` Ok, `StartFailed` with `Cleanup::Absent`, or `presence`. An error never proves it.
//! - The kit proves absence by construction only where launch was never entered: a refusal
//!   before the intent write, a staging error, an admission refusal or a cancel before launch.
//! - Only the kit writes the ledger and its memory. Only an absent result clears a debt or skips
//!   a stop. The global inventory is read only at startup, for orphans and completeness.
//! - One `reconcile` decides for every caller (stop, both drains, shutdown, a failed start and
//!   the lifetime task) under the slot's operation lock. An end held in memory stands until a
//!   newer durable owed row contradicts it; that tuple's own `presence` then settles it.
//! - Uncertainty belongs to one tuple. A drain fails only when the ledger cannot be read;
//!   shutdown fails when a tuple stays unresolved or the ledger cannot be used. A durable owed
//!   row, not the drain's result, blocks other starts on its Machine (INST-005).
use crate::{backend::*, channel::Observed, names, schemas};
use rmcp::{ErrorData, RoleServer, ServerHandler, ServiceExt, model::*, service::RequestContext};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::{Mutex as AsyncMutex, RwLock};
use tokio_util::sync::CancellationToken;

#[derive(Clone, Copy)]
pub struct Options {
    pub max_lifetime: Duration,
    pub drain_interval: Duration,
}
struct Flight {
    epochs: BTreeMap<Target, u64>,
    active: Option<Target>,
    serial: u64,
    cancel: CancellationToken,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum End {
    SavePending,
    Committed,
}

struct Slot {
    operation: AsyncMutex<()>,
    // A proof is final even if the store becomes unreadable during shutdown.
    ended: Mutex<BTreeMap<Target, End>>,
    observed: Mutex<BTreeMap<Target, String>>,
    terminal: Mutex<BTreeMap<Target, Observation>>,
    flight: Mutex<Flight>,
    gate: AsyncMutex<Option<Arc<dyn GateHandle>>>,
    // Cleanup must not depend on a readable ledger. Keep only nonsensitive recovery context,
    // including historical machines, before handing any staged work to the backend.
    contexts: Mutex<BTreeMap<Target, CallContext>>,
    // Live intents and uncommitted terminal writes override older ledger snapshots.
    held_stops: Mutex<BTreeMap<Target, RunRecord>>,
}
impl Default for Slot {
    fn default() -> Self {
        Self {
            operation: AsyncMutex::new(()),
            ended: Mutex::default(),
            observed: Mutex::default(),
            terminal: Mutex::default(),
            flight: Mutex::new(Flight {
                epochs: BTreeMap::new(),
                active: None,
                serial: 0,
                cancel: CancellationToken::new(),
            }),
            gate: AsyncMutex::new(None),
            contexts: Mutex::new(BTreeMap::new()),
            held_stops: Mutex::new(BTreeMap::new()),
        }
    }
}
impl Slot {
    fn finish(&self, record: &RunRecord) {
        self.ended
            .lock()
            .unwrap()
            .insert(record.context.key(), End::Committed);
        self.held_stops
            .lock()
            .unwrap()
            .remove(&record.context.key());
    }
    fn end(&self, record: &RunRecord) -> Option<End> {
        self.ended
            .lock()
            .unwrap()
            .get(&record.context.key())
            .copied()
    }
    // Only ledger rows carry durable proof. Inventory entries instead report presence,
    // even when the backend used an old stopped row to recover the unit's identity.
    fn read_end(&self, record: &RunRecord) {
        if record.state == RunState::Stopped && !record.owed_stop {
            // A visible rename is not proof that a pending directory sync succeeded.
            self.ended
                .lock()
                .unwrap()
                .entry(record.context.key())
                .or_insert(End::Committed);
        }
    }
    fn remember(&self, record: &RunRecord) {
        self.contexts
            .lock()
            .unwrap()
            .insert(record.context.key(), record.context.clone());
    }
    fn refresh(&self, record: &mut RunRecord, call: Option<&CallContext>) {
        // Saved records must never replace a context refreshed by a live call. The lookup, the
        // update and the insert happen under one hold of the mutex: released in between, a
        // refresh without a call could copy an older context, let a live call install a newer
        // one, and then write the older one back.
        let mut contexts = self.contexts.lock().unwrap();
        if let Some(held) = contexts.get(&record.context.key()) {
            record.context = held.clone();
        }
        if let Some(call) = call
            && call.provider == record.context.provider
        {
            record.context.config = call.config.clone();
            record.context.revision = call.revision.clone();
            if record.context.machine_id == call.machine_id {
                record.context.machine = call.machine.clone();
            }
        }
        contexts.insert(record.context.key(), record.context.clone());
    }
    fn needs_drain(&self, record: &RunRecord) -> bool {
        record.owed_stop || self.end(record) == Some(End::SavePending)
    }
    fn pending(&self) -> Vec<RunRecord> {
        self.held_stops.lock().unwrap().values().cloned().collect()
    }
    fn records(&self, object: &str) -> Vec<RunRecord> {
        let contexts = self
            .contexts
            .lock()
            .unwrap()
            .values()
            .map(|context| candidate(object, context))
            .collect();
        combine(self.pending(), contexts)
    }
    fn cancel_target(&self, key: &Target) {
        let mut flight = self.flight.lock().unwrap();
        *flight.epochs.entry(key.clone()).or_default() += 1;
        if flight.active.as_ref() == Some(key) {
            flight.serial += 1;
            flight.cancel.cancel();
        }
    }
    fn active(&self, key: &Target) -> bool {
        self.flight.lock().unwrap().active.as_ref() == Some(key)
    }
    fn cancel(&self) {
        let mut flight = self.flight.lock().unwrap();

        flight.serial += 1;
        flight.cancel.cancel();
    }
}
struct Subject {
    object: String,
    provider: String,
    machine: String,
}
impl Subject {
    fn matches(&self, object: &str, context: &CallContext) -> bool {
        self.object == object
            && self.provider == context.provider
            && self.machine == context.machine_id
    }
}
// A new runtime cannot create another namespace for an existing Instance.
// Bind both IDs under one lock, including across different object slots.
#[derive(Default)]
struct Claims {
    instances: BTreeMap<String, Subject>,
    runtimes: BTreeMap<String, String>,
}
impl Claims {
    fn accepts(&self, context: &CallContext) -> bool {
        let matches = |machine: &String| {
            self.runtimes
                .get(machine)
                .is_none_or(|id| id == &context.runtime_identity)
        };
        !context.runtime_identity.is_empty()
            && matches(&context.machine_id)
            && self
                .instances
                .get(&context.instance)
                .is_none_or(|subject| matches(&subject.machine))
    }
    fn claim(&mut self, record: &RunRecord) -> bool {
        let context = &record.context;
        if !self.accepts(context) {
            return false;
        }
        if let Some(held) = self.instances.get(&context.instance) {
            return held.matches(&record.object, context);
        }
        let subject = Subject {
            object: record.object.clone(),
            provider: context.provider.clone(),
            machine: context.machine_id.clone(),
        };
        self.runtimes
            .insert(context.machine_id.clone(), context.runtime_identity.clone());
        self.instances.insert(context.instance.clone(), subject);
        true
    }
}
struct Inner<B, S, G> {
    backend: Arc<B>,
    store: Arc<S>,
    gate: Arc<G>,
    options: Options,
    claims: Mutex<Claims>,
    slots: Mutex<BTreeMap<String, Arc<Slot>>>,
    admissions: Mutex<BTreeMap<String, Arc<RwLock<()>>>>,
    shutdown: CancellationToken,
}
pub struct RuntimeServer<B, S, G>(Arc<Inner<B, S, G>>);
struct Handler<B, S, G>(RuntimeServer<B, S, G>);
impl<B, S, G> Clone for RuntimeServer<B, S, G> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

/// Independent of MCP and object registration. The caller must have exclusive ownership of
/// these backend/store runs (no simultaneous server or second drainer).
pub async fn drain_owed_stops<B: RuntimeBackend, S: StateStore>(
    backend: &B,
    store: &S,
) -> Result<usize> {
    let mut stopped = 0;
    let rows = store.load().await.map_err(|_| Unavailable)?;
    let mut claims = Claims::default();
    if !rows.iter().all(|r| claims.claim(r)) {
        return Err(Unavailable);
    }
    for record in rows.into_iter().filter(|r| r.owed_stop) {
        if reconcile(backend, store, record, None, None)
            .await
            .result
            .is_ok()
        {
            stopped += 1;
        }
    }
    Ok(stopped)
}
struct StopAttempt {
    result: Result<()>,
    storage_failed: bool,
}
// A stop that the backend has proved, or an intent that never reached launch,
// needs at most a ledger write. A failed sync cannot authorize a second stop.
async fn save_end<S: StateStore>(
    store: &S,
    record: &mut RunRecord,
    slot: Option<&Slot>,
) -> StopAttempt {
    record.state = RunState::Stopped;
    record.owed_stop = false;
    if let Some(slot) = slot {
        slot.ended
            .lock()
            .unwrap()
            .insert(record.context.key(), End::SavePending);
        // Only a write remains, including for an abandoned stage. Do not let an
        // obsolete intent in the ledger block another object on this Machine.
        slot.held_stops
            .lock()
            .unwrap()
            .insert(record.context.key(), record.clone());
    }
    let result = store.save(record).await.map_err(|_| Unavailable);
    if result.is_ok()
        && let Some(slot) = slot
    {
        slot.finish(record);
    }
    StopAttempt {
        storage_failed: result.is_err(),
        result,
    }
}
async fn reconcile<B: RuntimeBackend, S: StateStore>(
    backend: &B,
    store: &S,
    mut run: RunRecord,
    coordination: Option<(&Slot, &RwLock<()>)>,
    durable: Option<&RunRecord>,
) -> StopAttempt {
    let record = &mut run;
    let slot = coordination.map(|(slot, _)| slot);
    if let (Some(slot), Some(row)) = (slot, durable) {
        slot.read_end(row);
        if row.owed_stop && slot.end(record) == Some(End::Committed) {
            match backend.presence(&record.context, &record.object).await {
                Cleanup::Absent => return save_end(store, record, Some(slot)).await,
                Cleanup::Present => {
                    slot.ended.lock().unwrap().remove(&record.context.key());
                }
                Cleanup::Unknown => {
                    return StopAttempt {
                        result: Err(Unavailable),
                        storage_failed: false,
                    };
                }
            }
        }
    }
    match slot.and_then(|s| s.end(record)) {
        Some(End::Committed) => {
            return StopAttempt {
                result: Ok(()),
                storage_failed: false,
            };
        }
        Some(End::SavePending) => return save_end(store, record, slot).await,
        None => {}
    }
    // Publish before awaiting storage/backend work. Admission checks under the same
    // machine lock, so either the run is admitted first or it sees this obligation.
    record.owed_stop = true;
    record.state = RunState::Unknown;
    if let Some((slot, admission)) = coordination {
        let _guard = admission.write().await;
        slot.held_stops
            .lock()
            .unwrap()
            .insert(record.context.key(), record.clone());
    }
    // Even on a store failure, try to stop the tree.
    let intent = store.save(record).await;
    if backend.stop(&record.context, &record.object).await.is_err() {
        return StopAttempt {
            result: Err(Unavailable),
            storage_failed: intent.is_err(),
        };
    }
    let mut end = save_end(store, record, slot).await;
    end.storage_failed |= intent.is_err();
    end
}

fn candidate(object: &str, context: &CallContext) -> RunRecord {
    RunRecord {
        object: object.into(),
        context: context.clone(),
        state: RunState::Unknown,
        owed_stop: false,
    }
}
fn combine(mut records: Vec<RunRecord>, more: Vec<RunRecord>) -> Vec<RunRecord> {
    for record in more {
        if !records.iter().any(|r| r.same_run(&record)) {
            records.push(record);
        }
    }
    records
}
// Order 081 settles successful-stop permanence. Cancel first, then wait for stage/start to
// quiesce under the operation lock, then stop. No backend restart is permitted after Ok.
fn successful_stop_policy(slot: &Slot) {
    slot.cancel();
}
// Order 081 settles this kit's channel lifetime choice: no implicit restarts.
async fn lifetime_policy(
    handle: &dyn GateHandle,
    channel_ended: &CancellationToken,
    cancel: &CancellationToken,
) {
    tokio::select! { _=handle.ended()=>{}, _=channel_ended.cancelled()=>{}, _=cancel.cancelled()=>{} }
}
// PRV-010 forbids implicit restart.
fn implicit_restart_policy() -> bool {
    false
}
// The role maps only these fixed codes to its own wording. Child prose never
// becomes record data. IFC-009 reserves "reason" for results without an outcome.
#[derive(Clone, Copy, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
enum Cause {
    Input,
    Metadata,
    Command,
    Package,
    Archive,
    Stage,
    Start,
    Delivery,
    Stop,
    Identity,
    Runtime,
    Ledger,
    Subject,
    Ended,
}

fn runtime_conflict() -> CallToolResult {
    refusal(
        "failed",
        Cause::Runtime,
        "Conflicting runtime identity (MCH-026). Check the Machine's original admission.",
    )
}

// A contradictory snapshot is the ledger's fault, not this call's: a stop holding a claim
// has already canceled its launch, so the effect is unknown.
fn ledger_conflict() -> CallToolResult {
    refusal(
        "unknown",
        Cause::Ledger,
        "The ledger holds contradictory Instance claims or runtime identities (MCH-026, INST-008). Reconcile the provider's ledger.",
    )
}

fn other_subject() -> CallToolResult {
    refusal(
        "failed",
        Cause::Subject,
        "Instance ID belongs to a different subject (INST-008). Check the committed IDs.",
    )
}

fn refusal(outcome: &str, cause: Cause, message: &str) -> CallToolResult {
    let mut result = answer(outcome, None, message);
    result
        .meta
        .get_or_insert_with(Default::default)
        .insert(names::key("cause"), json!(cause));
    result
}

fn start_failure_policy(stopped: bool, cause: Cause, reason: Option<&str>) -> CallToolResult {
    let mut message = "start did not complete (INST-004).".to_owned();
    if let Some(reason) = reason {
        message.push(' ');
        message.push_str(reason);
    }
    if stopped {
        message.push_str(" The tree stopped. Check the program and provider before a fresh start.");
        refusal("failed", cause, &message)
    } else {
        message.push_str(
            " Stop unconfirmed (INST-005). Inspect this Instance and reconcile the stop.",
        );
        refusal("unknown", Cause::Stop, &message)
    }
}
fn invalid_call_policy(message: &'static str) -> CallToolResult {
    refusal("failed", Cause::Input, message)
}
fn answer(outcome: &str, outputs: Option<Value>, message: &str) -> CallToolResult {
    let mut wire = json!({"content":[{"type":"text","text":message}],"isError":outcome!="succeeded","_meta":{names::key("outcome"):outcome}});
    if let Some(outputs) = outputs {
        wire["structuredContent"] = outputs;
    }
    serde_json::from_value(wire).unwrap()
}
fn context_from(meta: &Value, args: &Value, name: &str) -> Option<CallContext> {
    let provider = &meta[names::key("object")];
    if meta[names::key("operation")] != format!("{}#{name}", names::CORE_PACKAGE)
        || meta
            .as_object()?
            .keys()
            .filter_map(|key| key.strip_prefix(names::META_PREFIX))
            .any(|key| {
                !matches!(
                    key,
                    "config" | "revision" | "operation" | "object" | "invocation" | "caller"
                )
            })
    {
        return None;
    }
    let nonempty = |v: &Value| v.as_str().filter(|v| !v.is_empty()).map(str::to_owned);
    for key in ["invocation", "caller"] {
        if meta
            .get(names::key(key))
            .is_some_and(|v| nonempty(v).is_none())
        {
            return None;
        }
    }
    Some(CallContext {
        provider: nonempty(provider)?,
        config: Value::Object(meta[names::key("config")].as_object()?.clone()),
        revision: nonempty(&meta[names::key("revision")])?,
        instance: args["instance"].as_str().unwrap_or_default().into(),
        machine_id: args["machine"].as_str().unwrap_or_default().into(),
        runtime_identity: args["runtimeIdentity"].as_str().unwrap_or_default().into(),
        machine: args
            .get("facts")
            .map(|v| serde_json::from_value(v.clone()))
            .transpose()
            .ok()?
            .unwrap_or_default(),
    })
}
fn bindings_valid(input: &RunInput) -> bool {
    let allowed = |name: &str| {
        !name.contains(['=', '\0'])
            && ![
                names::CONTROLLER_URL_VARIABLE,
                names::IDENTITY_DIR_VARIABLE,
                names::STATE_DIR_VARIABLE,
                "CONDUIT_ISOLATION",
            ]
            .iter()
            .any(|key| name.eq_ignore_ascii_case(key))
    };
    input
        .environment
        .keys()
        .chain(input.package_arguments.keys())
        .all(|k| allowed(k))
        && input.item["environment"]
            .as_object()
            .is_none_or(|v| v.keys().all(|k| allowed(k)))
        && [
            "environmentVariables",
            "packageArguments",
            "runtimeArguments",
        ]
        .iter()
        .all(|k| {
            input.item["package"][k].as_array().is_none_or(|a| {
                a.iter()
                    .all(|v| v["isSecret"] != true && v["name"].as_str().is_none_or(allowed))
            })
        })
}
fn timestamp() -> String {
    time::OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap()
}
impl<B: RuntimeBackend, S: StateStore, G: Gate> RuntimeServer<B, S, G> {
    pub async fn new(
        backend: Arc<B>,
        store: Arc<S>,
        gate: Arc<G>,
        options: Options,
    ) -> Result<Self> {
        if options.max_lifetime.is_zero() || options.drain_interval.is_zero() {
            return Err(Unavailable);
        }
        let server = Self(Arc::new(Inner {
            backend,
            store,
            gate,
            options,
            claims: Mutex::default(),
            slots: Mutex::new(BTreeMap::new()),
            admissions: Mutex::new(BTreeMap::new()),
            shutdown: CancellationToken::new(),
        }));
        server.startup_policy().await?;
        if server.drain().await? {
            return Err(Unavailable);
        }
        let weak = Arc::downgrade(&server.0);
        let shutdown = server.0.shutdown.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! { _=shutdown.cancelled()=>break, _=tokio::time::sleep(options.drain_interval)=>{} }
                let Some(inner) = weak.upgrade() else {
                    break;
                };
                let _ = RuntimeServer(inner).drain().await;
            }
        });
        Ok(server)
    }
    // Unreadable storage still permits cleanup from held claims. Contradictory
    // recovery targets must stop reconciliation before any record is combined.
    async fn ledger(&self) -> Result<Option<Vec<RunRecord>>> {
        let Ok(rows) = self.0.store.load().await else {
            return Ok(None);
        };
        let mut claims = self.0.claims.lock().unwrap();
        if !rows.iter().all(|r| claims.claim(r)) {
            return Err(Unavailable);
        }
        Ok(Some(rows))
    }
    fn slot(&self, object: &str) -> Arc<Slot> {
        self.0
            .slots
            .lock()
            .unwrap()
            .entry(object.into())
            .or_default()
            .clone()
    }
    fn admission(&self, machine_id: &str) -> Arc<RwLock<()>> {
        self.0
            .admissions
            .lock()
            .unwrap()
            .entry(machine_id.into())
            .or_default()
            .clone()
    }
    // Order 081 settles startup recovery: no channel survives provider restart, even orphans.
    async fn startup_policy(&self) -> Result<()> {
        let loaded = self.ledger().await?;
        let inventory = self.0.backend.inventory().await;
        let mut failed = loaded.is_none() || inventory.is_err();
        let ledger = loaded.unwrap_or_default();
        let inventory = inventory.unwrap_or_default();
        {
            let mut claims = self.0.claims.lock().unwrap();
            if !inventory.iter().all(|r| claims.claim(r)) {
                return Err(Unavailable);
            }
        }
        // A contrary inventory entry requires cleanup even for an ended ledger row.
        // Otherwise keep the original proof and never create a fresh stop obligation.
        for mut record in combine(ledger, inventory.clone()) {
            if record.state == RunState::Stopped
                && !record.owed_stop
                && !inventory.iter().any(|r| r.same_run(&record))
            {
                self.slot(&record.object).finish(&record);
                continue;
            }
            let slot = self.slot(&record.object);
            slot.refresh(&mut record, None);
            // Before serving there is no competing caller. Inventory overrides a
            // past end for each actual survivor, so do not import that end here.
            let attempt = self.reconcile(&slot, record, &[]).await;
            failed |= attempt.storage_failed;
        }
        // Construction discards reasons: only staging/start diagnostics enter answers.
        if failed { Err(Unavailable) } else { Ok(()) }
    }
    // All live callers hold the operation lock. The current row takes precedence
    // over a cached end if another obligation was published for this exact tuple.
    async fn reconcile(&self, slot: &Slot, record: RunRecord, rows: &[RunRecord]) -> StopAttempt {
        let admission = self.admission(&record.context.machine_id);
        let durable = rows.iter().find(|r| r.same_run(&record));
        reconcile(
            self.0.backend.as_ref(),
            self.0.store.as_ref(),
            record,
            Some((slot, &admission)),
            durable,
        )
        .await
    }

    async fn cleanup(&self, record: RunRecord, slot: &Slot) -> Result<()> {
        // A lifetime task may be superseded while waiting for the operation lock.
        // Without a readable ledger, keep a known end and still stop unproved trees.
        // A contradictory snapshot is treated as unreadable: stop with the held context.
        let rows = self.ledger().await.ok().flatten().unwrap_or_default();
        self.reconcile(slot, record, &rows).await.result
    }
    fn drain_records(&self, records: Vec<RunRecord>) -> Vec<RunRecord> {
        let pending = self
            .0
            .slots
            .lock()
            .unwrap()
            .values()
            .flat_map(|s| s.pending())
            .collect();
        combine(pending, records)
    }
    // Caller holds this object's operation lock, then the machine's read lock.
    // Include live intents as well as durable ones without locking another object.
    fn owed_stop_refusal(
        &self,
        object: &str,
        context: &CallContext,
        ledger: Vec<RunRecord>,
    ) -> Option<CallToolResult> {
        let mut owed: Vec<_> = self
            .drain_records(ledger)
            .into_iter()
            .filter(|r| {
                r.owed_stop && r.object != object && r.context.machine_id == context.machine_id
            })
            .map(|r| r.object)
            .collect();
        owed.sort();
        owed.dedup();
        if owed.is_empty() {
            None
        } else {
            Some(refusal(
                "failed",
                Cause::Stop,
                &format!(
                    "machine {} still owes stops for objects {}. The start may be tried again once those stops are carried out (INST-005)",
                    context.machine_id,
                    owed.join(", ")
                ),
            ))
        }
    }
    fn owed_stop_uncertainty(
        &self,
        object: &str,
        context: &CallContext,
        records: Vec<RunRecord>,
        ledger: Vec<RunRecord>,
    ) -> Option<CallToolResult> {
        let mut owed: Vec<_> = self
            .drain_records(combine(records, ledger))
            .into_iter()
            .filter(|r| {
                r.owed_stop && (r.object == object || r.context.machine_id == context.machine_id)
            })
            .map(|r| format!("object {} on machine {}", r.object, r.context.machine_id))
            .collect();
        owed.sort();
        owed.dedup();
        if owed.is_empty() {
            None
        } else {
            Some(refusal(
                "unknown",
                Cause::Stop,
                &format!(
                    "run may still be running. Stops still owed for {}. The start may be tried again once those stops are carried out (INST-005)",
                    owed.join(", ")
                ),
            ))
        }
    }
    // Return write failures separately: only construction refuses service for them.
    async fn drain(&self) -> Result<bool> {
        self.drain_rows(None, self.ledger().await?).await
    }
    async fn drain_rows(
        &self,
        call: Option<&CallContext>,
        loaded: Option<Vec<RunRecord>>,
    ) -> Result<bool> {
        // Same operation locks as tools/call; re-check memory as well as the ledger after waiting.
        let mut failed = loaded.is_none();
        let mut storage_failed = false;
        for record in self.drain_records(loaded.unwrap_or_default()) {
            let slot = self.slot(&record.object);
            slot.read_end(&record);
            let mut known = record.clone();
            // Remember every context without waiting for an unrelated run's operation.
            slot.refresh(&mut known, call);
            if !slot.needs_drain(&record) {
                continue;
            }
            let _guard = slot.operation.lock().await;
            let loaded = self.ledger().await?;
            failed |= loaded.is_none();
            let rows = loaded.unwrap_or_default();
            if let Some(mut current) = slot
                .pending()
                .into_iter()
                .find(|r| r.same_run(&record))
                .or_else(|| rows.iter().find(|r| r.same_run(&record)).cloned())
                .filter(|r| slot.needs_drain(r))
            {
                slot.refresh(&mut current, call);
                if slot.end(&current).is_none() && slot.active(&current.context.key()) {
                    slot.cancel();
                    if let Some(gate) = slot.gate.lock().await.take() {
                        gate.close().await;
                    }
                }
                // An unresolved tuple keeps its own debt; it is not a failure of the drain.
                let attempt = self.reconcile(&slot, current, &rows).await;
                storage_failed |= attempt.storage_failed;
            }
        }
        if failed {
            Err(Unavailable)
        } else {
            Ok(storage_failed)
        }
    }
    /// Explicitly close all gates and stop trees before retiring this server.
    pub async fn shutdown(&self) -> Result<()> {
        self.0.shutdown.cancel();
        for slot in self.0.slots.lock().unwrap().values() {
            successful_stop_policy(slot);
        }
        // Contradictory rows, like unreadable ones, fail the shutdown but never abandon the
        // runs this server holds: each is stopped with its own claimed context.
        let loaded = self.ledger().await.ok().flatten();
        let mut failed = loaded.is_none();
        for record in loaded.unwrap_or_default() {
            let slot = self.slot(&record.object);
            slot.read_end(&record);
            let mut record = record;
            slot.refresh(&mut record, None);
        }
        let slots: Vec<_> = self
            .0
            .slots
            .lock()
            .unwrap()
            .iter()
            .map(|(id, slot)| (id.clone(), slot.clone()))
            .collect();
        for (object, slot) in slots {
            // Cancellation transfers cleanup ownership from the lifetime task to us. Always
            // close the gate and attempt every known tree, even when the ledger read failed.
            let _guard = slot.operation.lock().await;
            if let Some(gate) = slot.gate.lock().await.take() {
                gate.close().await;
            }
            // The same reconciliation as a drain: a debt published since the first read
            // contradicts an end held in memory. Without a readable row the proof stands.
            let rows = self.ledger().await.ok().flatten();
            failed |= rows.is_none();
            let rows = rows.unwrap_or_default();
            let own: Vec<_> = rows.into_iter().filter(|r| r.object == object).collect();
            for row in &own {
                slot.read_end(row);
            }
            for record in combine(slot.records(&object), own.clone()) {
                if self.reconcile(&slot, record, &own).await.result.is_err() {
                    failed = true;
                }
            }
        }
        if failed { Err(Unavailable) } else { Ok(()) }
    }
    /// Serves a byte transport (stdio, a socket, or a duplex test stream), then shuts down
    /// when the provider's own MCP channel ends. No input or backend error is logged.
    pub async fn serve_transport<T>(&self, transport: T) -> Result<()>
    where
        T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Send + Unpin + 'static,
    {
        let service = Handler(self.clone())
            .serve({
                let (read, write) = tokio::io::split(transport);
                crate::transport::PrivateTransport::new(read, write)
            })
            .await;
        let result = match service {
            Ok(service) => service.waiting().await.map(|_| ()).map_err(|_| Unavailable),
            Err(_) => Err(Unavailable),
        };
        let cleanup = self.shutdown().await;
        result.and(cleanup)
    }
    pub async fn serve_stdio(&self) -> Result<()> {
        let service = Handler(self.clone())
            .serve(crate::transport::PrivateTransport::new(
                tokio::io::stdin(),
                tokio::io::stdout(),
            ))
            .await;
        let result = match service {
            Ok(service) => service.waiting().await.map(|_| ()).map_err(|_| Unavailable),
            Err(_) => Err(Unavailable),
        };
        let cleanup = self.shutdown().await;
        result.and(cleanup)
    }
    async fn erase(&self, args: &Value, meta: &Value) -> Result<CallToolResult> {
        let ctx = context_from(meta, args, "erase-resource.v1").ok_or(Unavailable)?;
        let request: Erasure = serde_json::from_value(args.clone()).map_err(|_| Unavailable)?;
        let id = &request.resource_id;
        let invocation = meta[names::key("invocation")].as_str().ok_or(Unavailable)?;
        if invocation.is_empty()
            || meta[names::key("caller")].as_str().is_none()
            || request.storage != ctx.instance
            || [
                id,
                &request.revision,
                &ctx.machine_id,
                &ctx.runtime_identity,
                &ctx.instance,
            ]
            .iter()
            .any(|s| s.is_empty())
        {
            return Ok(erasure_failed(false));
        }
        let slot = self.slot(id);
        let _guard = slot.operation.lock().await;
        let admission = self.admission(&ctx.machine_id);
        let _admission = admission.read().await;
        let dir = self.0.backend.erasure_directory().ok_or(Unavailable)?;
        let intent = json!({"input":args,"invocation":invocation,"provider":ctx.provider,"revision":ctx.revision,"caller":meta[names::key("caller")]});
        let path = erasure_file(&dir, "resource", id);
        let owner = erasure_file(&dir, "invocation", invocation);
        let result = erasure_file(&dir, "receipt", invocation);
        let completed = |receipt| answer("succeeded", Some(receipt), "Erasure confirmed.");
        let known = owner.try_exists().map_err(|_| Unavailable)?;
        let has_receipt = result.try_exists().map_err(|_| Unavailable)?;
        // A receipt already held for this Resource is a completed removal.
        // Every refusal before removal reports it rather than no effect.
        let mut earlier = None;
        if has_receipt {
            earlier = Some(read_erase(&result)?);
        }
        if has_receipt && !known {
            return Ok(Stopped::new(false, earlier).refused(
                "The receipt has no invocation record (LIF-035). Verify the original provider ledger.",
            ));
        }
        // Read the prior result before any presence or ownership refusal.
        // An interrupted removal may already have changed the volume.
        let previous = erasure_row(&dir, id)?;
        let mut prior_complete = false;
        let mut partial = false;
        if let Some(prior) = &previous {
            // As on the native host, a superseded invocation is refused
            // before any other check and claims neither effect nor absence.
            if prior.superseded.contains(invocation) {
                let mut reply = refusal(
                    "failed",
                    Cause::Ledger,
                    "Erasure invocation superseded (OPS-012). Check the later purge before requesting another.",
                );
                reply
                    .meta
                    .get_or_insert_with(Default::default)
                    .insert(names::key("erasureRule"), json!("OPS-012"));
                return Ok(reply);
            }
            let prior_id = prior.intent["invocation"].as_str().ok_or(Unavailable)?;
            let prior_receipt = erasure_file(&dir, "receipt", prior_id);
            prior_complete = prior_receipt.try_exists().map_err(|_| Unavailable)?;
            partial = prior.partial_effect.unwrap_or(!prior_complete);
            if prior.intent == intent
                && !prior_complete
                && let Some(effect) = prior.partial_effect
            {
                return Ok(erasure_failed(effect));
            }
            if prior_complete && earlier.is_none() {
                earlier = Some(read_erase(&prior_receipt)?);
            }
        }
        let stopped = Stopped::new(partial, earlier);
        let ledger = self.ledger().await?.ok_or(Unavailable)?;
        if self.0.shutdown.is_cancelled()
            || slot.flight.lock().unwrap().active.is_some()
            || !slot.held_stops.lock().unwrap().is_empty()
            || !self.0.claims.lock().unwrap().accepts(&ctx)
            || !ledger
                .iter()
                .any(|r| r.object == *id && r.context.key() == ctx.key())
        {
            return Ok(stopped.failed());
        }
        for row in ledger.iter().filter(|r| r.object == *id) {
            if row.state != RunState::Stopped
                || row.owed_stop
                || row.context.provider != ctx.provider
                || row.context.revision != ctx.revision
                || row.context.machine_id != ctx.machine_id
                || row.context.runtime_identity != ctx.runtime_identity
                || self.0.backend.presence(&row.context, id).await != Cleanup::Absent
            {
                return Ok(stopped.failed());
            }
        }
        if known && read_erase(&owner)? != intent {
            return Err(Unavailable);
        }
        // After release the Resource index belongs to the new generation.
        // A historical failure still answers its own invocation.
        if known && !has_receipt && previous.is_none() {
            let archived = erasure_file(&dir, "failed-invocation", invocation);
            if archived.try_exists().map_err(|_| Unavailable)? {
                let failure: ErasureRow =
                    serde_json::from_value(read_erase(&archived)?).map_err(|_| Unavailable)?;
                if failure.intent != intent {
                    return Err(Unavailable);
                }
                return Ok(erasure_failed(failure.partial_effect.ok_or(Unavailable)?));
            }
        }
        let generation = match self.0.backend.storage_generation(&ctx, id).await {
            Ok(generation) => generation,
            // No handoff to the backend yet. An unreadable older intent
            // still needs recovery before a result can be asserted for it.
            Err(_) if !path.try_exists().map_err(|_| Unavailable)? => {
                return Ok(stopped.failed());
            }
            Err(error) => return Err(error),
        };
        if has_receipt {
            if generation.is_some() {
                return Ok(stopped.refused(
                    "Receipt replay requires the original invocation and absent storage (LIF-035). Verify the volume and ledger.",
                ));
            }
            return Ok(completed(checked_receipt(&dir, &intent)?));
        }
        // The enclosing controller serializes signed calls and admits a
        // different invocation only after the unknown has been reconciled.
        // Only this slot may replace the Resource row. Its history moves
        // with it in one durable write, including across a second crash.
        let mut row = ErasureRow {
            intent: intent.clone(),
            ..Default::default()
        };
        if let Some(prior) = previous {
            let prior_id = prior.intent["invocation"].as_str().ok_or(Unavailable)?;
            let mut expected = intent.clone();
            expected["invocation"] = json!(prior_id);
            if prior.intent != expected {
                return Ok(stopped.refused(
                    "The prior erasure has a different binding (LIF-035). Verify the original storage, provider and caller.",
                ));
            }
            if prior_complete {
                checked_receipt(&dir, &prior.intent)?;
                if generation.is_some() || prior.partial_effect.is_some() {
                    return Ok(stopped.refused(
                        "The earlier receipt conflicts with current storage or a failure record (LIF-035). Verify the volume and ledger.",
                    ));
                }
            }
            row.superseded = prior.superseded;
            if prior_id != invocation {
                row.superseded.insert(prior_id.to_owned());
            }
        } else if generation.is_none() {
            // Neither a missing volume nor an invocation reservation is an intent.
            return Ok(erasure_failed(false));
        }
        if generation.as_ref().is_some_and(|g| g != &request.storage) {
            return Ok(stopped.failed());
        }
        if !known {
            persist_erase(&owner, &intent, false)?;
        }
        if !prior_complete {
            row.write(&path)?;
        }
        let mut receipt = args.clone();
        receipt["invocation"] = json!(invocation);
        receipt["erased"] = json!(true);
        if generation.is_none() {
            receipt["verifiedAbsence"] = json!(true);
        } else {
            match self.0.backend.erase(&ctx, &request).await? {
                ErasureOutcome::Failed { partial_effect } => {
                    let partial_effect = partial || partial_effect;
                    row.partial_effect = Some(partial_effect);
                    row.write(&path)?;
                    archive_failure(&dir, id)?;
                    return Ok(erasure_failed(partial_effect));
                }
                ErasureOutcome::Erased => {}
            }
            if self.0.backend.storage_generation(&ctx, id).await?.is_some() {
                return Err(Unavailable);
            }
        }
        persist_erase(&result, &receipt, false)?;
        Ok(completed(receipt))
    }

    fn supports_operation(&self, name: &str) -> bool {
        schemas::OPERATIONS.contains(&name)
    }

    async fn execute(&self, name: String, mut args: Value, context: CallContext) -> CallToolResult {
        // Register before the first await: even a run stalled in its initial drain is in
        // flight and must observe a later successful stop (order 081).
        let object = args["object"].as_str().unwrap().to_owned();
        let slot = self.slot(&object);
        let key = context.key();
        let epoch = *slot
            .flight
            .lock()
            .unwrap()
            .epochs
            .entry(key.clone())
            .or_default();
        if self.0.shutdown.is_cancelled() {
            return refusal(
                "unknown",
                Cause::Stop,
                "Provider is shutting down (MCH-019). Inspect the Instance after the role restarts.",
            );
        }
        // A held claim lets a matching stop interrupt an in-flight launch
        // immediately, even when the first ledger read blocks.
        let mut cancel_after_read = name == "stop-instance.v1";
        {
            let claims = self.0.claims.lock().unwrap();
            if !claims.accepts(&context) {
                return runtime_conflict();
            }
            if cancel_after_read && let Some(held) = claims.instances.get(&context.instance) {
                if !held.matches(&object, &context) {
                    return other_subject();
                }
                slot.cancel_target(&key);
                cancel_after_read = false;
            }
        }
        // Learn newly published claims from the snapshot the drain will use
        // before canceling any other start or refreshing a saved intent.
        let Ok(loaded) = self.ledger().await else {
            return ledger_conflict();
        };
        {
            let mut claims = self.0.claims.lock().unwrap();
            if !claims.accepts(&context) {
                return runtime_conflict();
            }
            if cancel_after_read {
                if !claims.claim(&candidate(&object, &context)) {
                    return other_subject();
                }
                slot.cancel_target(&key);
            }
        }
        let drained = self.drain_rows(Some(&context), loaded).await.is_ok();
        let _guard = slot.operation.lock().await;
        // Another call may have committed while this call waited for the slot.
        let Ok(ledger) = self.ledger().await else {
            return ledger_conflict();
        };
        if !self.0.claims.lock().unwrap().accepts(&context) {
            return runtime_conflict();
        }
        if name == "stop-instance.v1" {
            return self.stop_object(&object, &context, &slot, ledger).await;
        }
        if name == "inspect-instance.v1" {
            return self.inspect(&object, &context, &slot, ledger).await;
        }
        if !drained {
            return refusal(
                "unknown",
                Cause::Ledger,
                "Cannot read durable stop obligations (INST-005). Restore the ledger and reconcile stops.",
            );
        }
        let recipients: Recipients = match serde_json::from_value(args["identity"].take()) {
            Ok(v) => v,
            Err(_) => {
                return refusal(
                    "failed",
                    Cause::Identity,
                    "Invalid recipients (IFC-057). Supply separate workload and gate files.",
                );
            }
        };
        let input: RunInput = match serde_json::from_value(args) {
            Ok(v) => v,
            Err(_) => {
                return invalid_call_policy(
                    "Invalid start inputs (INST-001). Supply the committed IDs and selected program.",
                );
            }
        };
        if !bindings_valid(&input) {
            return invalid_call_policy(
                "Reserved environment or secret binding (IFC-057, SEC-025). Remove reserved or private inputs.",
            );
        }
        let declaration = self.0.backend.declaration();
        let supported = if input.archive.is_some() {
            declaration.supports_packaged_programs(&context.machine)
        } else {
            declaration.supports(&input.item, &context.machine)
        };
        if !supported {
            let (cause, form) = if input.archive.is_some() {
                (Cause::Archive, "packaged program")
            } else if input.item.get("package").is_some() {
                (Cause::Package, "package or transport")
            } else {
                (Cause::Command, "command")
            };
            return refusal(
                "failed",
                cause,
                &format!(
                    "provider {} does not support this {form} on the Machine (INST-003). Select a provider supporting this form.",
                    context.provider
                ),
            );
        }
        let ledger = match ledger {
            Some(r) => r,
            None => {
                return refusal(
                    "unknown",
                    Cause::Ledger,
                    "Cannot read the ledger (INST-005). Restore the ledger and reconcile stops.",
                );
            }
        };
        let proposed = candidate(&object, &context);
        if ledger
            .iter()
            .any(|r| r.context.instance == context.instance && !r.same_run(&proposed))
        {
            return other_subject();
        }
        let records = self.call_records(
            &object,
            &context,
            ledger
                .iter()
                .filter(|r| r.object == object)
                .cloned()
                .collect(),
        );
        let (state, live) = self.state_of(&records, &slot).await;
        if state == RunState::Unknown
            && let Some(unknown) =
                self.owed_stop_uncertainty(&object, &context, records.clone(), ledger.clone())
        {
            return unknown;
        }
        if state == RunState::Unknown {
            return refusal(
                "unknown",
                Cause::Subject,
                "Instance may still be running (INST-008). Inspect the committed ID, or stop it to settle (INST-005), before starting.",
            );
        }
        if let Some(live) = live {
            // Runtimes are admitted per Machine: compare them only on the same Machine.
            if live.context.provider != context.provider
                || live.context.machine_id != context.machine_id
            {
                return deferred();
            }
            if live.context.runtime_identity != context.runtime_identity {
                return runtime_conflict();
            }
            let mut reply =
                json!({"instance":live.context.instance,"state":"running","existing":true});
            if slot.active(&live.context.key())
                && let Some(gate) = slot.gate.lock().await.as_ref()
            {
                reply["url"] = json!(gate.url());
            }
            if !schemas::valid(&name, "outputSchema", &reply)
                || reply["url"]
                    .as_str()
                    .is_some_and(|u| sensitive_url(u, &recipients))
            {
                return deferred();
            }
            return answer("succeeded", Some(reply), "Instance already running");
        }
        if slot.end(&proposed).is_some() || ledger.iter().any(|r| r.same_run(&proposed)) {
            return refusal(
                "failed",
                Cause::Ended,
                "An ended Instance cannot restart (PRV-010). Use a new ID.",
            );
        }
        // The drain waits for known stops before taking this object's lock. Stops can
        // publish during state_of: check their live intents under the machine lock.
        // Release it before staging so staging never delays a stop.
        let machine_admission = self.admission(&context.machine_id);
        let admission = machine_admission.read().await;
        if let Some(refused) = self.owed_stop_refusal(&object, &context, ledger) {
            return refused;
        }
        drop(admission);
        {
            let mut claims = self.0.claims.lock().unwrap();
            if !claims.accepts(&context) {
                return runtime_conflict();
            }
            if !claims.claim(&proposed) {
                return other_subject();
            }
        }
        // Only a completed erasure can release this generation. An
        // archived failure permits a fresh purge, never a start by itself.
        let mut release = None;
        if name == "start-instance.v1"
            && let Some(dir) = self.0.backend.erasure_directory()
        {
            let row = match erasure_row(&dir, &object) {
                Ok(row) => row,
                Err(_) => return ledger_conflict(),
            };
            if let Some(row) = row {
                let prior = &row.intent;
                if row.partial_effect.is_some()
                    || prior["input"]["instance"] == context.instance
                    || prior["provider"] != context.provider
                    || prior["input"]["runtimeIdentity"] != context.runtime_identity
                    || prior["input"]["machine"] != context.machine_id
                    || checked_receipt(&dir, prior).is_err()
                    || !matches!(
                        self.0.backend.storage_generation(&context, &object).await,
                        Ok(None)
                    )
                {
                    return ledger_conflict();
                }
                release = Some(dir);
            }
        }
        if let Some(old_gate) = slot.gate.lock().await.take() {
            old_gate.close().await;
        }
        let (cancel, serial) = {
            let mut flight = slot.flight.lock().unwrap();
            if flight.epochs[&key] != epoch || self.0.shutdown.is_cancelled() {
                return refusal(
                    "failed",
                    Cause::Stop,
                    "Start canceled by stop (INST-005). Confirm the end before a fresh start.",
                );
            }
            flight.cancel.cancel();
            flight.serial += 1;
            flight.active = Some(key.clone());
            flight.cancel = CancellationToken::new();
            (flight.cancel.clone(), flight.serial)
        };
        let lifetime = self.0.options.max_lifetime;
        let deadline = cancel.clone();
        tokio::spawn(async move {
            tokio::select! { _=deadline.cancelled()=>{}, _=tokio::time::sleep(lifetime)=>deadline.cancel() }
        });
        if G::VERIFY_CREDENTIALS
            && crate::gate::identity::check(&object, &recipients.gate, &recipients.workload)
                .is_err()
        {
            cancel.cancel();
            return refusal(
                "failed",
                Cause::Identity,
                "Invalid Instance credentials (IFC-057). Check the subject, leaf and audience.",
            );
        }
        let mut record = candidate(&object, &context);
        if self.0.store.save(&record).await.is_err() {
            cancel.cancel();
            return refusal(
                "failed",
                Cause::Ledger,
                "Cannot persist start intent (INST-004). Restore ledger writes before starting.",
            );
        }
        slot.remember(&record);
        let staged = match self.0.backend.stage(&context, &input, &cancel).await {
            Ok(staged) => staged,
            Err(error) => {
                let reason = error.message();
                cancel.cancel();
                save_end(self.0.store.as_ref(), &mut record, Some(&slot)).await;
                let message = format!(
                    "Staging failed (INST-003). {}Check the selected program and provider settings.",
                    reason.map_or(String::new(), |r| format!("{r} "))
                );
                return refusal("failed", Cause::Stage, &message);
            }
        };
        // A stop may have been published during staging. Re-read under admission and
        // hold through start only; failed_start itself needs the machine's write lock.
        let admission = machine_admission.read().await;
        let refused = match self.ledger().await {
            Ok(Some(ledger)) => self.owed_stop_refusal(&object, &context, ledger),
            _ => Some(refusal(
                "unknown",
                Cause::Ledger,
                "Cannot read the ledger (INST-005). Restore the ledger and reconcile stops.",
            )),
        };
        if let Some(refused) = refused {
            cancel.cancel();
            drop(admission);
            drop(staged);
            save_end(self.0.store.as_ref(), &mut record, Some(&slot)).await;
            return refused;
        }
        if cancel.is_cancelled() {
            // Launch was never entered: as for a refused admission, only the write remains.
            drop(admission);
            drop(staged);
            save_end(self.0.store.as_ref(), &mut record, Some(&slot)).await;
            return refusal(
                "failed",
                Cause::Stop,
                "Start canceled before launch (INST-004). Nothing was launched. Use a fresh Instance ID.",
            );
        }
        // The slot still excludes erasure. All checks and the durable
        // start intent must precede release, including cancellation above.
        if let Some(dir) = release
            && release_erasure(&dir, &object).is_err()
        {
            cancel.cancel();
            drop(admission);
            drop(staged);
            save_end(self.0.store.as_ref(), &mut record, Some(&slot)).await;
            return ledger_conflict();
        }
        let started = self
            .0
            .backend
            .start(&context, &object, staged, &cancel, lifetime)
            .await;
        drop(admission);
        let mut channel = match started {
            Ok(channel) => channel,
            Err(StartFailed { reason, cleanup }) => {
                let reason = reason.message();
                if cleanup == Cleanup::Absent {
                    // The backend proved the tuple empty: only the final write remains.
                    slot.flight.lock().unwrap().cancel.cancel();
                    let saved = save_end(self.0.store.as_ref(), &mut record, Some(&slot)).await;
                    return start_failure_policy(saved.result.is_ok(), Cause::Start, reason);
                }
                return self.failed_start(record, &slot, Cause::Start, reason).await;
            }
        };
        if cancel.is_cancelled() {
            drop(channel);
            return self.failed_start(record, &slot, Cause::Start, None).await;
        }
        let delivered = tokio::select! {
            _=cancel.cancelled()=>false,
            result=self.0.backend.deliver(&mut channel,&recipients.workload)=>result.is_ok()
        };
        if !delivered {
            drop(channel);
            return self
                .failed_start(
                    record,
                    &slot,
                    Cause::Delivery,
                    Some("Private launch delivery failed (IFC-057). Check the private stream."),
                )
                .await;
        }
        let ended = CancellationToken::new();
        let observed = Box::new(Observed {
            channel,
            ended: ended.clone(),
        });
        let gate = match self.0.gate.open(observed, &recipients.gate, &cancel).await {
            Ok(gate) => gate,
            Err(_) => return self.failed_start(record, &slot, Cause::Start, None).await,
        };
        let url = gate.url();
        let reply =
            json!({"instance":context.instance,"state":"running","existing":false,"url":url});
        if cancel.is_cancelled()
            || !schemas::valid(&name, "outputSchema", &reply)
            || sensitive_url(&url, &recipients)
        {
            gate.close().await;
            return self.failed_start(record, &slot, Cause::Start, None).await;
        }
        record.state = RunState::Running;
        if self.0.store.save(&record).await.is_err() || cancel.is_cancelled() {
            gate.close().await;
            return self.failed_start(record, &slot, Cause::Start, None).await;
        }
        *slot.gate.lock().await = Some(gate.clone());
        let server = self.clone();
        let slot_for_task = slot.clone();
        tokio::spawn(async move {
            lifetime_policy(gate.as_ref(), &ended, &cancel).await;
            let _guard = slot_for_task.operation.lock().await;
            gate.close().await;
            if slot_for_task.flight.lock().unwrap().serial == serial {
                cancel.cancel();
                slot_for_task.gate.lock().await.take();
            }
            // Keys are per Instance: this tuple's cleanup cannot reach a successor. A stop,
            // drain or shutdown that already proved the end leaves nothing to do here.
            // Stop with the newest context a call has given since the run started, never the
            // one captured when it started (order 124, decision 1).
            let mut record = record;
            slot_for_task.refresh(&mut record, None);
            let _ = server.cleanup(record, &slot_for_task).await;
            debug_assert!(!implicit_restart_policy());
        });
        answer("succeeded", Some(reply), "Instance started")
    }
    async fn failed_start(
        &self,
        record: RunRecord,
        slot: &Slot,
        cause: Cause,
        reason: Option<&str>,
    ) -> CallToolResult {
        slot.flight.lock().unwrap().cancel.cancel();
        start_failure_policy(self.cleanup(record, slot).await.is_ok(), cause, reason)
    }
    fn call_records(
        &self,
        object: &str,
        context: &CallContext,
        records: Vec<RunRecord>,
    ) -> Vec<RunRecord> {
        let slot = self.slot(object);
        let records = combine(slot.pending(), records);
        let mut records = combine(records, slot.records(object));
        for record in &mut records {
            slot.read_end(record);
            slot.refresh(record, Some(context));
        }
        // A probe has no cleanup obligation. Remember only a committed intent or a
        // matching ledger entry, never the tuple supplied for a speculative lookup.
        combine(records, vec![candidate(object, context)])
    }
    // Stopped proves that the run cannot return. A remaining backend unit (for
    // example an exited container) still needs removal. A speculative probe of a
    // new ID, or an interrupted start, is not a previously running Instance.
    async fn observed_end(&self, slot: &Slot, record: &RunRecord, presence: Cleanup) {
        if record.state != RunState::Running || record.owed_stop || presence != Cleanup::Absent {
            return;
        }
        save_end(self.0.store.as_ref(), &mut record.clone(), Some(slot)).await;
    }
    async fn state_of<'a>(
        &self,
        records: &'a [RunRecord],
        slot: &Slot,
    ) -> (RunState, Option<&'a RunRecord>) {
        let mut live = None;
        for r in records {
            if r.owed_stop {
                return (RunState::Unknown, None);
            }
            if r.state == RunState::Stopped {
                continue;
            }
            match self.0.backend.observe(&r.context, &r.object).await {
                Ok(Observation {
                    state: RunState::Stopped,
                    presence,
                    ..
                }) => self.observed_end(slot, r, presence).await,
                Ok(Observation {
                    state: RunState::Running,
                    ..
                }) if live.is_none() => live = Some(r),
                _ => return (RunState::Unknown, None),
            }
        }
        (
            if live.is_some() {
                RunState::Running
            } else {
                RunState::Stopped
            },
            live,
        )
    }
    async fn inspect(
        &self,
        object: &str,
        context: &CallContext,
        slot: &Slot,
        ledger: Option<Vec<RunRecord>>,
    ) -> CallToolResult {
        let key = context.key();
        let mut observation = Observation::from(RunState::Unknown);
        let mut ended = None;
        if let Some(ledger) = ledger {
            let target = candidate(object, context);
            if let Some(mut r) = combine(slot.pending(), ledger)
                .into_iter()
                .find(|r| r.same_run(&target))
            {
                slot.read_end(&r);
                slot.refresh(&mut r, Some(context));
                if !slot.needs_drain(&r) {
                    observation = if r.state == RunState::Stopped {
                        slot.terminal
                            .lock()
                            .unwrap()
                            .get(&key)
                            .cloned()
                            .unwrap_or_else(|| RunState::Stopped.into())
                    } else {
                        self.0
                            .backend
                            .observe(&r.context, object)
                            .await
                            .unwrap_or_else(|_| RunState::Unknown.into())
                    };
                    if observation.state == RunState::Stopped && r.state == RunState::Running {
                        ended = Some(r);
                    }
                }
            }
        }
        let state = observation.state;
        let mut outputs =
            json!({"instance":context.instance,"state":state,"source":context.provider});
        if let Some(id) = &observation.provider_id {
            if id.is_empty()
                || id.len() > 128
                || !id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_:.".contains(&b))
            {
                return invalid_observation();
            }
            outputs["providerId"] = json!(id);
        }
        if let Some(terminal) = &observation.terminal {
            if state != RunState::Stopped {
                return invalid_observation();
            }
            outputs
                .as_object_mut()
                .unwrap()
                .extend(json!(terminal).as_object().unwrap().clone());
        }
        if state != RunState::Stopped
            && slot.active(&key)
            && let Some(gate) = slot.gate.lock().await.as_ref()
        {
            outputs["url"] = json!(gate.url());
        }
        {
            let mut times = slot.observed.lock().unwrap();
            if state != RunState::Unknown {
                times.insert(key.clone(), timestamp());
            }
            if let Some(time) = times.get(&key) {
                outputs["observedAt"] = json!(time);
            }
        }
        if !schemas::valid("inspect-instance.v1", "outputSchema", &outputs) {
            return invalid_observation();
        }
        if let Some(record) = ended {
            // Keep typed terminal facts for a repeated inspection, never in the ledger.
            self.observed_end(slot, &record, observation.presence).await;
            slot.terminal.lock().unwrap().insert(key, observation);
        }
        answer("succeeded", Some(outputs), "Instance inspected")
    }
    async fn stop_object(
        &self,
        object: &str,
        context: &CallContext,
        slot: &Slot,
        ledger: Option<Vec<RunRecord>>,
    ) -> CallToolResult {
        let target = candidate(object, context);
        // Only this tuple's own evidence decides the answer, never another tuple's drain.
        let readable = ledger.is_some();
        let ledger = ledger.unwrap_or_default();
        if slot.active(&context.key())
            && let Some(gate) = slot.gate.lock().await.take()
        {
            gate.close().await;
        }
        let stopped = self
            .reconcile(slot, target.clone(), &ledger)
            .await
            .result
            .is_ok();
        let state = if !readable || slot.end(&target) == Some(End::SavePending) {
            "unknown"
        } else if stopped {
            "stopped"
        } else {
            "owed"
        };
        answer(
            if state == "stopped" {
                "succeeded"
            } else {
                "unknown"
            },
            Some(json!({"instance":context.instance,"state":state})),
            if state == "stopped" {
                "Instance stopped"
            } else {
                "Stop could not be confirmed and persisted (INST-005). Inspect the Instance and reconcile the stop."
            },
        )
    }
}
fn deferred() -> CallToolResult {
    answer(
        "unknown",
        None,
        "Instance correlation is uncertain (INST-008). Check the committed IDs.",
    )
}
// The backend's observation breaks the operation's output rules, so nothing is reported.
fn invalid_observation() -> CallToolResult {
    answer(
        "unknown",
        None,
        "Invalid provider observation (IFC-055). Check the provider's backend, then inspect again.",
    )
}
fn sensitive_values(input: &Recipients) -> impl Iterator<Item = &str> {
    input
        .workload
        .files
        .values()
        .chain(input.gate.files.values())
        .map(String::as_str)
        .filter(|s| !s.is_empty())
}
fn sensitive_url(url: &str, input: &Recipients) -> bool {
    sensitive_values(input).any(|v| url.contains(v))
}
impl<B: RuntimeBackend, S: StateStore, G: Gate> ServerHandler for Handler<B, S, G> {
    fn get_info(&self) -> ServerConfig {
        let mut extension = json!({"revision":"v0"});
        if self.0.0.backend.erasure_directory().is_some() {
            extension["resourceErasure"] = json!("v1")
        }
        serde_json::from_value(json!({"protocolVersion":"2026-07-28","serverInfo":{"name":"runtime-provider-kit","version":env!("CARGO_PKG_VERSION")},"capabilities":{"tools":{},"extensions":{names::extension():extension}}})).unwrap()
    }
    async fn discover(
        &self,
        _: RequestContext<RoleServer>,
    ) -> std::result::Result<DiscoverResult, ErrorData> {
        Ok(DiscoverResult::from_server_info(
            self.supported_protocol_versions().into_owned(),
            self.get_info(),
        )
        .with_cache_scope(CacheScope::Private))
    }
    async fn list_tools(
        &self,
        _: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> std::result::Result<ListToolsResult, ErrorData> {
        let optional = self
            .0
            .0
            .backend
            .erasure_directory()
            .map(|_| "erase-resource.v1");
        let tools = schemas::OPERATIONS.into_iter().chain(optional).map(|name| {
            serde_json::from_value(json!({
                "name":name,"annotations":{"destructiveHint":schemas::COPIES["operations"][name]["destroysData"]},
                "description":format!("Runtime provider {name}"),
                "inputSchema":schemas::schema(name,"inputSchema").unwrap(),
                "outputSchema":schemas::schema(name,"outputSchema").unwrap()
            })).unwrap()
        }).collect();
        Ok(ListToolsResult::with_all_items(tools))
    }
    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        request_context: RequestContext<RoleServer>,
    ) -> std::result::Result<CallToolResponse, ErrorData> {
        let (request, meta) = if let Some(private) = request_context
            .extensions
            .get::<crate::transport::PrivateCall>()
        {
            (
                private.params.clone(),
                serde_json::to_value(&private.meta).unwrap_or(Value::Null),
            )
        } else {
            (
                request,
                serde_json::to_value(request_context.meta).unwrap_or(Value::Null),
            )
        };
        if meta["io.modelcontextprotocol/clientCapabilities"]["extensions"][names::extension()]["revision"]
            != "v0"
        {
            return Err(serde_json::from_value(json!({"code":-32021,"message":"Missing required client capability (IFC-008). Declare implementation-interface v0.","data":{"requiredCapabilities":{"extensions":{names::extension():{"revision":"v0"}}}}})).unwrap());
        }
        let name = request.name.to_string();
        let args = Value::Object(request.arguments.unwrap_or_default());
        if name == "erase-resource.v1"
            && self.0.0.backend.erasure_directory().is_some()
            && meta["io.modelcontextprotocol/clientCapabilities"]["extensions"][names::extension()]
                ["resourceErasure"]
                == "v1"
        {
            return Ok(match self.0.erase(&args,&meta).await {
                Ok(result)=>result,
                Err(_)=>refusal("unknown",Cause::Ledger,"Cannot confirm erasure (LIF-035). Verify the original volume, mounts and ledger.")
            }.into());
        }
        if !self.0.supports_operation(&name) {
            return Ok(invalid_call_policy(
                "Unknown provider operation (IFC-055). Select a tool advertised by this provider.",
            )
            .into());
        }
        if !schemas::valid(&name, "inputSchema", &args) {
            return Ok(invalid_call_policy("Arguments do not match the operation schema (IFC-055). Supply the required fields, including the Instance, object and Machine IDs and runtimeIdentity for Instance calls.").into());
        }
        if name == "start-instance.v1"
            && args.get("archive").is_some()
            && let Err(reason) =
                check_packaged_program(&args["item"], args["program"].as_str().unwrap_or(""))
        {
            return Ok(invalid_call_policy(reason).into());
        }
        let Some(context) = context_from(&meta, &args, &name) else {
            return Ok(
                refusal("failed",Cause::Metadata,"Malformed provider metadata (IFC-055). Supply the provider object, current config, revision and qualified operation.").into(),
            );
        };
        if name == "list-machines.v1" {
            return Ok(answer(
                "succeeded",
                Some(json!({"machines":[]})),
                "No reported Machines",
            )
            .into());
        }
        // An MCP caller dropping its wait cannot drop an in-flight start future. The owned
        // task finishes or cooperatively cancels, and stop waits for it to quiesce.
        let server = self.0.clone();
        let task = tokio::spawn(async move { server.execute(name, args, context).await });
        Ok(task
            .await
            .unwrap_or_else(|_| answer("unknown", None, "Provider task ended unexpectedly (OPS-007). Inspect this Instance before further work."))
            .into())
    }
}

#[cfg(test)]
mod refresh_tests {
    use super::*;
    use std::sync::{Arc, Barrier};

    fn context(revision: &str) -> CallContext {
        CallContext {
            provider: "p".into(),
            instance: "i".into(),
            machine_id: "lab-host".into(),
            runtime_identity: "runtime".into(),
            config: serde_json::json!({"revision": revision}),
            revision: revision.to_string(),
            machine: Machine {
                hostname: "lab-host".to_string(),
                labels: BTreeMap::new(),
            },
        }
    }

    fn record(revision: &str) -> RunRecord {
        RunRecord {
            object: "object-a".to_string(),
            context: context(revision),
            state: RunState::Running,
            owed_stop: true,
        }
    }

    // A refresh without a call (an interval drain) that has copied r1 must never write r1 back
    // over the r2 that a live call installed meanwhile. Whatever the interleaving of the two
    // refreshes, the held context ends at r2, and so does every record refreshed after it.
    #[test]
    fn interval_refresh_never_writes_back_an_older_context() {
        for _ in 0..2000 {
            let slot = Arc::new(Slot::default());
            slot.remember(&record("r1"));
            let barrier = Arc::new(Barrier::new(2));
            let interval = {
                let (slot, barrier) = (slot.clone(), barrier.clone());
                std::thread::spawn(move || {
                    let mut stale = record("r1");
                    barrier.wait();
                    slot.refresh(&mut stale, None);
                })
            };
            let call = {
                let (slot, barrier) = (slot.clone(), barrier.clone());
                std::thread::spawn(move || {
                    let mut live = record("r1");
                    barrier.wait();
                    slot.refresh(&mut live, Some(&context("r2")));
                })
            };
            interval.join().unwrap();
            call.join().unwrap();
            let held = slot
                .contexts
                .lock()
                .unwrap()
                .get(&context("0").key())
                .cloned()
                .unwrap();
            assert_eq!(held.revision, "r2");
            let mut later = record("r1");
            slot.refresh(&mut later, None);
            assert_eq!(later.context.revision, "r2");
        }
    }

    #[test]
    fn contended_interval_refreshes_never_regress_a_live_context() {
        let slot = Arc::new(Slot::default());
        slot.remember(&record("0"));
        let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let intervals: Vec<_> = (0..3)
            .map(|_| {
                let (slot, done) = (slot.clone(), done.clone());
                std::thread::spawn(move || {
                    while !done.load(std::sync::atomic::Ordering::Relaxed) {
                        slot.refresh(&mut record("0"), None);
                    }
                })
            })
            .collect();
        let mut regressed = None;
        for n in 1..20000u32 {
            let held = slot
                .contexts
                .lock()
                .unwrap()
                .get(&context("0").key())
                .cloned()
                .unwrap();
            if held.revision != (n - 1).to_string() {
                regressed = Some((n - 1, held.revision));
                break;
            }
            slot.refresh(&mut record("0"), Some(&context(&n.to_string())));
        }
        done.store(true, std::sync::atomic::Ordering::Relaxed);
        for t in intervals {
            t.join().unwrap();
        }
        assert_eq!(regressed, None);
    }
}

#[cfg(test)]
mod cause_tests {
    use super::Cause;

    // The exhaustive match fails to compile for a new cause until it is listed here, where
    // the test below requires IFC-055 to list it, and the role's test requires its wording.
    fn every() -> Vec<Cause> {
        use Cause::*;
        let all = vec![
            Input, Metadata, Command, Package, Archive, Stage, Start, Delivery, Stop, Identity,
            Runtime, Ledger, Subject, Ended,
        ];
        for cause in &all {
            match cause {
                Input | Metadata | Command | Package | Archive | Stage | Start | Delivery
                | Stop | Identity | Runtime | Ledger | Subject | Ended => {}
            }
        }
        all
    }

    #[test]
    fn every_cause_is_a_code_ifc_055_lists() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../spec/interface/implementation.yaml");
        if !path.exists() {
            // A standalone copy of the crate has no specification to compare.
            return;
        }
        let spec = std::fs::read_to_string(path).unwrap();
        let (_, list) = spec
            .split_once("`io.github.shrav-k.conduit/cause` metadata, one of:")
            .expect("IFC-055 lists the cause codes");
        let listed: Vec<_> = list[..list.find('.').unwrap()]
            .split('`')
            .skip(1)
            .step_by(2)
            .collect();
        let codes: Vec<_> = every()
            .into_iter()
            .map(|cause| serde_json::to_value(cause).unwrap())
            .collect();
        assert_eq!(codes, listed);
    }
}

// Never interpret identifiers as paths. An incomplete file blocks repetition.
fn erasure_file(dir: &std::path::Path, kind: &str, id: &str) -> std::path::PathBuf {
    use base64::Engine;
    let digest = ring::digest::digest(&ring::digest::SHA256, id.as_bytes());
    dir.join(format!(
        "{kind}-{}",
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(digest)
    ))
}
fn read_erase(path: &std::path::Path) -> Result<Value> {
    serde_json::from_slice(&std::fs::read(path).map_err(|_| Unavailable)?).map_err(|_| Unavailable)
}

fn erasure_failed(partial: bool) -> CallToolResult {
    erasure_refused(
        partial,
        if partial {
            "Erasure stopped and data may have been removed (LIF-035). Release mounts before a fresh signed purge."
        } else {
            "Erasure refused before removal (LIF-035). Verify ownership, absence of units and release of all mounts."
        },
    )
}

// A refusal before removal in this call. A receipt the ledger already holds
// for the Resource proves an earlier removal, so it is reported explicitly
// with a partial effect instead of a confirmed absence of effect (IFC-055).
struct Stopped {
    partial: bool,
    earlier: Option<Value>,
}

impl Stopped {
    fn new(partial: bool, earlier: Option<Value>) -> Self {
        Self { partial, earlier }
    }
    fn failed(&self) -> CallToolResult {
        match &self.earlier {
            None => erasure_failed(self.partial),
            Some(_) => self.refused(
                "Erasure refused before removal (LIF-035). Verify ownership, absence of units and release of all mounts.",
            ),
        }
    }
    fn refused(&self, message: &str) -> CallToolResult {
        let Some(receipt) = &self.earlier else {
            return erasure_refused(self.partial, message);
        };
        let mut result = erasure_refused(
            true,
            &format!(
                "{message} An earlier receipt confirms that a prior attempt erased this storage."
            ),
        );
        result
            .meta
            .get_or_insert_with(Default::default)
            .insert(names::key("priorErasureReceipt"), receipt.clone());
        result
    }
}

fn erasure_refused(partial: bool, message: &str) -> CallToolResult {
    let mut result = refusal("failed", Cause::Ledger, message);
    result
        .meta
        .get_or_insert_with(Default::default)
        .insert(names::key("partialEffect"), json!(partial));
    result
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ErasureRow {
    intent: Value,
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    superseded: std::collections::BTreeSet<String>,
    // Presence means a definite failure, including false for no effect.
    #[serde(skip_serializing_if = "Option::is_none")]
    partial_effect: Option<bool>,
}

impl ErasureRow {
    fn write(&self, path: &std::path::Path) -> Result<()> {
        persist_erase(
            path,
            &serde_json::to_value(self).map_err(|_| Unavailable)?,
            true,
        )
    }
}

// The latest failure is indexed by Resource for recovery. Move it to
// its own invocation before replacing that index or releasing a completed
// generation. The active Resource row stays in place through this rename.
fn retain_failure(dir: &std::path::Path, object: &str) -> Result<()> {
    let archive = erasure_file(dir, "failed", object);
    if archive.try_exists().map_err(|_| Unavailable)? {
        let prior = read_erase(&archive)?;
        let id = prior["intent"]["invocation"].as_str().ok_or(Unavailable)?;
        std::fs::rename(archive, erasure_file(dir, "failed-invocation", id))
            .and_then(|_| std::fs::File::open(dir)?.sync_all())
            .map_err(|_| Unavailable)?;
    }
    Ok(())
}

fn release_erasure(dir: &std::path::Path, object: &str) -> Result<()> {
    retain_failure(dir, object)?;
    std::fs::remove_file(erasure_file(dir, "resource", object))
        .and_then(|_| std::fs::File::open(dir)?.sync_all())
        .map_err(|_| Unavailable)
}

fn archive_failure(dir: &std::path::Path, object: &str) -> Result<()> {
    retain_failure(dir, object)?;
    std::fs::rename(
        erasure_file(dir, "resource", object),
        erasure_file(dir, "failed", object),
    )
    .and_then(|_| std::fs::File::open(dir)?.sync_all())
    .map_err(|_| Unavailable)
}

fn erasure_row(dir: &std::path::Path, object: &str) -> Result<Option<ErasureRow>> {
    let path = erasure_file(dir, "resource", object);
    let active = path.try_exists().map_err(|_| Unavailable)?;
    let file = if active {
        path
    } else {
        erasure_file(dir, "failed", object)
    };
    if !active && !file.try_exists().map_err(|_| Unavailable)? {
        return Ok(None);
    }
    let raw = read_erase(&file)?;
    // The original ledger stored the unwrapped intent.
    let row: ErasureRow = if raw.get("input").is_some() {
        ErasureRow {
            intent: raw,
            ..Default::default()
        }
    } else {
        serde_json::from_value(raw).map_err(|_| Unavailable)?
    };
    let id = row.intent["invocation"].as_str().ok_or(Unavailable)?;
    if row.intent["input"]["resourceId"] != object
        || row.superseded.contains(id)
        || read_erase(&erasure_file(dir, "invocation", id))? != row.intent
        || !active && row.partial_effect.is_none()
    {
        return Err(Unavailable);
    }
    if active && row.partial_effect.is_some() {
        // Finish a crash between recording the failure and dropping the fence.
        archive_failure(dir, object)?;
    }
    Ok(Some(row))
}

fn checked_receipt(dir: &std::path::Path, intent: &Value) -> Result<Value> {
    let id = intent["invocation"].as_str().ok_or(Unavailable)?;
    let proof = read_erase(&erasure_file(dir, "receipt", id))?;
    let mut expected = intent["input"].clone();
    expected["invocation"] = json!(id);
    expected["erased"] = json!(true);
    if proof.get("verifiedAbsence").is_some() {
        expected["verifiedAbsence"] = json!(true);
    }
    if proof != expected {
        return Err(Unavailable);
    }
    Ok(proof)
}

// The slot serializes row replacements. Invocation bindings and receipts
// are immutable across slots. Publish only whole, synced files.
fn persist_erase(path: &std::path::Path, row: &Value, replace: bool) -> Result<()> {
    use ring::rand::{SecureRandom, SystemRandom};
    use std::io::Write;
    let dir = path.parent().ok_or(Unavailable)?;
    let mut random = [0; 16];
    SystemRandom::new()
        .fill(&mut random)
        .map_err(|_| Unavailable)?;
    let tmp = dir.join(format!(".erase-{:032x}", u128::from_ne_bytes(random)));
    let mut file = std::fs::File::create_new(&tmp).map_err(|_| Unavailable)?;
    let result = (|| {
        file.write_all(row.to_string().as_bytes())?;
        file.sync_all()?;
        if replace {
            std::fs::rename(&tmp, path)?;
        } else {
            std::fs::hard_link(&tmp, path)?;
            std::fs::remove_file(&tmp)?;
        }
        std::fs::File::open(dir)?.sync_all()
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(tmp);
    }
    result.map_err(|_| Unavailable)
}
