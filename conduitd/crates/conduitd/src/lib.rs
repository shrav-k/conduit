//! Durable boundary for the pure core, with an optional owned stdio runner.
mod archive_io;
pub mod author;
pub mod boundary;
pub mod client_api;
#[cfg(test)]
mod client_tests;
pub mod console;
mod custody;
pub mod daemon;
mod daemon_config;
pub mod diagnostics;
pub mod http_bridge;
mod identity;
mod install;
mod machine;
mod pipeline;
use pipeline::{Intent, Publisher, Writer};
pub mod runner;
pub mod server;
pub mod sign_in;
mod store;
pub mod user_config;
pub mod value;
use chrono::{DateTime, SecondsFormat, Utc};
use conduit_controller::{
    Context, Input, RecordFault, State, Transition,
    source::{Delivery as SourceDelivery, Exchange, Plan},
};
pub use identity::RunIdentity;
pub use store::backend::StoreKind;
/// For tests: the test store's selector and readers of either store (V-11s-b).
#[cfg(feature = "store-checks")]
pub use store::checks as store_checks;
pub use store::initialized as store_initialized;

/// D-33: init accepts a missing or empty directory. An interrupted first
/// start can leave the controller's identity there without a committed store.
pub fn initialization_advice(directory: &Path) -> &'static str {
    let fresh = match std::fs::read_dir(directory) {
        Ok(mut entries) => entries.next().is_none(),
        Err(error) => error.kind() == std::io::ErrorKind::NotFound,
    };
    if fresh {
        "run conduitd controller init"
    } else {
        "if the directory is not empty, move it aside first, then run conduitd controller init"
    }
}

/// Install the single TLS crypto provider used by the shell and its tests.
pub fn install_crypto_provider() {
    let _ = rustls::crypto::ring::default_provider().install_default();
}
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::io::Write;
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::time::{Duration, Instant};
#[cfg(test)]
use store::Stored;
use store::{CommitError, Memory, Store};
use uuid::Uuid;

pub type Result<T> = std::result::Result<T, String>;

const ROOT_CLIENT_ID_FILE: &str = "root-client-id";

#[derive(Clone)]
pub struct Config {
    pub max_output_bytes: usize,
    pub max_output_age: Duration,
    pub controller_url: String,
    pub pass_environment: Vec<String>,
    pub initialize_timeout: Duration,
    pub call_timeout: Duration,
    pub guard_ask_timeout: Duration,
    pub stop_grace: Duration,
    pub grace_period: Duration,
    /// The kind of store to open; none: the kind the directory holds (D-36).
    pub store: Option<StoreKind>,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            max_output_bytes: 64 * 1024 * 1024,
            max_output_age: Duration::from_secs(7 * 24 * 60 * 60),
            controller_url: "http://127.0.0.1:3000/mcp".into(),
            pass_environment: Vec::new(),
            initialize_timeout: Duration::from_secs(30),
            call_timeout: Duration::from_secs(120),
            guard_ask_timeout: Duration::from_secs(30),
            stop_grace: Duration::from_secs(10),
            grace_period: Duration::from_secs(30),
            store: None,
        }
    }
}
impl Config {
    /// Read public endpoints and certificate roots without opening/recovering a live store.
    pub fn for_store(directory: &Path) -> Result<Self> {
        Self::read_store(directory, false)
    }

    fn for_context(directory: &Path) -> Result<Self> {
        Self::read_store(directory, true)
    }

    fn warn_unused_listener_files(directory: &Path) {
        if ["controller-https-url.json", "controller-https-roots.pem"]
            .iter()
            .any(|name| directory.join(name).symlink_metadata().is_ok())
        {
            eprintln!(
                "The controller no longer uses controller-https-url.json or controller-https-roots.pem (DL13). These files were kept. You may remove them by hand."
            );
        }
    }

    fn read_store(directory: &Path, require_fixed_url: bool) -> Result<Self> {
        let path = directory.join("controller-url.json");
        let mut config = Self::default();
        if require_fixed_url || path.try_exists().map_err(|e| e.to_string())? {
            let read_url = store::private_read(&path).and_then(|bytes| {
                serde_json::from_slice(&bytes).map_err(|_| "invalid stored controller URL".into())
            });
            config.controller_url = read_url.map_err(|error| {
                if require_fixed_url {
                    format!("cannot read fixed URL file {path:?}: {error}")
                } else {
                    error
                }
            })?;
        }
        Self::warn_unused_listener_files(directory);
        Ok(config)
    }
}

/// Deferred means that an adapter owns the completion and will submit it later.
/// Missing adapters use Missing, which is translated to a core completion/report.
pub enum Execution {
    Complete(Value),
    SetupReport(Value),
    Deferred,
    Missing,
    Done,
}

pub trait Executor: Send + Sync {
    /// Only the built-in Runner can defer handoff until the wire lock.
    #[doc(hidden)]
    fn machine_dispatch(&self) -> Option<runner::MachineDispatch<'_>> {
        None
    }
    /// Live Instances whose launch consumed this Resource. The runner
    /// retains Resource IDs only, never values or their fingerprints.
    fn private_holders(&self, _resource: &str) -> Vec<String> {
        Vec::new()
    }

    /// A single private delivery. Never forward its completion to a task,
    /// waiter, log or general-purpose completion handler.
    fn private_dispatch(
        &self,
        _call: crate::runner::PrivateCall<'_>,
    ) -> crate::runner::PrivateAnswer {
        crate::runner::PrivateAnswer::Unavailable
    }

    fn dispatch(&self, _intent: &Value) -> Result<Execution> {
        Ok(Execution::Missing)
    }
    fn refresh_tools_and_call(&self, _intent: &Value) -> Result<Execution> {
        Ok(Execution::Missing)
    }
    fn builtin_runner(
        &self,
        _intent: &Value,
        _identity: Option<&RunIdentity>,
    ) -> Result<Execution> {
        Ok(Execution::Missing)
    }
    fn fetch_package(&self, _plan: &Plan) -> SourceDelivery {
        SourceDelivery::NotSent
    }
    fn provider_call(&self, _intent: &Value, _identity: Option<&RunIdentity>) -> Result<Execution> {
        Ok(Execution::Missing)
    }
    // Cancellation intents are notifications for already-ended invocations, with no core
    // completion input. The defaults explicitly acknowledge that no transport exists.
    fn cancel(&self, _intent: &Value) -> Result<Execution> {
        Ok(Execution::Done)
    }
    fn cancel_setup_parts(&self, _intent: &Value) -> Result<Execution> {
        Ok(Execution::Done)
    }
    fn guard_asks_started(&self, _asks: &[Value]) -> Result<()> {
        Ok(())
    }
    fn tools_changed(&self, _notifications: &[Value]) -> Result<()> {
        Ok(())
    }
}
pub struct MissingExecutor;
impl Executor for MissingExecutor {}

#[derive(Default)]
struct ReplyCell {
    value: Mutex<Option<Result<Value>>>,
    changed: Condvar,
}

impl ReplyCell {
    fn finish(&self, reply: Result<Value>) {
        // A poisoned lock is already an error for both kinds of waiter. Wake them either way.
        if let Ok(mut value) = self.value.lock() {
            *value = Some(reply);
        }
        self.changed.notify_all();
    }
}

/// An internal wait handle, never a successful pending MCP result.
pub struct Ticket {
    invocation: Option<String>,
    cell: Arc<ReplyCell>,
}
impl Ticket {
    pub fn invocation(&self) -> Option<&str> {
        self.invocation.as_deref()
    }
    pub fn try_reply(&self) -> Result<Option<Value>> {
        self.cell
            .value
            .lock()
            .map_err(|_| "reply lock poisoned")?
            .clone()
            .transpose()
    }
    pub fn wait(&self) -> Result<Value> {
        let mut value = self.cell.value.lock().map_err(|_| "reply lock poisoned")?;
        while value.is_none() {
            value = self
                .cell
                .changed
                .wait(value)
                .map_err(|_| "reply lock poisoned")?;
        }
        value.clone().unwrap()
    }
}

type Attempt = (String, u64);

mod reservation;
use conduit_controller::Delivery;
use reservation::{Permit, Reservations, Unsent};

fn dispatch_key(intent: &Value) -> Option<Attempt> {
    matches!(
        intent["kind"].as_str(),
        Some("dispatch" | "resource-erasure")
    )
    .then_some(())?;
    Some((
        intent["invocation"].as_str()?.to_owned(),
        intent["attempt"].as_u64()?,
    ))
}

impl Writer {
    fn publish(&mut self, replies: &[conduit_controller::RequestReply]) {
        for ended in replies {
            if let Some(cells) = self
                .waiters
                .remove(&(ended.invocation.clone(), ended.attempt))
            {
                for cell in cells.iter().filter_map(Weak::upgrade) {
                    cell.finish(Ok(ended.reply.clone()));
                }
            }
        }
    }
}

fn micros(duration: Duration) -> u64 {
    duration.as_micros().min(u64::MAX as u128) as u64
}

