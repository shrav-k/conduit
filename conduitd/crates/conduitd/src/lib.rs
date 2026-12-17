//! Durable boundary for the pure core, with an optional owned stdio runner.
pub mod author;
pub mod boundary;
#[cfg(test)]
mod client_tests;
pub mod daemon;
mod daemon_config;
pub mod diagnostics;
pub mod http_bridge;
mod https;
mod identity;
mod install;
mod machine;
pub mod runner;
pub mod server;
pub mod sign_in;
mod store;
pub mod user_config;
pub mod value;
use chrono::{DateTime, SecondsFormat, Utc};
use conduit_controller::{Context, Input, RecordFault, State, Transition};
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
    pub controller_https_url: Option<String>,
    pub https_listen: Option<std::net::SocketAddr>,
    pub https_roots: Option<String>,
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
            controller_https_url: None,
            https_listen: None,
            https_roots: None,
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
        config.read_https(directory)?;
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
    (intent["kind"] == "dispatch").then_some(())?;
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

struct Writer {
    reservations: Reservations,
    store: Store,
    // MCH-036: opening an absent store must not advance role evidence.
    creation_fence: Option<machine::Fence>,
    waiters: BTreeMap<(String, u64), Vec<Weak<ReplyCell>>>,
    read_values: BTreeMap<String, zeroize::Zeroizing<String>>,
    // REC-007: the replied-to steps waiting for the next state write.
    held_records: VecDeque<RecordFault>,
    open_micros: Option<u64>,
    unwritten: u64,
    // CLT-003: keep failed cleanup pending even when a later commit changes no clients.
    client_files_dirty: bool,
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

struct Intent {
    permit: Option<Permit>,
    descriptor: Value,
    secrets: Option<Wiped>,
    from_record_fault: bool,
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
    directory: std::path::PathBuf,
    pub(crate) run_groups: Mutex<Vec<Arc<runner::ProcessGroup>>>,
    writer: Mutex<Writer>,
    authority: identity::Authority,
    pub context: Context,
    pub config: Config,
    // D-04: cancelled when a commit's outcome is unknown, so `conduitd run` stops serving.
    pub(crate) outcome_unknown: tokio_util::sync::CancellationToken,
    // Only tests can replace OS evidence; the production entry point always generates it.
    #[cfg(test)]
    evidence: Mutex<VecDeque<Value>>,
    #[cfg(test)]
    scripted_state_bytes: Option<u64>,
    #[cfg(test)]
    output_time: Option<DateTime<Utc>>,
    #[cfg(test)]
    trace: Mutex<Option<Vec<Transition>>>,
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

impl Shell {
    pub fn open(directory: &Path, context: Context, config: Config) -> Result<Self> {
        Self::open_with_role(directory, context, config, None)
    }