#[derive(Default)]
struct CommitMeasures {
    state_bytes: usize,
    written_bytes: usize,
    writes: u64,
    step_time: Duration,
    write_time: Duration,
}
impl CommitMeasures {
    fn written(&mut self, (written, elapsed): (store::backend::Written, Duration)) {
        self.state_bytes = written.state_bytes;
        self.written_bytes += written.written_bytes;
        self.writes += u64::from(written.written_bytes > 0);
        self.write_time += elapsed;
    }
}
struct Committed {
    ticket: Ticket,
    intents: Vec<Intent>,
    notifications: Vec<Value>,
    fault_endings: Option<BTreeSet<String>>,
    guard_asks: Vec<Value>,
}

/// An owned JSON value that may hold a secret's value or text a store reflected. Every
/// string and map key in it is zeroed when it drops, so success, error, cancellation and
/// timeout paths all clear it (SEC-017, SEC-026).
///
/// It clears only its own allocations. It cannot reach a copy that another library made
/// while parsing, decoding or serializing, a buffer that the allocator released as it grew,
/// the kernel's pipe buffers, the store program's own memory, or a launch's delivery once
/// the executor holds it. Swap and core dumps are the operating system's. The record and
/// store scans in the tests show what persists, not what memory still holds.
pub(crate) struct Wiped(Value);

impl Wiped {
    pub(crate) fn new(value: Value) -> Self {
        Self(value)
    }

    /// Moves the value out. The guard keeps a null.
    pub(crate) fn take(&mut self) -> Value {
        self.0.take()
    }
}

impl std::ops::Deref for Wiped {
    type Target = Value;
    fn deref(&self) -> &Value {
        &self.0
    }
}

impl std::ops::DerefMut for Wiped {
    fn deref_mut(&mut self) -> &mut Value {
        &mut self.0
    }
}

impl Drop for Wiped {
    fn drop(&mut self) {
        wipe(&mut self.0);
    }
}

/// Zeroes every string and map key in `value` and leaves a null. It walks with its own
/// stack, so a deeply nested reply neither overflows nor drops recursively.
pub(crate) fn wipe(value: &mut Value) {
    use zeroize::Zeroize;
    let mut pending = vec![value.take()];
    while let Some(value) = pending.pop() {
        match value {
            Value::String(mut text) => text.zeroize(),
            Value::Array(items) => pending.extend(items),
            Value::Object(members) => {
                for (mut key, item) in members {
                    key.zeroize();
                    pending.push(item);
                }
            }
            _ => {}
        }
    }
}

#[derive(Debug)]
enum PersistenceError {
    Write(CommitError),
    // D-04: the commit's outcome is unknown; the controller stops, taking no record-fault path.
    Unknown(String),
    Other(String),
}

impl From<&str> for PersistenceError {
    fn from(message: &str) -> Self {
        Self::Other(message.to_owned())
    }
}

impl From<String> for PersistenceError {
    fn from(message: String) -> Self {
        Self::Other(message)
    }
}

impl From<PersistenceError> for String {
    fn from(error: PersistenceError) -> Self {
        match error {
            PersistenceError::Write(error) => error.message,
            PersistenceError::Unknown(message) | PersistenceError::Other(message) => message,
        }
    }
}

pub struct Shell {
    git: machine::egress::Registry,
    receivers: Receivers,
    booted: std::sync::atomic::AtomicBool,
    directory: std::path::PathBuf,
    pub(crate) run_groups: Mutex<Vec<Arc<runner::ProcessGroup>>>,
    writer: Mutex<Writer>,
    installs: archive_io::Installs,
    authority: identity::Authority,
    pub context: Context,
    pub config: Config,
    // D-04: cancelled when a commit's outcome is unknown, so `conduitd run` stops serving.
    pub(crate) outcome_unknown: tokio_util::sync::CancellationToken,
    // Only tests can replace OS evidence; the production entry point always generates it.
    #[cfg(test)]
    evidence: Mutex<VecDeque<Value>>,
    #[cfg(test)]
    retirement_proof: Mutex<Option<client_tests::RetirementProof>>,
    #[cfg(test)]
    scripted_state_bytes: Option<u64>,
    #[cfg(test)]
    output_time: Option<DateTime<Utc>>,
    #[cfg(test)]
    trace: Mutex<Option<tests::Trace>>,
    #[cfg(test)]
    dispatch_fault: Mutex<Option<&'static str>>,
    #[cfg(test)]
    client_file_fault: std::sync::atomic::AtomicBool,
}

fn local_controller_url(address: &str) -> Result<url::Url> {
    let url = url::Url::parse(address).map_err(|_| "invalid controller URL")?;
    let loopback = matches!(url.host(), Some(url::Host::Domain("localhost")))
        || matches!(url.host(), Some(url::Host::Ipv4(ip)) if ip == std::net::Ipv4Addr::LOCALHOST)
        || matches!(url.host(), Some(url::Host::Ipv6(ip)) if ip == std::net::Ipv6Addr::LOCALHOST);
    if url.scheme() != "http"
        || !loopback
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || url.query().is_some()
        || url.path() != "/mcp"
        || url.port_or_known_default() == Some(0)
    {
        return Err(
            "this shell requires an HTTP controller address at 127.0.0.1, localhost or ::1".into(),
        );
    }
    Ok(url)
}

/// Only the shell may attach a receiver. No capability or value is
/// obtained from configuration, a request, or restored controller state.
#[derive(Default)]
struct Receivers {
    own_launch: Option<fn(&str)>,
    // SEC-010: the consumer's enforcer, which takes a credential in custody.
    // Production registers none (V-17a S4); only this crate's unit tests do.
    credential: Option<fn(custody::Credential)>,
}

/// Unit tests only: the consumer's enforcer is never registered from a
/// feature that integration builds enable (V-17a S4).
#[cfg(test)]
impl Shell {
    pub(crate) fn credential_receiver(&mut self, receive: fn(custody::Credential)) {
        self.receivers.credential = Some(receive);
        self.context.credential_enforcer = true;
    }

    /// The controller still decides as if an enforcer were registered, so
    /// only the shell's own registry check can stop the read.
    pub(crate) fn unregister_credential_receiver(&mut self) {
        self.receivers.credential = None;
    }

    pub(crate) fn staged_credentials(&self) -> usize {
        self.writer.lock().unwrap().staged.len()
    }
}

impl Receivers {
    /// Require this read's own successful end for the qualified core operation.
    fn succeeded(records: &[Value], id: &str, core: &str) -> bool {
        let operation = format!("{core}#get-secret.v1");
        records.iter().any(|r| {
            r["type"] == "request-ended"
                && r["data"]["invocation"] == id
                && r["data"]["outcome"] == "succeeded"
                && r["data"]["operation"] == operation
        })
    }

    /// The receiver a secret read's value would go to is registered: the
    /// launch receiver for an object's own secret, the consumer's enforcer for
    /// a credential.
    fn serves(&self, read: &Value) -> bool {
        if read["secret_read"].get("credential").is_some() {
            self.credential.is_some()
        } else {
            self.own_launch.is_some()
        }
    }
}

impl Shell {
    pub fn open(directory: &Path, context: Context, config: Config) -> Result<Self> {
        Self::open_with_role(directory, context, config, None)
    }

    pub fn open_with_role(
        directory: &Path,
        context: Context,
        config: Config,
        role: Option<&Path>,
    ) -> Result<Self> {
        let started = Instant::now();
        // DL2/DL13: Store hands its one parsed committed snapshot to identity and recovery.
        local_controller_url(&config.controller_url)?;
        let (backend, marker) = store::chosen(directory, config.store)?;
        let store = Store::open(directory, backend, marker)?;
        let present = store.has_commit()?;
        // Only the daemon owns a local client endpoint. Never recover a
        // half-founded installation as a usable shell.
        match &store.snapshot()?.trust {
            conduit_controller::authority::Trust::Empty=>(),
            conduit_controller::authority::Trust::Active(_) if role.is_some()=>(),
            _=>return Err("IFC-061: this store requires the admitted-client listener. The legacy shell cannot open it.".into()),
        }
        if role.is_some() {
            let state = store.snapshot()?;
            if state.started {
                machine::Computer::stored(&state, &context)?;
            }
        }
        let address = store.directory.join("controller-url.json");
        let address_exists = address.try_exists().map_err(|e| e.to_string())?;
        if address_exists {
            let fixed: String = serde_json::from_slice(&store::private_read(&address)?)
                .map_err(|_| "invalid stored controller URL")?;
            if fixed != config.controller_url {
                return Err(
                    "controller address differs from the store's fixed token audience".into(),
                );
            }
        }
        Config::warn_unused_listener_files(&store.directory);
        if !address_exists {
            store::atomic_write(
                &store.directory,
                "controller-url.json",
                &serde_json::to_vec(&config.controller_url).map_err(|e| e.to_string())?,
            )?;
        }
        let authority = identity::Authority::open(&store)?;
        // Check every attachment under the writer lock. Accept before recovery
        // or, for a new store, before committing a validated first start.
        let mut creation_fence = None;
        if let Some(path) = role {
            let mut fence = machine::Fence::new(path, authority.trust_domain())?;
            fence.preflight(store.epoch())?;
            if present {
                fence.accept(store.epoch())?;
            } else {
                creation_fence = Some(fence);
            }
        }
        let mut context = context;
        #[cfg(not(test))]
        let receivers = Receivers::default();
        #[cfg(test)]
        let receivers = Receivers {
            own_launch: if context.own_launch_receiver {
                Some(|_| {})
            } else {
                None
            },
            credential: if context.credential_enforcer {
                Some(drop)
            } else {
                None
            },
        };
        // The controller learns what the shell holds, never what a caller claims.
        context.own_launch_receiver = receivers.own_launch.is_some();
        context.credential_enforcer = receivers.credential.is_some();
        let shell = Self {
            receivers,
            booted: std::sync::atomic::AtomicBool::new(false),
            directory: store.directory.clone(),
            git: Default::default(),
            run_groups: Mutex::new(Vec::new()),
            installs: Default::default(),
            writer: Mutex::new(Writer::new(
                store,
                creation_fence,
                Some(micros(started.elapsed())),
            )),
            authority,
            context,
            config,
            outcome_unknown: tokio_util::sync::CancellationToken::new(),
            #[cfg(test)]
            evidence: Mutex::new(VecDeque::new()),
            #[cfg(test)]
            retirement_proof: Mutex::default(),
            #[cfg(test)]
            scripted_state_bytes: None,
            #[cfg(test)]
            output_time: None,
            #[cfg(test)]
            trace: Mutex::new(None),
            #[cfg(test)]
            dispatch_fault: Mutex::default(),
            #[cfg(test)]
            client_file_fault: std::sync::atomic::AtomicBool::new(false),
        };
        // A read or register can recover requests. Only serving the controller
        // crosses the Instance restart boundary.
        if present {
            let recovered = shell.commit(json!({"kind":"recover"}))?;
            if !recovered.intents.is_empty() {
                return Err("recovery unexpectedly requested external work".into());
            }
        }
        Ok(shell)
    }

    fn client_credential(&self, state: &State, value: &str) -> bool {
        self.authority.is_client_token(value) || client_api::client_material(state, value)
    }

    pub(crate) fn boot(&self) -> Result<()> {
        if self.booted.swap(true, std::sync::atomic::Ordering::AcqRel) {
            return Err("INST-007: this controller has already begun boot. A second boot cannot authorize another restart.".into());
        }
        self.commit(json!({"kind":"controller-boot"}))?;
        self.writer
            .lock()
            .map_err(|_| "writer lock poisoned")?
            .store
            .sweep_run_leftovers();
        Ok(())
    }

    pub fn epoch(&self) -> Result<u64> {
        Ok(self
            .writer
            .lock()
            .map_err(|_| "writer lock poisoned")?
            .store
            .epoch())
    }

    pub fn state(&self) -> Result<Arc<State>> {
        // DL2/DL13: each reader shares the snapshot, including the initial default.
        self.writer
            .lock()
            .map_err(|_| "writer lock poisoned")?
            .store
            .snapshot()
    }

    fn no_commit(&self) -> String {
        format!(
            "{} holds no committed store; only first-start can create it (D-33); nothing was committed; move the directory aside and run conduitd controller init",
            self.directory.display()
        )
    }

    fn committed_state(&self, writer: &Writer) -> Result<Arc<State>> {
        if !writer.store.has_commit()? {
            return Err(self.no_commit());
        }
        writer.store.snapshot()
    }

    /// INST-009: stable, private storage, separate from each run's working directory.
    pub(crate) fn state_directory(&self, object: &str) -> Result<std::path::PathBuf> {
        let writer = self.writer.lock().map_err(|_| "writer lock poisoned")?;
        let state = self.committed_state(&writer)?;
        if !state
            .objects
            .iter()
            .any(|o| o["id"] == object && o.get("spec").is_none())
            || Uuid::parse_str(object).is_err()
        {
            return Err("state directory needs an existing object ID".into());
        }
        let root = writer.store.directory.join("objects");
        store::private_directory(&root)?;
        let path = root.join(object);
        store::private_directory(&path)?;
        Ok(path)
    }

    /// Inputs here are trusted embedding values, never raw consumer wire messages.
    /// Supplied evidence is replaced with shell evidence.
    pub fn begin(&self, input: Value, executor: &dyn Executor) -> Result<Ticket> {
        if input["kind"] == "role-git" {
            return Err("Only the serving machine role may record a git request (REC-002).".into());
        }
        if input["kind"] == "invoke" && input.get("archive").is_some() {
            return Err("Only the selected source can supply an archive (PRV-017). Send the install arguments without evidence.".into());
        }
        let committed = if input["kind"] == "invoke"
            && input["request"]["tool"]
                .as_str()
                .is_some_and(|s| s.ends_with(".install.v1"))
        {
            self.install(input, executor)?
        } else {
            self.commit_input(input, true)?
        };
        self.drive_committed(
            committed.intents,
            committed.notifications,
            committed.guard_asks,
            committed.fault_endings.is_some(),
            executor,
        )?;
        Ok(committed.ticket)
    }
    pub fn submit(&self, input: Value, executor: &dyn Executor) -> Result<Value> {
        self.begin(input, executor)?.wait()
    }
    pub fn complete(
        &self,
        invocation: &str,
        attempt: u64,
        completion: Value,
        executor: &dyn Executor,
    ) -> Result<Ticket> {
        let mut input = json!({"kind":"complete","invocation":invocation,"attempt":attempt});
        input["completion"] = completion;
        self.begin(input, executor)
    }
    pub fn setup_report(
        &self,
        invocation: &str,
        report: Value,
        executor: &dyn Executor,
    ) -> Result<Ticket> {
        self.begin(
            json!({"kind":"setup-report","invocation":invocation,"report":report}),
            executor,
        )
    }
    pub fn verify_token(
        &self,
        token: Option<&str>,
    ) -> Result<conduit_controller::access::Identity> {
        // DL13: revocation checks the object's existence in the last committed State.
        Ok(self
            .authority
            .verify(token, &self.config.controller_url, self.state()?.as_ref()))
    }
    pub fn materialize_identity(&self, descriptor: &Value) -> Result<RunIdentity> {
        // DL2/DL13: identity materialization checks the last committed snapshot.
        let writer = self.writer.lock().map_err(|_| "writer lock poisoned")?;
        self.run_identity(&writer, descriptor)
    }
    fn run_identity(&self, writer: &Writer, descriptor: &Value) -> Result<RunIdentity> {
        let identity = self.authority.materialize(
            &writer.store,
            descriptor,
            Some(&self.config.controller_url),
            self.committed_state(writer)?.as_ref(),
            &self.context,
        )?;
        self.client_token(
            writer,
            descriptor["materializeFor"]
                .as_str()
                .ok_or("missing identity subject")?,
        )?;
        Ok(identity)
    }

    /// DL13/IFC-057: provider runs never receive the own-runner HTTP identity.
    pub fn materialize_provider_identity(&self, descriptor: &Value) -> Result<Option<RunIdentity>> {
        let writer = self.writer.lock().map_err(|_| "writer lock poisoned")?;
        self.provider_identity(&writer, descriptor)
    }
    fn provider_identity(
        &self,
        writer: &Writer,
        descriptor: &Value,
    ) -> Result<Option<RunIdentity>> {
        let state = self.committed_state(writer)?;
        let object = descriptor["materializeFor"]
            .as_str()
            .ok_or("missing identity subject")?;
        // Only a workload can receive a provider identity.
        if state
            .objects
            .iter()
            .any(|o| o["id"] == object && o["kind"] == "Interface" && o["name"] == "root")
        {
            return Err("root cannot receive a provider run's identity (IFC-022, IFC-057)".into());
        }
        self.client_token(writer, object)?;
        let mut identity =
            self.authority
                .materialize(&writer.store, descriptor, None, &state, &self.context)?;
        self.authority
            .add_run_certificate(&mut identity, object, &self.context)?;
        Ok(Some(identity))
    }

    fn client_token(&self, writer: &Writer, object: &str) -> Result<()> {
        // DL13: issue a token only for an object in the last committed State.
        let state = self.committed_state(writer)?;
        let subject = state
            .objects
            .iter()
            .find(|o| {
                o["id"] == object
                    && o.get("spec").is_none()
                    && ["Interface", "Agent", "Resource", "Pool"]
                        .iter()
                        .any(|k| o["kind"] == *k)
            })
            .ok_or("token subject is not an object")?;
        if subject["kind"] == "Interface"
            && !matches!(state.trust, conduit_controller::authority::Trust::Empty)
        {
            return Err(
                "IFC-061: an Interface requires an admitted client on the local socket".into(),
            );
        }
        // Instance identities already have their audience-specific delivery.
        // No client token directory or root alias exists on a founded installation.
        if !matches!(state.trust, conduit_controller::authority::Trust::Empty) {
            return Ok(());
        }
        let directory = writer.store.directory.join("client-tokens");
        store::private_directory(&directory)?;
        let token = self.authority.token(object, &self.config.controller_url)?;
        store::atomic_write(&directory, object, token.as_bytes())?;
        if subject["kind"] == "Interface" && subject["name"] == "root" {
            store::atomic_write(
                &writer.store.directory,
                ROOT_CLIENT_ID_FILE,
                object.as_bytes(),
            )?;
        }
        Ok(())
    }