    pub fn open_with_role(
        directory: &Path,
        context: Context,
        mut config: Config,
        role: Option<&Path>,
    ) -> Result<Self> {
        let started = Instant::now();
        // DL2/DL13: Store hands its one parsed committed snapshot to identity and recovery.
        local_controller_url(&config.controller_url)?;
        let (backend, marker) = store::chosen(directory, config.store)?;
        let store = Store::open(directory, backend, marker)?;
        let present = store.has_commit()?;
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
        // DL13/IFC-042: resolve and validate the fixed audience under the writer lock.
        config.fix_https(&store.directory)?;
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
        let shell = Self {
            directory: store.directory.clone(),
            git: Default::default(),
            run_groups: Mutex::new(Vec::new()),
            writer: Mutex::new(Writer {
                reservations: Reservations::default(),
                store,
                creation_fence,
                waiters: BTreeMap::new(),
                read_values: BTreeMap::new(),
                held_records: VecDeque::new(),
                open_micros: Some(micros(started.elapsed())),
                unwritten: 0,
                client_files_dirty: false,
            }),
            authority,
            context,
            config,
            outcome_unknown: tokio_util::sync::CancellationToken::new(),
            #[cfg(test)]
            evidence: Mutex::new(VecDeque::new()),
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
        // A committed store, even a default image, is a restart boundary.
        if present {
            let recovered = shell.commit(json!({"kind":"recover"}))?;
            if !recovered.intents.is_empty() {
                return Err("recovery unexpectedly requested external work".into());
            }
        }
        Ok(shell)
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
        let committed = self.commit_input(input, true)?;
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
        self.begin(json!({"kind":"complete","invocation":invocation,"attempt":attempt,"completion":completion}), executor)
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
            &self.config.controller_url,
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

    /// IFC-042: the same proof checks, with only the receiver's audience changed.
    pub fn verify_https_token(
        &self,
        token: Option<&str>,
    ) -> Result<conduit_controller::access::Identity> {
        Ok(match self.config.controller_https_url.as_deref() {
            Some(address) => self
                .authority
                .verify(token, address, self.state()?.as_ref()),
            None => conduit_controller::access::Identity::None,
        })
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
        // IFC-042: no issuance path gives root the https audience.
        if state
            .objects
            .iter()
            .any(|o| o["id"] == object && o["kind"] == "Interface" && o["name"] == "root")
        {
            return Err("root cannot receive the https token audience (IFC-042)".into());
        }
        self.client_token(writer, object)?;
        let Some(address) = self.config.controller_https_url.as_deref() else {
            return Ok(None);
        };
        let mut identity = self.authority.materialize(
            &writer.store,
            descriptor,
            address,
            &state,
            &self.context,
        )?;
        // IFC-057/DL13: preserve the store root first, with every PEM block on its own lines.
        if let Some(roots) = self.config.https_roots.as_deref() {
            let path = identity.directory.join(
                descriptor["fileNames"][0]
                    .as_str()
                    .ok_or("invalid identity file name")?,
            );
            let root = String::from_utf8(store::private_read(&path)?)
                .map_err(|_| "invalid store root PEM")?;
            let bundle = format!("{}\n{}", root.trim_end(), https::roots(roots)?);
            store::atomic_write(
                &identity.directory,
                path.file_name()
                    .and_then(|s| s.to_str())
                    .ok_or("invalid identity file name")?,
                bundle.as_bytes(),
            )?;
        }
        self.authority
            .add_run_certificate(&mut identity, object, &self.context)?;
        // Keep the augmented trust bundle in the in-memory provider payload as well.
        let bundle_name = descriptor["fileNames"][0]
            .as_str()
            .ok_or("invalid identity file name")?;
        identity.files.insert(
            bundle_name.into(),
            String::from_utf8(store::private_read(&identity.directory.join(bundle_name))?)
                .map_err(|_| "invalid trust bundle")?,
        );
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
        self.transition_input(state, store, input, &VecDeque::new())
            .map(|(t, _)| t)
    }

    fn replay_held(&self, mut state: State, held: &VecDeque<RecordFault>) -> Result<State> {
        for input in held {
            state = input.step(state, &self.context)?.state;
        }
        Ok(state)
    }

    fn transition_input(
        &self,
        state: State,
        store: &Store,
        mut input: Value,
        held: &VecDeque<RecordFault>,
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
                | "restart-resource"
                | "role-refused-epoch"
                | "role-provider-stop"
                | "role-git"
                | "builtin-run-stopped"
                | "builtin-secret-provider-exited"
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
        let mut state = Some(state);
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
                let t = conduit_controller::requests::git_record(
                    state.take().unwrap(),
                    &serde_json::from_value(input["evidence"].clone())
                        .map_err(|e| e.to_string())?,
                    &self.context,
                    serde_json::from_value(input["event"].clone()).map_err(|e| e.to_string())?,
                    serde_json::from_value(input["data"].clone()).map_err(|e| e.to_string())?,
                )?;
                return Ok((t, input));
            }
            let parsed: Input = serde_json::from_value(input.clone())
                .map_err(|e| format!("embedding input: {e}"))?;
            let state = match state.take() {
                Some(state) => state,
                None => self.replay_held(store.read()?.state, held)?,
            };
            match conduit_controller::step_owned(state, parsed, &self.context) {
                Ok(t) => {
                    if kind == "invoke"
                        && input.get("archive").is_none()
                        && t.decisions
                            .iter()
                            .any(|d| d.action == "archive-unavailable")
                    {
                        let args = &input["request"]["arguments"];
                        let path = url::Url::parse(args["fetch"].as_str().ok_or("missing fetch")?)
                            .map_err(|e| e.to_string())?
                            .to_file_path()
                            .map_err(|_| "invalid file URL")?;
                        let completion = match std::fs::read(&path) {
                            Ok(bytes) => json!({"status":"complete","bytes":bytes}),
                            Err(_) => json!({"status":"unavailable"}),
                        };
                        let directory = url::Url::from_directory_path(
                            self.directory.join("archive-catalog").join(
                                args["digest"]
                                    .as_str()
                                    .unwrap_or("")
                                    .trim_start_matches("sha256:"),
                            ),
                        )
                        .map_err(|_| "invalid archive directory")?
                        .to_string();
                        input["archive"] = json!({"name":path.to_string_lossy(),"address":args["address"],"version":args["version"],"digest":args["digest"],"directory":directory,"completion":completion});
                        let parsed = serde_json::from_value(input.clone())
                            .map_err(|e| format!("embedding input: {e}"))?;
                        // DL2/IMP-007: archive evidence retries the committed State, not the trial.
                        drop(t);
                        let t = conduit_controller::step_owned(
                            self.replay_held(store.read()?.state, held)?,
                            parsed,
                            &self.context,
                        )
                        .map_err(|e| format!("embedding error: {e}"))?;
                        return Ok((t, input));
                    }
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
        transition: &Transition,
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
            .write_state(&transition.state, &stored.output_times)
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
        if let Some(t) = last {
            measures.written(self.persist(writer, stored, &t)?);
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
            let t = input.step(state, &self.context)?;
            measures.step_time += started.elapsed();
            match self.persist(writer, stored, &t) {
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
        (id, n): &Attempt,
        delivery: Delivery,
    ) -> Result<()> {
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
        let state = self.replay_held(
            Arc::unwrap_or_clone(std::mem::take(&mut stored.state)),
            &writer.held_records,
        )?;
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
        let t = settlement.step(state, &self.context)?;
        if delivery == Delivery::Handed && t.reply["ignored"] == true {
            return Err("CON-041: dispatch ended before adapter handoff".into());
        }
        match self.persist(writer, &mut stored, &t) {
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
        Ok(())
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
        // An unconditional commit has no permit to lose.
        Ok(self.commit_if_live(input, fail_closed, None)?.unwrap())
    }

    // Check a still-unclaimed delivery and commit its result under the
    // same lock. A stop or deadline can already have answered the ticket.
    fn commit_if_live(
        &self,
        input: Value,
        fail_closed: bool,
        held: Option<&Permit>,
    ) -> Result<Option<Committed>> {
        // A store's completion may carry a private value. Until it is moved out below,
        // every early return clears it.
        let mut input = Wiped::new(input);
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
        let mut read_value = None;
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
                v["state"] == "in-progress"
                    && v["attempt"] == input["attempt"]
                    && v["secret_read"]["phase"] == "dispatched"
            });
        if let Some(current) = current_read
            && let Some(Value::String(value)) =
                input.pointer_mut("/completion/result/structuredContent/value")
        {
            let value = zeroize::Zeroizing::new(std::mem::take(value));
            if !current {
                // Dropped here, cleared. The controller settles the stale completion.
            } else if self.authority.is_client_token(&value) {
                input["completion"] = json!({"kind":"client-token","result":{}});
            } else if let Some(id) = input["invocation"].as_str() {
                read_value = Some((id.to_owned(), value));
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
                Arc::unwrap_or_clone(std::mem::take(&mut stored.state)),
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
        let transition =
            self.transition_input(state, &writer.store, input.take(), &writer.held_records);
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
                    let bytes: Vec<u8> =
                        serde::Deserialize::deserialize(&input["archive"]["completion"]["bytes"])
                            .map_err(|e| format!("installed archive evidence: {e}"))?;
                    writer
                        .store
                        .keep_archive(&t.state, digest, &bytes)
                        .map_err(|message| {
                            PersistenceError::Write(CommitError::not_landed(message))
                        })?;
                }
                self.persist(&writer, &mut stored, &t)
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
                let state = self.replay_held(
                    Arc::unwrap_or_clone(std::mem::take(&mut stored.state)),
                    &writer.held_records,
                )?;
                let step_started = Instant::now();
                let t = fault.step(state, &self.context)?;
                measures.step_time += step_started.elapsed();
                match self.persist(&writer, &mut stored, &t) {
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
            read_value = None;
        }
        let reserved = writer.reserve(&t);
        let publication = (|| -> Result<Committed> {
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
                // DL2: retain a transition only when its test explicitly requests a trace.
                trace.push(t.clone());
            }
            if let Some((id, value)) = read_value
                && t.records.iter().any(|r| {
                    r["type"] == "request-ended"
                        && r["data"]["invocation"] == id
                        && r["data"]["operation"]
                            == format!("{}#get-secret.v1", self.context.core_package)
                        && r["data"]["outcome"] == "succeeded"
                })
            {
                writer.read_values.insert(id, value);
            }
            #[cfg(test)]
            self.checkpoint("bindings")?;
            let mut intents: Vec<Intent> = std::mem::take(&mut t.external_intents)
                .into_iter()
                .map(|descriptor| {
                    let secrets = if let Some(bindings) = descriptor.get("secretBindings") {
                        // The launch's copy of each value is cleared on every exit from here.
                        let mut secrets = Wiped::new(bindings.clone());
                        let mut used = BTreeSet::new();
                        for map in secrets.as_object_mut().unwrap().values_mut() {
                            for value in map.as_object_mut().unwrap().values_mut() {
                                let id = value.as_str().ok_or("missing secret read ID")?;
                                used.insert(id.to_owned());
                                *value = json!(
                                    writer
                                        .read_values
                                        .get(id)
                                        .ok_or("secret read value unavailable")?
                                        .as_str()
                                );
                            }
                        }
                        for id in used {
                            writer.read_values.remove(&id);
                        }
                        Some(secrets)
                    } else {
                        None
                    };
                    Ok(Intent {
                        permit: None,
                        descriptor,
                        secrets,
                        from_record_fault: failed.is_some(),
                    })
                })
                .collect::<Result<_>>()?;
            writer.read_values.retain(|id, _| {
                t.state.invocations.iter().any(|v| {
                    v["state"] == "in-progress"
                        && v["secret_reads"]["reads"]
                            .as_object()
                            .is_some_and(|reads| reads.values().any(|read| read == id.as_str()))
                })
            });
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
                self.retention(&writer, &mut stored, &mut measures)
            } else {
                Ok(())
            };
            if let Err(PersistenceError::Unknown(message)) = retention {
                return Err(message);
            }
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
            let mut notifications = conduit_controller::access::tool_list_changes(
                &before,
                &stored.state,
                &self.context,
            )?;
            for o in before.objects.iter().filter(|o| {
                o.get("spec").is_none() && (o["kind"] == "Agent" || o["kind"] == "Interface")
            }) {
                if !stored.state.objects.iter().any(|n| n["id"] == o["id"])
                    || o["kind"] == "Interface"
                        && stored
                            .state
                            .objects
                            .iter()
                            .any(|n| n["id"] == o["id"] && n["_clients"] != o["_clients"])
                {
                    notifications.push(json!({"consumer":o["id"],"method":"consumer-ended"}));
                }
            }
            // Only committed state starts timers, including asks born in completions.
            let guard_asks = stored.state.guard_asks.values()
            .filter(|ask| !previous_asks.contains(&ask.invocation))
            .filter_map(|ask| {
                let invocation = stored.state.invocations.iter().find(|v| v["id"] == ask.invocation && v["state"] == "in-progress")?;
                Some(json!({"invocation":ask.invocation,"attempt":invocation["attempt"],"startedAt":ask.started_at}))
            }).collect();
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
            // Issue move-only permits only after all fallible publication.
            for intent in &mut intents {
                intent.permit =
                    dispatch_key(&intent.descriptor).and_then(|key| writer.reservations.issue(key));
            }
            Ok(Committed {
                ticket: Ticket { invocation, cell },
                intents,
                notifications,
                fault_endings,
                guard_asks,
            })
        })();
        if publication.is_err() {
            // A durable refusal may have settled a selection without creating
            // another intent. Its tickets must survive a later cleanup error.
            if !self.outcome_unknown.is_cancelled() {
                writer.publish(&t.request_replies);
            }
            self.settle_batch(&mut writer, reserved, Unsent::Publication)?;
        }
        publication.map(Some)
    }

    fn complete_run_archive(&self, intent: &mut Value) -> Result<Option<Execution>> {
        let writer = self.writer.lock().map_err(|_| "writer lock poisoned")?;
        let state = writer.store.snapshot()?;
        let Some(invocation) = state.invocations.iter().find(|invocation| {
            invocation["id"] == intent["invocation"]
                && invocation["state"] == "in-progress"
                && invocation["cancelled"] != true
                && invocation["provider_call"]["operation"] == intent["operation"]
                && invocation["provider_call"]["made"] != true
        }) else {
            return Ok(Some(Execution::Deferred));
        };
        let digest = intent["inputs"]["archive"]["digest"]
            .as_str()
            .ok_or("run.v2 archive has no digest")?;
        match writer.store.archive_descriptor(digest) {
            Ok(archive) => {
                intent["inputs"]["archive"] = archive;
                Ok(None)
            }
            Err(error) => {
                let package = state
                    .installed_packages
                    .iter()
                    .find(|entry| entry.package.digest == digest)
                    .ok_or("run.v2 package is not installed")?;
                let item = invocation["setup"]["item"]["selection"]
                    .as_str()
                    .and_then(|selection| selection.rsplit_once('#'))
                    .map(|(_, name)| name)
                    .ok_or("run.v2 item missing")?;
                let provider = state
                    .objects
                    .iter()
                    .find(|object| object["id"] == intent["provider"])
                    .and_then(|object| object["name"].as_str())
                    .ok_or("run.v2 provider missing")?;
                let message = format!(
                    "{item} on provider {provider}: run.v2: package {} {}: {error}",
                    package.package.address, package.package.version
                );
                Ok(Some(Execution::SetupReport(
                    json!({"kind":"provider-run-refused","operation":intent["operation"],"message":message}),
                )))
            }
        }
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
                descriptor: mut intent,
                secrets,
                from_record_fault,
            }) = queue.pop_front()
            {
                current = permit;
                if current.as_ref().is_some_and(|p| !p.active()) {
                    // Stop or cancellation already settled this queued attempt.
                    continue;
                }
                #[cfg(test)]
                self.checkpoint("preflight")?;
                // Until the private receiver is joined the production shell must
                // stop before a launch read, including its discovery request.
                let preflight =
                    if !cfg!(any(test, feature = "store-checks"))
                        && intent["kind"] == "dispatch"
                        && self.state()?.invocations.iter().any(|v| {
                            v["id"] == intent["invocation"] && v["secret_read"].is_object()
                        })
                    {
                        Some(Execution::Complete(json!({"kind":"no-receiver"})))
                    } else if intent["kind"] == "provider-call"
                        && intent["operation"] == format!("{}#run.v2", self.context.core_package)
                    {
                        self.complete_run_archive(&mut intent)?
                    } else {
                        None
                    };
                let kind = intent["kind"].as_str().ok_or("intent has no kind")?;
                let run = preflight.is_none()
                    && matches!(kind, "builtin-runner" | "provider-call")
                    && intent["operation"]
                        .as_str()
                        .is_some_and(|op| self.context.is_run_operation(op));
                // Serialize currency with identity creation. Release the writer
                // before entering any executor, which can call back synchronously.
                let (identity, preflight) = if run {
                    let writer = self.writer.lock().map_err(|_| "writer lock poisoned")?;
                    if !conduit_controller::placement::current(
                        self.committed_state(&writer)?.as_ref(),
                        &intent["invocation"],
                        &intent["subject"],
                        &intent["placement"],
                    ) {
                        (
                            None,
                            Some(Execution::SetupReport(
                                json!({"kind":"placement-lost","placement":intent["placement"]}),
                            )),
                        )
                    } else {
                        let descriptor = &intent["inputs"]["identity"];
                        let identity = if kind == "provider-call" {
                            self.provider_identity(&writer, descriptor)?
                        } else {
                            Some(self.run_identity(&writer, descriptor)?)
                        };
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
                        if let Some(mut secrets) = secrets {
                            let mut run = Wiped::new(intent.clone());
                            run["inputs"]["secrets"] = secrets.take();
                            executor.builtin_runner(&run, identity.as_ref())?
                        } else {
                            executor.builtin_runner(&intent, identity.as_ref())?
                        }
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
                        if matches!(kind, "dispatch" | "refresh-tools-and-call") =>
                    {
                        json!({"kind":"complete","invocation":intent["invocation"],"attempt":intent["attempt"],"completion":completion})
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
        Some("builtin-runner" | "provider-call")
            if intent["operation"] == format!("{}#inspect-run.v1", context.core_package) =>
        {
            Execution::SetupReport(json!({"kind":"inspect-run","state":"unknown"}))
        }
        Some("builtin-runner" | "provider-call")
            if intent["operation"]
                .as_str()
                .is_some_and(|op| context.is_run_operation(op)) =>
        {
            Execution::SetupReport(
                json!({"kind":"run","operation":intent["operation"],"outcome":"failed"}),
            )
        }
        Some("builtin-runner" | "provider-call")
            if intent["operation"] == format!("{}#stop.v1", context.core_package) =>
        {
            Execution::SetupReport(json!({"kind":"stop","outcome":"unknown"}))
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