    pub fn issue_client_token(&self, object: &str) -> Result<()> {
        let writer = self.writer.lock().map_err(|_| "writer lock poisoned")?;
        self.client_token(&writer, object)
    }

    fn transition(&self, state: State, store: &Store, input: Value) -> Result<Transition> {
        self.transition_input((state, Default::default()), store, input, &VecDeque::new())
            .map(|(t, _)| t)
    }

    fn replay_held(
        &self,
        mut state: State,
        held: &VecDeque<RecordFault>,
    ) -> Result<(State, conduit_controller::feed::Batch)> {
        let mut batch = conduit_controller::feed::Batch::default();
        for input in held {
            let mut t = input.step(state, &self.context)?;
            t.feed.prepend(batch);
            batch = t.feed;
            state = t.state;
        }
        Ok((state, batch))
    }

    fn transition_input(
        &self,
        state: (State, conduit_controller::feed::Batch),
        store: &Store,
        input: Value,
        held: &VecDeque<RecordFault>,
    ) -> Result<(Transition, Value)> {
        self.transition_with_source(state, store, input, held, &mut Exchange::Offline)
    }

    fn transition_with_source(
        &self,
        (state, batch): (State, conduit_controller::feed::Batch),
        store: &Store,
        mut input: Value,
        held: &VecDeque<RecordFault>,
        exchange: &mut Exchange,
    ) -> Result<(Transition, Value)> {
        if input["kind"] == "first-start" {
            let epoch = store.epoch();
            if input.get("epoch").is_some_and(|v| v != epoch) {
                return Err("first-start epoch differs from store marker (FST-007). Use the store marker epoch and retry.".into());
            }
            input["epoch"] = json!(epoch);
        }
        if input["kind"] == "first-start"
            && input
                .get("trustDomain")
                .is_some_and(|d| d != self.authority.trust_domain())
        {
            return Err("first-start trustDomain differs from signing authority (FST-007)".into());
        }
        if input["kind"] == "first-start" && input.get("trustDomain").is_none() {
            input["trustDomain"] = json!(self.authority.trust_domain());
        }
        let kind = input["kind"]
            .as_str()
            .ok_or("input needs kind")?
            .to_string();
        let needs_evidence = matches!(
            kind.as_str(),
            "first-start"
                | "register-project"
                | "invoke"
                | "complete"
                | "respond"
                | "sign-in-wait-ended"
                | "guard-ask-deadline"
                | "cancel"
                | "setup-report"
                | "stop"
                | "recover"
                | "controller-boot"
                | "instance-observed"
                | "restart-resource"
                | "role-refused-epoch"
                | "role-provider-stop"
                | "role-git"
                | "builtin-run-stopped"
                | "builtin-secret-provider-exited"
                | "instance-teardown"
                | "access"
                | "submit"
                | "request"
        );
        let time = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
        #[cfg(test)]
        let scripted = if needs_evidence {
            self.evidence
                .lock()
                .map_err(|_| "evidence lock poisoned")?
                .pop_front()
        } else {
            None
        };
        // DL6: retry a consumed State only by rereading the last durable commit.
        let repeated_start = kind == "first-start" && state.started;
        let state_bytes = store.committed_bytes();
        #[cfg(test)]
        let state_bytes = self.scripted_state_bytes.or(state_bytes);
        let mut state = Some((state, batch));
        for supply in [256, 16384] {
            if needs_evidence {
                input["evidence"] = if repeated_start {
                    json!({"time":time,"ids":[]})
                } else {
                    evidence(&kind, &time, supply)?
                };
                #[cfg(test)]
                if let Some(ref scripted) = scripted {
                    input["evidence"] = scripted.clone();
                }
                if kind == "invoke" {
                    input["evidence"]["stateBytes"] = json!(state_bytes);
                }
            }
            if kind == "role-git" {
                let (state, batch) = state.take().unwrap();
                let mut t = conduit_controller::requests::git_record(
                    state,
                    &serde_json::from_value(input["evidence"].clone())
                        .map_err(|e| e.to_string())?,
                    &self.context,
                    serde_json::from_value(input["event"].clone()).map_err(|e| e.to_string())?,
                    serde_json::from_value(input["data"].clone()).map_err(|e| e.to_string())?,
                )?;
                t.feed.prepend(batch);
                return Ok((t, input));
            }
            let parsed: Input = serde_json::from_value(input.clone())
                .map_err(|e| format!("embedding input: {e}"))?;
            let (mut state, batch) = match state.take() {
                Some(state) => state,
                None => self.replay_held(store.read()?.state, held)?,
            };
            // Fence the last cleanup claim under the report writer. A call
            // already sent still owes its receipt, even after substitution.
            if let Input::RoleProviderStop {
                instance,
                outcome: None,
                ..
            } = &parsed
                && let Some(key) = conduit_controller::instances::recorded_key(&state, instance)
                && (key.epoch != store.epoch()
                    || key.runtime.is_none()
                    || key.runtime.as_deref()
                        != conduit_controller::machines::admitted_runtime(&state, &key.machine))
            {
                return Err(
                    "Cleanup binding expired (MCH-026). Inspect the original Machine.".into(),
                );
            }
            if kind == "recover" {
                // Recovery can settle an interrupted stop. Supply current
                // evidence without changing objects on a failed dispatch.
                Store::observe_resource_data_at(&store.directory, &mut state);
            } else {
                store.observe_resource_data(&mut state);
            }
            #[cfg(test)]
            if kind == "invoke"
                && let Some(proof) = self.retirement_proof.lock().unwrap().take()
            {
                state.test_confirmed_interface_retirement = proof.verify(&input["request"], &state);
            }
            match conduit_controller::step_with_source(state, parsed, &self.context, exchange) {
                Ok(mut t) => {
                    t.feed.prepend(batch);
                    return Ok((t, input));
                }
                Err(e) if e.starts_with("exhausted ") && supply == 256 => continue,
                Err(e) => return Err(format!("embedding error: {e}")),
            }
        }
        Err("embedding error: evidence exhausted after retry".into())
    }

    fn persist(
        &self,
        writer: &Writer,
        stored: &mut Memory,
        transition: &mut Transition,
    ) -> std::result::Result<(store::backend::Written, Duration), PersistenceError> {
        let now = Utc::now();
        #[cfg(test)]
        let now = self.output_time.unwrap_or(now);
        let now = now.to_rfc3339_opts(SecondsFormat::Nanos, true);
        stored.output_times.retain(|id, _| {
            transition
                .state
                .invocations
                .iter()
                .any(|v| v["id"] == *id && retained_results(v).next().is_some())
        });
        for v in &transition.state.invocations {
            let id = v["id"].as_str().ok_or("invocation has no ID")?;
            if retained_results(v).next().is_some() {
                // A new successful completion starts an age. Moving an existing result
                // into previous, or restoring it after a refusal, preserves that age.
                let completed = transition.request_replies.iter().any(|r| {
                    r.invocation == id
                        && r.reply["_meta"][format!("{}outcome", self.context.meta_prefix)]
                            == "succeeded"
                });
                if completed || !stored.output_times.contains_key(id) {
                    stored.output_times.insert(id.into(), now.clone());
                }
            }
        }
        // DL2/REC-003/OPS-013: persist records and outcomes before advancing memory.
        let started = Instant::now();
        let written = writer
            .store
            .commit_state(transition, &stored.output_times)
            .map_err(|error| {
                if error.outcome == store::backend::Outcome::Unknown {
                    // Startup and registration can be waiting for a deferred setup before
                    // the server observes cancellation. Refuse every pending attempt here.
                    for cell in writer.waiters.values().flatten().filter_map(Weak::upgrade) {
                        cell.finish(Err(error.message.clone()));
                    }
                    self.outcome_unknown.cancel();
                    PersistenceError::Unknown(error.message)
                } else {
                    PersistenceError::Write(error)
                }
            })?;
        self.git.committed(&transition.state);
        Ok((written, started.elapsed()))
    }

    fn retention(
        &self,
        writer: &Writer,
        stored: &mut Memory,
        measures: &mut CommitMeasures,
    ) -> std::result::Result<(), PersistenceError> {
        let now = Utc::now();
        let mut outputs = Vec::new();
        for v in &stored.state.invocations {
            if retained_results(v).next().is_some() {
                let id = v["id"].as_str().ok_or("invocation has no ID")?;
                let time = stored
                    .output_times
                    .get(id)
                    .ok_or("retained output has no retention timestamp")?;
                let instant = DateTime::parse_from_rfc3339(time)
                    .map_err(|_| "invalid output retention timestamp")?;
                outputs.push((
                    instant,
                    id.to_string(),
                    retained_results(v).try_fold(0, |size, retained| {
                        serde_json::to_vec(retained)
                            .map(|bytes| size + bytes.len())
                            .map_err(|e| e.to_string())
                    })?,
                ));
            }
        }
        outputs.sort();
        let mut total: usize = outputs.iter().map(|v| v.2).sum();
        let mut last: Option<Transition> = None;
        for (time, id, size) in outputs {
            if total > self.config.max_output_bytes
                || now
                    .signed_duration_since(time)
                    .to_std()
                    .is_ok_and(|age| age > self.config.max_output_age)
            {
                // DL10: step in order, then persist all expiries of this check together.
                let state = match last.take() {
                    Some(t) => t.state,
                    None => Arc::unwrap_or_clone(std::mem::take(&mut stored.state)),
                };
                let input = json!({"kind":"expire-outputs","invocation":id});
                let started = Instant::now();
                let t = self.transition(state, &writer.store, input)?;
                measures.step_time += started.elapsed();
                last = Some(t);
                total -= size;
            }
        }
        if let Some(mut t) = last {
            measures.written(self.persist(writer, stored, &mut t)?);
            stored.state = Arc::new(t.state);
        }
        Ok(())
    }

    fn commit(&self, input: Value) -> Result<Committed> {
        // The runner commits discovery under its session lock, before driving the
        // result. Other low-level commits preserve raw embedding errors.
        self.commit_input(input, false)
    }

    fn retry_held(
        &self,
        writer: &mut Writer,
        stored: &mut Memory,
        measures: &mut CommitMeasures,
    ) -> std::result::Result<(), PersistenceError> {
        while let Some(input) = writer.held_records.front() {
            let state = Arc::unwrap_or_clone(std::mem::take(&mut stored.state));
            let started = Instant::now();
            let mut t = input.step(state, &self.context)?;
            measures.step_time += started.elapsed();
            match self.persist(writer, stored, &mut t) {
                Ok(written) => {
                    measures.written(written);
                    writer.held_records.pop_front();
                    stored.state = Arc::new(t.state);
                }
                Err(PersistenceError::Write(error)) => {
                    if error.may_have_landed() {
                        writer.held_records.pop_front();
                    }
                    return Err(PersistenceError::Write(error));
                }
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    /// Serialize the correction with the attempt and any client removal or
    /// closure. This path deliberately does not re-enter post-commit cleanup.
    /// Keep the same immutable decision on a failed write, never a runnable intent.
    fn persist_delivery(
        &self,
        writer: &mut Writer,
        attempt: &Attempt,
        delivery: Delivery,
    ) -> Result<()> {
        self.commit_delivery(writer, attempt, delivery, None)
            .map(|_| ())
    }

    // A workload is authorized only here, on the exact state that will
    // receive its dispatch confirmation. A refusal leaves the permit with
    // the caller for the ordinary unsent completion.
    fn commit_delivery(
        &self,
        writer: &mut Writer,
        (id, n): &Attempt,
        delivery: Delivery,
        workload: Option<&conduit_controller::instances::Key>,
    ) -> Result<Option<conduit_controller::instances::LaunchBlock>> {
        if self.outcome_unknown.is_cancelled() {
            return Err("D-04: store commit outcome unknown".into());
        }
        #[cfg(test)]
        match delivery {
            Delivery::Handed => self.checkpoint("handoff-write")?,
            Delivery::Confirmed => self.checkpoint("confirm-write")?,
            _ => (),
        }
        let mut stored = writer.store.take()?;
        let (mut state, batch) = self.replay_held(
            Arc::unwrap_or_clone(std::mem::take(&mut stored.state)),
            &writer.held_records,
        )?;
        if delivery == Delivery::Handed
            && state
                .invocations
                .iter()
                .any(|v| v["id"] == *id && v.get("erasure").is_some())
        {
            Store::observe_resource_data_at(&writer.store.directory, &mut state);
        }
        if let Some(key) = workload {
            if let Err(block) = conduit_controller::instances::workload(&state, key) {
                return Ok(Some(block));
            }
            if !state.invocations.iter().any(|v| {
                v["id"] == *id
                    && v["attempt"] == *n
                    && v["target"] == key.object
                    && v["state"] == "in-progress"
                    && v.get("guard_wait").is_none()
            }) {
                return Ok(Some(
                    conduit_controller::instances::LaunchBlock::Reservation,
                ));
            }
        }
        let evidence = conduit_controller::Evidence {
            time: Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true),
            ids: (0..(256 + state.invocations.len() * 4))
                .map(|_| Uuid::new_v4().to_string())
                .collect(),
            state_bytes: None,
            revisions: vec![],
            suffixes: vec![],
        };
        let settlement = RecordFault::delivery(evidence, id.clone(), *n, delivery);
        let mut t = settlement.step(state, &self.context)?;
        t.feed.prepend(batch);
        t.state.resource_data.clear();
        t.state.resource_storage.clear();
        if (workload.is_some() || delivery == Delivery::Handed) && t.reply["ignored"] == true {
            return Err("CON-041: dispatch ended before adapter handoff".into());
        }
        match self.persist(writer, &mut stored, &mut t) {
            Ok(_) => {
                writer.held_records.clear();
                stored.state = Arc::new(t.state);
                writer.store.remember(stored);
            }
            Err(PersistenceError::Write(error)) => {
                if error.may_have_landed() {
                    writer.held_records.clear();
                } else if matches!(delivery, Delivery::Handed | Delivery::Confirmed) {
                    // A queued write grants no permission to call the adapter
                    // or the Runner's wire. The owner decides the failure.
                    return Err(error.message);
                } else {
                    writer.held_records.push_back(settlement);
                }
            }
            Err(error) => return Err(error.into()),
        }
        writer.publish(&t.request_replies);
        Ok(None)
    }

    #[cfg(test)]
    fn trip(&self, site: &str) -> bool {
        self.dispatch_fault
            .lock()
            .unwrap()
            .take_if(|s| *s == site)
            .is_some()
    }

    #[cfg(test)]
    fn stop_at(&self, site: &str) -> bool {
        let stopped = self.trip(site);
        if stopped {
            self.submit(json!({"kind":"stop","means":"token"}), &MissingExecutor)
                .unwrap();
        }
        stopped
    }

    #[cfg(test)]
    fn checkpoint(&self, site: &str) -> Result<()> {
        if self.trip(site) {
            return Err(format!("injected dispatch fault at {site}"));
        }
        Ok(())
    }

    fn commit_input(&self, input: Value, fail_closed: bool) -> Result<Committed> {
        self.commit_source(input, fail_closed, &mut Exchange::Offline)
    }

    fn commit_source(
        &self,
        input: Value,
        fail_closed: bool,
        exchange: &mut Exchange,
    ) -> Result<Committed> {
        // An unconditional commit has no permit to lose.
        Ok(self
            .commit_with_exchange(input, fail_closed, None, exchange)?
            .unwrap())
    }

    // Check a still-unclaimed delivery and commit its result under the
    // same lock. A stop or deadline can already have answered the ticket.
    fn commit_if_live(
        &self,
        input: Value,
        fail_closed: bool,
        held: Option<&Permit>,
    ) -> Result<Option<Committed>> {
        self.commit_with_exchange(input, fail_closed, held, &mut Exchange::Offline)
    }

    fn commit_with_exchange(
        &self,
        input: Value,
        fail_closed: bool,
        held: Option<&Permit>,
        exchange: &mut Exchange,
    ) -> Result<Option<Committed>> {
        // A store's completion may carry a private value. Until it is moved out below,
        // every early return clears it.
        let mut input = Wiped::new(input);
        if input["kind"] == "invoke"
            && input["request"]["tool"]
                .as_str()
                .is_some_and(|tool| tool.ends_with(".purge.v1"))
        {
            // REC-004 / PKG-032. Wait outside the writer. Later fetches can
            // settle across a purge using source_requests and the purge gap.
            self.installs.wait_for_pending();
        }
        let mut writer = self.writer.lock().map_err(|_| "writer lock poisoned")?;
        if held.is_some_and(|p| !p.active()) {
            return Ok(None);
        }
        let started = Instant::now();
        let kind = input["kind"].as_str().unwrap_or("").to_string();
        let creating = !writer.store.has_commit()?;
        if creating && kind != "first-start" {
            return Err(self.no_commit());
        }
        let mut measures = CommitMeasures::default();
        // DL2: taking memory leaves the cache empty on every failed step/write.
        let mut stored = writer.store.take()?;
        // Never pass the private string into a transition or a record retry.
        // The closed store output schema requires only its presence and type.
        // A stale or repeated completion of a secret read loses its value too.
        let mut own_value = None;
        let mut credential = None;
        let current_read = (kind == "complete" && input["completion"]["kind"] == "result")
            .then(|| {
                stored
                    .state
                    .invocations
                    .iter()
                    .find(|v| v["id"] == input["invocation"] && v["secret_read"].is_object())
            })
            .flatten()
            .map(|v| {
                let current = v["state"] == "in-progress"
                    && v["attempt"] == input["attempt"]
                    && v["secret_read"]["phase"] == "dispatched";
                (
                    v["id"].as_str().unwrap().to_owned(),
                    current,
                    v["secret_read"].get("credential").is_some(),
                )
            });
        if let Some((ref id, current, for_consumer)) = current_read
            && let Some(slot) = input.pointer_mut("/completion/result/structuredContent/value")
        {
            if let Value::String(text) = slot {
                let value = zeroize::Zeroizing::new(std::mem::take(text));
                if !current {
                    // Dropped here, cleared. The controller settles the stale completion.
                } else if self.client_credential(&stored.state, &value) {
                    // Preserve the wire shape for IFC-009, even for a client token.
                    input["completion"]["kind"] = json!("client-token");
                } else if for_consumer {
                    // Prepare privately before settlement. An incomplete binding or
                    // unusable value must block this start and discard earlier reads.
                    credential = custody::Credential::from_read(&stored.state, id, value);
                    if credential.is_none() {
                        *slot = Value::Null;
                    }
                } else {
                    own_value = Some(value);
                }
            } else {
                // A malformed output may itself hold private strings or keys.
                wipe(slot);
            }
        }
        let previous_asks: BTreeSet<_> = stored
            .state
            .guard_asks
            .values()
            .map(|ask| ask.invocation.clone())
            .collect();
        let discovery = !fail_closed
            && kind == "complete"
            && stored.state.invocations.iter().any(|v| {
                v["id"] == input["invocation"]
                    && v["attempt"] == input["attempt"]
                    && (v["discovery"] == "pending" || v["secret_read"]["phase"] == "discover")
            });
        let covered =
            (fail_closed || discovery) && (kind == "role-git" || RecordFault::covers(&kind));
        // IFC-038: notices read objects only. The State is copied only for a held reader.
        let before = State {
            objects: stored.state.objects.clone(),
            ..State::default()
        };
        let earlier = if creating {
            // Neither a held-record retry nor output expiry can be the first write.
            Ok(())
        } else {
            self.retry_held(&mut writer, &mut stored, &mut measures)
                .and_then(|()| {
                    if kind == "recover" {
                        Ok(())
                    } else {
                        self.retention(&writer, &mut stored, &mut measures)
                    }
                })
        };
        let (state, prewrite_failed) = match earlier {
            Ok(()) => (
                (
                    Arc::unwrap_or_clone(std::mem::take(&mut stored.state)),
                    Default::default(),
                ),
                false,
            ),
            Err(PersistenceError::Write(_)) if covered => {
                stored = writer.store.take()?;
                (
                    self.replay_held(
                        Arc::unwrap_or_clone(std::mem::take(&mut stored.state)),
                        &writer.held_records,
                    )?,
                    true,
                )
            }
            Err(error) => return Err(error.into()),
        };
        let step_started = Instant::now();
        let transition = self.transition_with_source(
            state,
            &writer.store,
            input.take(),
            &writer.held_records,
            exchange,
        );
        measures.step_time += step_started.elapsed();
        let (mut t, input) = if creating {
            let (t, input) =
                transition.map_err(|error| format!("{error}; {}", self.no_commit()))?;
            if !t.state.started || t.reply["started"] != true || !author::succeeded(&t.reply) {
                return Err(format!(
                    "first-start did not initialize the controller (FST-001); {}",
                    self.no_commit()
                ));
            }
            let epoch = writer.store.epoch();
            if let Some(fence) = &mut writer.creation_fence {
                fence.accept(epoch)?;
            }
            (t, input)
        } else {
            transition?
        };
        let mut client_file = None;
        if !prewrite_failed
            && let Some(admission) = t.decisions.iter().find(|d| d.action == "admit-client")
        {
            let client = &admission.facts["client"];
            let write = (|| {
                #[cfg(test)]
                if self
                    .client_file_fault
                    .load(std::sync::atomic::Ordering::SeqCst)
                {
                    return Err("injected admitted client file failure".into());
                }
                let id = client["id"].as_str().ok_or("client ID absent")?;
                let interface = client["interface"]["id"]
                    .as_str()
                    .ok_or("client Interface absent")?;
                let token = self.authority.admitted_client_token(
                    interface,
                    id,
                    &self.config.controller_url,
                )?;
                writer.store.write_admitted_client(id, token.as_bytes())
            })();
            match write {
                Ok(file) => client_file = Some(file),
                Err(_) => conduit_controller::client_file_failed(&mut t, &self.context)?,
            }
        }
        writer.client_files_dirty |= creating
            || kind == "recover"
            || Store::admitted_client_files(&before) != Store::admitted_client_files(&t.state);
        let failed = if prewrite_failed {
            Some(false)
        } else {
            let persisted = (|| {
                if let Some(installed) = t.decisions.iter().find(|d| d.action == "install-archive")
                {
                    let digest = installed.facts["digest"]
                        .as_str()
                        .ok_or("installed archive has no digest")?;
                    let supplied: Vec<u8>;
                    let bytes = if let Exchange::Resume(_, delivery, _) = exchange
                        && let Some(bytes) = delivery.bytes()
                    {
                        bytes
                    } else {
                        supplied = serde::Deserialize::deserialize(
                            &input["archive"]["completion"]["bytes"],
                        )
                        .map_err(|_| "Invalid installed archive evidence (PKG-026)")?;
                        supplied.as_slice()
                    };
                    writer
                        .store
                        .keep_archive(&t.state, digest, bytes)
                        .map_err(|message| {
                            PersistenceError::Write(CommitError::not_landed(message))
                        })?;
                }
                self.persist(&writer, &mut stored, &mut t)
            })();
            match persisted {
                Ok(written) => {
                    measures.written(written);
                    writer.creation_fence = None;
                    None
                }
                Err(error) => {
                    // CLT-001: readback can recover a renamed admission. Its synced file
                    // must stay; reopening sweeps it if the state rename did not survive.
                    if !matches!(&error, PersistenceError::Write(error) if error.may_have_landed())
                        && !matches!(error, PersistenceError::Unknown(_))
                        && let Some(file) = &client_file
                    {
                        file.remove().map_err(|e| e.to_string())?;
                    }
                    match error {
                        PersistenceError::Write(error) if covered => Some(error.may_have_landed()),
                        error => return Err(error.into()),
                    }
                }
            }
        };
        let mut kept_fault = false;
        if let Some(renamed) = failed {
            let readback = if renamed {
                writer.reserve(&t)
            } else {
                Vec::new()
            };
            let recovery = (|| -> Result<_> {
                let fault = if kind == "role-git" {
                    RecordFault::git(
                        serde_json::from_value(input["evidence"].clone())
                            .map_err(|e| e.to_string())?,
                        &t,
                    )?
                } else {
                    let input = serde_json::from_value(input)
                        .map_err(|e| format!("embedding input: {e}"))?;
                    RecordFault::from_trial(input, &t, renamed)?
                };
                drop(t);
                let mut stored = writer.store.take()?;
                let (state, batch) = self.replay_held(
                    Arc::unwrap_or_clone(std::mem::take(&mut stored.state)),
                    &writer.held_records,
                )?;
                let step_started = Instant::now();
                let mut t = fault.step(state, &self.context)?;
                t.feed.prepend(batch);
                measures.step_time += step_started.elapsed();
                match self.persist(&writer, &mut stored, &mut t) {
                    Ok(written) => {
                        measures.written(written);
                        writer.held_records.clear();
                        kept_fault = true;
                    }
                    Err(PersistenceError::Write(error)) => {
                        if error.may_have_landed() {
                            writer.held_records.clear();
                        } else {
                            writer.held_records.push_back(fault);
                        }
                        stored = writer.store.take()?;
                    }
                    Err(error) => return Err(error.into()),
                }
                Ok((stored, t))
            })();
            (stored, t) = match recovery {
                Ok(pair) => pair,
                Err(error) => {
                    self.settle_batch(&mut writer, readback, Unsent::Publication)?;
                    return Err(error);
                }
            };
            own_value = None;
            credential = None;
        }
        let ((ticket, notifications, fault_endings, guard_asks), intents) =
            Publisher::Shell(self).commit(&mut writer, t, failed.is_some(), |writer, t| {
                // INST-009/LIF-035: reconcile only after removal is durable. A directory
                // whose delete fails remains the retry marker, including across restart.
                if failed.is_none() {
                    #[cfg(test)]
                    self.checkpoint("directories")?;
                    writer.store.clean_state_directories(&t.state)?;
                }
                // CLT-003: after a second write failure reconcile against the
                // image actually read back. Keep the retry flag until success.
                if writer.client_files_dirty {
                    #[cfg(test)]
                    self.checkpoint("clients")?;
                    let authoritative = if failed.is_none() || kept_fault {
                        &t.state
                    } else {
                        &stored.state
                    };
                    writer.store.clean_admitted_clients(authoritative)?;
                    writer.client_files_dirty = false;
                }
                #[cfg(test)]
                self.checkpoint("trace")?;
                #[cfg(test)]
                if let Some(trace) = self
                    .trace
                    .lock()
                    .map_err(|_| "trace lock poisoned")?
                    .as_mut()
                {
                    trace(t);
                }
                #[cfg(test)]
                self.checkpoint("bindings")?;
                #[cfg(test)]
                self.checkpoint("pending")?;
                let pending = if t.reply["pending"] == true {
                    let id = t.reply["invocation"]
                        .as_str()
                        .ok_or("pending reply has no invocation")?
                        .to_string();
                    let attempt = t
                        .state
                        .invocations
                        .iter()
                        .find(|v| v["id"] == id)
                        .and_then(|v| v["attempt"].as_u64())
                        .ok_or("pending reply has no request attempt")?;
                    Some((id, attempt))
                } else {
                    None
                };
                // A last expiry write can also return an unknown outcome. Keep all tickets pending
                // through that write. Ordinary expiry errors still allow the durable replies below.
                if failed.is_none() || kept_fault {
                    stored.state = Arc::new(std::mem::take(&mut t.state));
                }
                #[cfg(test)]
                self.checkpoint("expiry")?;
                let retention = if failed.is_none() {
                    self.retention(writer, &mut stored, &mut measures)
                } else {
                    Ok(())
                };
                if let Err(PersistenceError::Unknown(message)) = retention {
                    return Err(message);
                }
                // Only a committed, successful read can reach the registered receiver.
                // A failed write, late completion or classified client value delivers nothing.
                let landed = failed.is_none() && retention.is_ok();
                if let Some((id, true, _)) = current_read
                    && landed
                    && Receivers::succeeded(&t.records, &id, &self.context.core_package)
                {
                    if let Some(credential) = credential {
                        writer.staged.stage(credential);
                    } else if let (Some(receive), Some(value)) = (self.receivers.own_launch, own_value)
                    {
                        receive(&value);
                    }
                }
                // SEC-012/018: an emitted start takes its credentials; a start that
                // cannot proceed destroys them. A failed commit hands nothing.
                writer.staged.settle(
                    &stored.state,
                    &self.context,
                    t.external_intents.iter(),
                    if landed {
                        self.receivers.credential
                    } else {
                        None
                    },
                )?;
                writer.publish(&t.request_replies);
                writer.waiters.retain(|_, cells| {
                    cells.retain(|cell| cell.strong_count() > 0);
                    !cells.is_empty()
                });
                let cell = Arc::new(ReplyCell::default());
                let invocation = if let Some((id, attempt)) = pending {
                    writer
                        .waiters
                        .entry((id.clone(), attempt))
                        .or_default()
                        .push(Arc::downgrade(&cell));
                    Some(id)
                } else {
                    cell.finish(Ok(t.reply.clone()));
                    None
                };
                #[cfg(test)]
                self.checkpoint("reply")?;
                writer.store.turns.observe(&stored.state, &t.input_required);
                for input in std::mem::take(&mut t.input_required) {
                    let attempt = input.attempt;
                    if let Some(cells) = writer.waiters.remove(&(input.invocation.clone(), attempt)) {
                        let value = serde_json::to_value(input).map_err(|e| e.to_string())?;
                        let reply = json!({"inputRequired": value});
                        for cell in cells.iter().filter_map(Weak::upgrade) {
                            cell.finish(Ok(reply.clone()));
                        }
                    }
                }
                retention?;
                #[cfg(test)]
                self.checkpoint("notifications")?;
                let (notifications, guard_asks) = pipeline::notices(&before, &previous_asks, &stored.state, &self.context)?;
                let invocations = stored.state.invocations.len();
                let fault_endings = failed.map(|_| {
                    t.records
                        .iter()
                        .filter(|r| r["type"] == "request-ended")
                        .filter_map(|r| r["data"]["invocation"].as_str().map(str::to_owned))
                        .chain(t.request_replies.iter().map(|r| r.invocation.clone()))
                        .collect()
                });
                writer.store.remember(stored);
                let commit_micros = micros(started.elapsed());
                // These optional measures cannot turn a durable commit into a failure.
                let mut line = json!({
                    "at": Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true),
                    "input": kind,
                    "stateBytes": measures.state_bytes,
                    "writtenBytes": measures.written_bytes,
                    "invocations": invocations,
                    "writes": measures.writes,
                    "stepMicros": micros(measures.step_time),
                    "writeMicros": micros(measures.write_time),
                    "commitMicros": commit_micros,
                });
                if let Some(open_micros) = writer.open_micros.take() {
                    line["openMicros"] = json!(open_micros);
                }
                if writer.unwritten > 0 {
                    line["unwritten"] = json!(writer.unwritten);
                }
                let mut bytes = line.to_string().into_bytes();
                bytes.push(b'\n');
                match store::append_commit_measures(&writer.store.directory, &bytes) {
                    Ok(()) => writer.unwritten = 0,
                    Err(error) => {
                        let _ = writeln!(
                            std::io::stderr(),
                            "conduit: the measures line of a commit of kind {kind} was not appended: {error}"
                        );
                        writer.unwritten = writer.unwritten.saturating_add(1);
                    }
                }
                Ok((Ticket { invocation, cell }, notifications, fault_endings, guard_asks))
            })?;
        Ok(Some(Committed {
            ticket,
            intents,
            notifications,
            fault_endings,
            guard_asks,
        }))
    }

    fn drive_committed(
        &self,
        intents: Vec<Intent>,
        notifications: Vec<Value>,
        guard_asks: Vec<Value>,
        from_record_fault: bool,
        executor: &dyn Executor,
    ) -> Result<()> {
        // Keep ownership of the head until the adapter accepts it. A single
        // exit drains the unoffered suffix, including work born in completions.
        let mut queue = VecDeque::from(intents);
        let mut current = None;
        let result = (|| -> Result<()> {
            let notices = executor.tools_changed(&notifications);
            let timers = executor.guard_asks_started(&guard_asks);
            if !from_record_fault {
                notices?;
                timers?;
            }
            while let Some(Intent {
                permit,
                descriptor: intent,
                from_record_fault,
                ..
            }) = queue.pop_front()
            {
                current = permit;
                if current.as_ref().is_some_and(|p| !p.active()) {
                    // Stop or cancellation already settled this queued attempt.
                    continue;
                }
                #[cfg(test)]
                self.checkpoint("preflight")?;
                // S4: a secret read, including its discovery request, leaves only
                // when its receiver is registered: the launch receiver for an
                // object's own secret (SEC-025), the consumer's enforcer for a
                // credential (SEC-010). Production registers neither.
                let preflight = if intent["kind"] == "dispatch"
                    && self.state()?.invocations.iter().any(|v| {
                        v["id"] == intent["invocation"]
                            && v["secret_read"].is_object()
                            && !self.receivers.serves(v)
                    }) {
                    Some(Execution::Complete(json!({"kind":"no-receiver"})))
                } else {
                    None
                };
                let kind = intent["kind"].as_str().ok_or("intent has no kind")?;
                let run = preflight.is_none()
                    && kind == "builtin-runner"
                    && intent["operation"]
                        .as_str()
                        .is_some_and(|op| self.context.is_run_operation(op));
                // Serialize currency with identity creation. Release the writer
                // before entering any executor, which can call back synchronously.
                let (identity, preflight) = if run {
                    let writer = self.writer.lock().map_err(|_| "writer lock poisoned")?;
                    if let Err(cause) = conduit_controller::instances::current(
                        self.committed_state(&writer)?.as_ref(),
                        &intent,
                    ) {
                        (
                            None,
                            Some(Execution::SetupReport(
                                json!({"kind":"placement-lost","placement":intent["placement"],"cause":cause}),
                            )),
                        )
                    } else {
                        let descriptor = &intent["inputs"]["identity"];
                        let identity = Some(self.run_identity(&writer, descriptor)?);
                        (identity, None)
                    }
                } else {
                    (None, preflight)
                };
                #[cfg(test)]
                self.checkpoint("adapter")?;
                let mut machine_offer = false;
                let execution = match (preflight, kind) {
                    (Some(execution), _) => execution,
                    (None, "resource-erasure") => {
                        let permit = current
                            .as_ref()
                            .ok_or("REC-007: missing cleanup reservation")?;
                        let mut sent = false;
                        let claim = || {
                            if !self.handoff(permit)? {
                                return Err("REC-007: cleanup cancelled".into());
                            }
                            sent = true;
                            Ok(())
                        };
                        let result = if intent["binding"]["native"] == true {
                            store::erase(
                                &self.directory,
                                &intent,
                                &self.context.meta_prefix,
                                claim,
                                #[cfg(test)]
                                ["erase-intent", "erase-removed", "erase-mount"]
                                    .into_iter()
                                    .find(|site| self.trip(site)),
                            )
                        } else if let Some(machine) = executor.machine_dispatch() {
                            machine.erase(self, &intent, claim)
                        } else {
                            Err("IFC-037: missing Machine provider".into())
                        };
                        #[cfg(test)]
                        let result = if self.trip("erase-reply") {
                            Err("lost receipt".into())
                        } else {
                            result
                        };
                        Execution::Complete(match result {
                            Ok(result) => json!({"kind":"result","result":result}),
                            Err(_) if sent => json!({"kind":"missing"}),
                            Err(error) => {
                                let rule = if intent["binding"]["native"] != true {
                                    runner::machine_provider::erasure_rule(&error)
                                } else if error.starts_with("REC-007:") {
                                    "REC-007"
                                } else if error.starts_with("OPS-012:") {
                                    "OPS-012"
                                } else {
                                    "LIF-035"
                                };
                                json!({"kind":"erasure-refused","rule":rule})
                            }
                        })
                    }
                    (None, "dispatch") => {
                        if let Some(machine) = executor.machine_dispatch() {
                            machine_offer = true;
                            machine.start(self, &intent, &mut current)?
                        } else {
                            if let Some(permit) = &current
                                && !self.handoff(permit)?
                            {
                                continue;
                            }
                            let offered = executor.dispatch(&intent)?;
                            if let Some(permit) = &current
                                && intent["call"]["method"] != "server/discover"
                                && matches!(offered, Execution::Deferred)
                            {
                                self.confirm_sent(permit.key())?;
                            }
                            offered
                        }
                    }
                    (None, "refresh-tools-and-call") => executor.refresh_tools_and_call(&intent)?,
                    (None, "builtin-runner") => {
                        executor.builtin_runner(&intent, identity.as_ref())?
                    }
                    (None, "provider-call") => {
                        executor.provider_call(&intent, identity.as_ref())?
                    }
                    (None, "cancel" | "cancel-setup-parts") => {
                        let result = if kind == "cancel" {
                            executor.cancel(&intent)
                        } else {
                            executor.cancel_setup_parts(&intent)
                        };
                        if from_record_fault {
                            // The result was already decided by REC-007. Cancellation
                            // is a notification and cannot replace that result.
                            continue;
                        }
                        result?
                    }
                    _ => return Err("embedding error: unsupported intent kind".into()),
                };
                // A built-in run takes the directory with the identity. Otherwise the
                // call owns it only until returning, including error/missing paths.
                drop(identity);
                let execution = if matches!(execution, Execution::Missing) {
                    missing(&intent, &self.context)?
                } else {
                    execution
                };
                let input = match execution {
                    Execution::Complete(completion)
                        if matches!(
                            kind,
                            "dispatch" | "refresh-tools-and-call" | "resource-erasure"
                        ) =>
                    {
                        let mut input = json!({"kind":"complete","invocation":intent["invocation"],"attempt":intent["attempt"]});
                        input["completion"] = completion;
                        input
                    }
                    Execution::SetupReport(report)
                        if matches!(kind, "builtin-runner" | "provider-call") =>
                    {
                        json!({"kind":"setup-report","invocation":intent["invocation"],"report":report})
                    }
                    Execution::Deferred => {
                        if let Some(permit) = current.take() {
                            self.writer
                                .lock()
                                .map_err(|_| "writer lock poisoned")?
                                .reservations
                                .deferred_discovery(permit);
                        }
                        continue;
                    }
                    Execution::Done if matches!(kind, "cancel" | "cancel-setup-parts") => continue,
                    _ => {
                        return Err(
                            "embedding error: executor response does not match intent".into()
                        );
                    }
                };
                // A synchronous adapter can still provide late evidence
                // after handoff. Only guard a machine refusal before send.
                let held = if machine_offer {
                    current.as_ref()
                } else {
                    None
                };
                let Some(next) = self.commit_if_live(input, true, held)? else {
                    continue;
                };
                current = None;
                queue.extend(next.intents);
                #[cfg(test)]
                self.checkpoint("followup")?;
                let notices = executor.tools_changed(&next.notifications);
                let timers = executor.guard_asks_started(&next.guard_asks);
                if let Some(ended) = &next.fault_endings {
                    queue.retain(|queued| {
                        matches!(
                            queued.descriptor["kind"].as_str(),
                            Some("cancel" | "cancel-setup-parts")
                        ) || !queued.descriptor["invocation"]
                            .as_str()
                            .is_some_and(|id| ended.contains(id))
                    });
                } else {
                    notices?;
                    timers?;
                }
            }
            Ok(())
        })();
        if result.is_err() {
            let mut writer = self.writer.lock().map_err(|_| "writer lock poisoned")?;
            let pending = current
                .iter()
                .chain(queue.iter().filter_map(|i| i.permit.as_ref()))
                .filter(|p| p.active())
                .map(|p| p.key().clone());
            self.settle_batch(&mut writer, pending, Unsent::Delivery)?;
        }
        result
    }
}

impl Drop for Shell {
    fn drop(&mut self) {
        // Normal teardown can still prove there was no writer. Process loss
        // runs no destructors and leaves recovery to handle uncertainty.
        if let Ok(mut writer) = self.writer.lock() {
            writer.reservations.audit();
            // A failed correction can outlive the last request. Give the
            // same REC-007 queue a final flush on an orderly shutdown.
            if !self.outcome_unknown.is_cancelled()
                && writer
                    .held_records
                    .iter()
                    .any(RecordFault::has_guard_evidence)
                && let Ok(mut stored) = writer.store.take()
            {
                if self
                    .retry_held(&mut writer, &mut stored, &mut CommitMeasures::default())
                    .is_ok()
                {
                    writer.store.remember(stored);
                } else {
                    eprintln!(
                        "REC-007: the store could not keep pending guard evidence at shutdown"
                    );
                }
            }
            if let Err(e) = self.settle_pending(&mut writer) {
                eprintln!("REC-007: could not record the outstanding dispatch decisions: {e}");
            }
        }
        if let Ok(groups) = self.run_groups.lock() {
            for group in groups.iter() {
                group.stop();
            }
        }
    }
}

// The core may hold an earlier completed invocation inside a pending repeat.
fn retained_results(invocation: &Value) -> impl Iterator<Item = &Value> {
    std::iter::successors(Some(invocation), |v| v.get("previous")).filter_map(|v| v.get("retained"))
}

fn missing(intent: &Value, context: &Context) -> Result<Execution> {
    Ok(match intent["kind"].as_str() {
        Some("dispatch" | "refresh-tools-and-call") => {
            Execution::Complete(json!({"kind":"missing"}))
        }
        Some("builtin-runner" | "provider-call") => {
            let mut report = match intent["operation"]
                .as_str()
                .and_then(|op| op.strip_prefix(&format!("{}#", context.core_package)))
            {
                Some("inspect-instance.v1") => json!({"kind":"inspect-instance","state":"unknown"}),
                Some("start-instance.v1") => json!({"kind":"start-instance","outcome":"failed"}),
                Some("stop-instance.v1") => json!({"kind":"stop-instance","outcome":"unknown"}),
                _ => {
                    return Err(
                        "INST-008: missing executor for an unknown Instance operation".into(),
                    );
                }
            };
            for name in ["instance", "machine", "object"] {
                report[name] = intent["inputs"][name].clone();
            }
            Execution::SetupReport(report)
        }
        Some("cancel" | "cancel-setup-parts") => Execution::Done,
        _ => return Err("embedding error: no missing-executor report for intent".into()),
    })
}

fn evidence(kind: &str, time: &str, supply: usize) -> Result<Value> {
    let revisions = if kind == "first-start" { 10 } else { supply };
    let suffixes = if kind == "first-start" { 4 } else { supply };
    Ok(
        json!({"time":time,"ids":(0..supply).map(|_|Uuid::new_v4().to_string()).collect::<Vec<_>>(),
        "revisions":(0..revisions).map(|_|Uuid::new_v4().to_string()).collect::<Vec<_>>(),
        "suffixes":(0..suffixes).map(|_|identity::random_text(5)).collect::<Result<Vec<_>>>()?}),
    )
}

pub fn local_machine(mut labels: BTreeMap<String, String>) -> Result<Value> {
    let hostname = hostname::get()
        .map_err(|e| e.to_string())?
        .to_str()
        .ok_or("hostname is not UTF-8")?
        .trim()
        .to_lowercase();
    labels.insert("kubernetes.io/hostname".into(), hostname.clone());
    let os = match std::env::consts::OS {
        "macos" => "darwin",
        os => os,
    };
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "amd64",
        "x86" => "386",
        "powerpc" => "ppc",
        "powerpc64" if cfg!(target_endian = "little") => "ppc64le",
        "powerpc64" => "ppc64",
        arch => arch,
    };
    labels.insert("kubernetes.io/os".into(), os.into());
    labels.insert("kubernetes.io/arch".into(), arch.into());
    Ok(
        json!({"hostname":hostname,"labels":labels,"state":"reachable","conduitdVersion":env!("CARGO_PKG_VERSION")}),
    )
}

#[cfg(test)]
mod tests;
#[cfg(test)]
#[path = "../tests/wait_support/mod.rs"]
mod wait_support;
