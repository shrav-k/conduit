#[path = "../wait_support/mod.rs"]
mod wait_support;
use async_trait::async_trait;
use rmcp::{RoleClient, ServiceExt, service::RunningService};
use runtime_provider_kit::*;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, DuplexStream},
    sync::Notify,
};
use tokio_util::sync::CancellationToken;
pub const ID: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
pub fn machine() -> Machine {
    Machine {
        hostname: "test-machine".into(),
        labels: BTreeMap::new(),
    }
}
pub fn context() -> CallContext {
    CallContext {
        provider: "provider".into(),
        instance: ID.into(),
        machine_id: "test-machine".into(),
        runtime_identity: "test-runtime".into(),
        config: json!({"backend":"fake"}),
        revision: "r1".into(),
        machine: machine(),
    }
}
pub fn record(id: &str) -> RunRecord {
    RunRecord {
        object: id.into(),
        context: CallContext {
            instance: id.into(),
            ..context()
        },
        state: RunState::Running,
        owed_stop: false,
    }
}
pub fn options() -> Options {
    Options {
        max_lifetime: Duration::from_secs(30),
        drain_interval: Duration::from_secs(30),
    }
}
// Construct markers without ever printing their values, including on assertion failure.
pub fn markers() -> Vec<String> {
    (0..9)
        .map(|i| format!("{}{}{}", "sensitive-", "synthetic-", i))
        .collect()
}
pub fn run_args() -> Value {
    let marks = markers();
    let files: serde_json::Map<String, Value> = schemas::identity_file_names()
        .into_iter()
        .enumerate()
        .map(|(i, name)| (name.into(), json!(marks[i])))
        .collect();
    json!({"object":ID,"machine":"test-machine","instance":ID,"runtimeIdentity":"test-runtime","facts":machine(),"item":{"implements":[format!("{}#example.v1",names::CORE_PACKAGE)],"command":["fake-server"]},"environment":{"ORDINARY":"public"},"packageArguments":{"ordinary":"public"},"identity":{"workload":files,"gate":{"objectUri":marks[4],"controller-id":marks[5],"jwks.json":marks[6],"tls.crt":marks[7],"tls.key":marks[8]}}})
}
pub fn fresh() -> Value {
    let mut v = run_args();
    v["instance"] = json!("fresh");
    v
}
pub fn args() -> Value {
    json!({"object":ID,"machine":"test-machine","instance":ID,"runtimeIdentity":"test-runtime","facts":machine()})
}
pub fn call(name: &str, args: Value) -> rmcp::model::CallToolRequestParams {
    serde_json::from_value(json!({"name":name,"arguments":args,"_meta":{names::key("object"):"provider",names::key("operation"):format!("{}#{name}",names::CORE_PACKAGE),names::key("config"):context().config,names::key("revision"):context().revision,"io.modelcontextprotocol/clientCapabilities":{"extensions":{names::extension():{"revision":"v0"}}}}})).unwrap()
}
pub fn outcome(result: &rmcp::model::CallToolResult, expected: &str) {
    let wire = serde_json::to_value(result).unwrap();
    assert!(
        wire["_meta"][names::key("outcome")] == expected,
        "wrong outcome"
    );
    assert!(wire["_meta"].get(names::key("reason")).is_none());
    assert!(result.is_error == Some(expected != "succeeded"));
    for marker in markers() {
        assert!(!wire.to_string().contains(&marker), "sensitive answer");
    }
}
/// This fake store actually commits to a file, then a new object reopens it on restart.
pub struct FileStore {
    pub fail_load: AtomicBool,
    pub loads: AtomicUsize,
    pub fail_save: AtomicBool,
    pub fail_stopped_save: AtomicBool,
    pub fail_running_save: AtomicBool,
    pub failure_reason: Mutex<Option<String>>,
    pub pause_next_load: AtomicBool,
    pub load_entered: Notify,
    pub resume_load: Notify,
    path: PathBuf,
    lock: Mutex<()>,
}
impl FileStore {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            lock: Mutex::new(()),
            fail_load: AtomicBool::new(false),
            loads: AtomicUsize::new(0),
            fail_save: AtomicBool::new(false),
            fail_stopped_save: AtomicBool::new(false),
            fail_running_save: AtomicBool::new(false),
            failure_reason: Mutex::new(None),
            pause_next_load: AtomicBool::new(false),
            load_entered: Notify::new(),
            resume_load: Notify::new(),
        }
    }
    fn read(&self) -> Vec<RunRecord> {
        if self.path.exists() {
            serde_json::from_slice(&std::fs::read(&self.path).unwrap()).unwrap()
        } else {
            Vec::new()
        }
    }
    pub fn bytes(&self) -> Vec<u8> {
        std::fs::read(&self.path).unwrap_or_default()
    }
}
#[async_trait]
impl StateStore for FileStore {
    async fn load(&self) -> Result<Vec<RunRecord>> {
        self.loads.fetch_add(1, Ordering::SeqCst);
        if self.pause_next_load.swap(false, Ordering::SeqCst) {
            self.load_entered.notify_one();
            self.resume_load.notified().await;
        }
        if self.fail_load.load(Ordering::SeqCst) {
            return Err(fake_error(&self.failure_reason));
        }
        let _lock = self.lock.lock().unwrap();
        Ok(self.read())
    }
    async fn save(&self, record: &RunRecord) -> Result<()> {
        if self.fail_save.load(Ordering::SeqCst)
            || (record.state == RunState::Stopped && self.fail_stopped_save.load(Ordering::SeqCst))
            || (record.state == RunState::Running && self.fail_running_save.load(Ordering::SeqCst))
        {
            return Err(fake_error(&self.failure_reason));
        }
        let _lock = self.lock.lock().unwrap();
        let mut records = self.read();
        records.retain(|r| !r.same_run(record));
        records.push(record.clone());
        let temporary = self.path.with_extension("new");
        std::fs::write(&temporary, serde_json::to_vec(&records).unwrap())
            .map_err(|_| Unavailable)?;
        std::fs::File::open(&temporary)
            .unwrap()
            .sync_all()
            .map_err(|_| Unavailable)?;
        std::fs::rename(&temporary, &self.path).map_err(|_| Unavailable)?;
        std::fs::File::open(self.path.parent().unwrap())
            .unwrap()
            .sync_all()
            .map_err(|_| Unavailable)?;
        Ok(())
    }
}
fn fake_error(reason: &Mutex<Option<String>>) -> Unavailable {
    reason
        .lock()
        .unwrap()
        .as_ref()
        .map_or(Unavailable, |reason| Unavailable::because(reason.clone()))
}
#[derive(Default)]
pub struct FakeBackend {
    pub erasures: AtomicUsize,
    pub attached: AtomicBool,
    pub interrupted: AtomicBool,
    pub lost_after_removal: AtomicBool,
    pub erasure_dir: Option<PathBuf>,
    pub packaged_programs: AtomicBool,
    /// Declare a selector with no hostname, as a backend serving the machine role must.
    pub any_hostname: AtomicBool,
    pub staged_programs: Mutex<Vec<Value>>,
    pub calls: AtomicUsize,
    pub stages: AtomicUsize,
    pub starts: AtomicUsize,
    pub launches: AtomicUsize,
    pub stops: AtomicUsize,
    pub unavailable: AtomicBool,
    pub unknown: AtomicBool,
    pub block: AtomicBool,
    pub fail_stage: AtomicBool,
    pub fail_start: AtomicBool,
    pub stage_reason: Mutex<Option<String>>,
    pub start_reason: Mutex<Option<String>>,
    pub failure_reason: Mutex<Option<String>>,
    pub fail_inventory: AtomicBool,
    pub fail_presence: AtomicBool,
    pub fail_state: AtomicBool,
    pub observation: Mutex<Option<Observation>>,
    pub cancel_after_stage: AtomicBool,
    pub cancel_after_start: AtomicBool,
    pub pause_next_stage: AtomicBool,
    pub stage_entered: Notify,
    pub resume_stage: Notify,
    pub staged_drops: Arc<AtomicUsize>,
    pub pause_next_start: AtomicBool,
    pub resume_start: Notify,
    pub pause_next_state: AtomicBool,
    pub state_entered: Notify,
    pub resume_state: Notify,
    pub pause_next_stop: AtomicBool,
    pub stop_entered: Notify,
    pub resume_stop: Notify,
    pub entered: Notify,
    pub contexts: Mutex<Vec<CallContext>>,
    pub call_order: Mutex<Vec<(&'static str, String)>>,
    pub runs: Mutex<BTreeMap<String, (RunRecord, Option<DuplexStream>)>>,
    pub staged_valid: AtomicBool,
    pub start_cleanup: Mutex<Cleanup>,
    pub present_after_end: Mutex<Vec<String>>,
}
pub struct Staged {
    drops: Arc<AtomicUsize>,
}
impl Drop for Staged {
    fn drop(&mut self) {
        self.drops.fetch_add(1, Ordering::SeqCst);
    }
}
impl FakeBackend {
    pub fn with_erasure(dir: PathBuf) -> Self {
        Self {
            erasure_dir: Some(dir),
            ..Self::default()
        }
    }
    fn contains(&self, context: &CallContext, object: &str) -> bool {
        self.runs
            .lock()
            .unwrap()
            .get(object)
            .is_some_and(|(row, _)| {
                row.context.instance == context.instance
                    && row.context.machine_id == context.machine_id
                    && row.context.provider == context.provider
            })
    }
    fn note(&self, context: &CallContext) {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.contexts.lock().unwrap().push(context.clone());
    }
    pub fn end_channel(&self) {
        self.runs.lock().unwrap().get_mut(ID).unwrap().1.take();
    }
    pub fn seed(&self, id: &str) {
        self.runs
            .lock()
            .unwrap()
            .insert(id.into(), (record(id), None));
    }
}
#[async_trait]
impl RuntimeBackend for FakeBackend {
    type Staged = Staged;
    fn erasure_directory(&self) -> Option<PathBuf> {
        self.erasure_dir.clone()
    }
    async fn storage_generation(
        &self,
        _context: &CallContext,
        object: &str,
    ) -> Result<Option<String>> {
        if object != ID {
            return Err(Unavailable);
        }
        let path = self
            .erasure_dir
            .as_ref()
            .ok_or(Unavailable)?
            .join("generation");
        match std::fs::read_to_string(path) {
            Ok(generation) => Ok(Some(generation)),
            Err(e)
                if e.kind() == std::io::ErrorKind::NotFound
                    && !self.unavailable.load(Ordering::SeqCst) =>
            {
                Ok(None)
            }
            Err(_) => Err(Unavailable),
        }
    }
    async fn erase(&self, context: &CallContext, request: &Erasure) -> Result<ErasureOutcome> {
        if context.runtime_identity != "test-runtime"
            || self
                .storage_generation(context, &request.resource_id)
                .await?
                .as_ref()
                != Some(&request.storage)
            || self.contains(context, &request.resource_id)
            || self.attached.load(Ordering::SeqCst)
        {
            return Ok(ErasureOutcome::Failed {
                partial_effect: false,
            });
        }
        if self.interrupted.load(Ordering::SeqCst) {
            return Err(Unavailable);
        }
        let child = self.erasure_dir.as_ref().unwrap().join("removable-child");
        if child.exists() {
            std::fs::remove_file(child).unwrap();
            return Ok(ErasureOutcome::Failed {
                partial_effect: true,
            });
        }
        self.erasures.fetch_add(1, Ordering::SeqCst);
        std::fs::remove_file(
            self.erasure_dir
                .as_ref()
                .ok_or(Unavailable)?
                .join("generation"),
        )
        .map_err(|_| Unavailable)?;
        // A lost response may coincide with an outage during which even
        // generation lookup cannot re-establish absence.
        if self.unavailable.load(Ordering::SeqCst) || self.lost_after_removal.load(Ordering::SeqCst)
        {
            return Err(Unavailable);
        }
        Ok(ErasureOutcome::Erased)
    }
    fn declaration(&self) -> Declaration {
        Declaration {
            registry_types: vec!["oci".into()],
            transports: vec!["stdio".into()],
            command: true,
            packaged_programs: self.packaged_programs.load(Ordering::SeqCst),
            machines: vec![MachineSelector {
                hostname: (!self.any_hostname.load(Ordering::SeqCst)).then(|| machine().hostname),
                labels: BTreeMap::new(),
            }],
        }
    }
    async fn inventory(&self) -> Result<Vec<RunRecord>> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if self.fail_inventory.load(Ordering::SeqCst) {
            return Err(fake_error(&self.failure_reason));
        }
        Ok(self
            .runs
            .lock()
            .unwrap()
            .values()
            .map(|(r, _)| r.clone())
            .collect())
    }
    async fn stage(
        &self,
        context: &CallContext,
        input: &RunInput,
        cancel: &CancellationToken,
    ) -> Result<Staged> {
        self.note(context);
        self.stages.fetch_add(1, Ordering::SeqCst);
        let archive = input.archive.as_ref().map(
            |archive| json!({"digest":archive.digest,"size":archive.size,"urls":archive.urls}),
        );
        self.staged_programs
            .lock()
            .unwrap()
            .push(json!({"program":input.program,"archive":archive}));
        let valid = input.environment["ORDINARY"] == "public"
            && input.package_arguments["ordinary"] == "public";
        self.staged_valid.store(valid, Ordering::SeqCst);
        if self.fail_stage.load(Ordering::SeqCst) {
            return Err(fake_error(&self.stage_reason));
        }
        let staged = Staged {
            drops: self.staged_drops.clone(),
        };
        if self.pause_next_stage.swap(false, Ordering::SeqCst) {
            self.stage_entered.notify_one();
            tokio::select! {
                _ = self.resume_stage.notified() => {},
                _ = cancel.cancelled() => return Err(Unavailable),
            }
        }
        if self.cancel_after_stage.load(Ordering::SeqCst) {
            cancel.cancel();
        }
        Ok(staged)
    }
    async fn start(
        &self,
        context: &CallContext,
        object: &str,
        _staged: Staged,
        cancel: &CancellationToken,
        _: Duration,
    ) -> std::result::Result<Channel, StartFailed> {
        self.note(context);
        self.call_order
            .lock()
            .unwrap()
            .push(("start", object.into()));
        self.starts.fetch_add(1, Ordering::SeqCst);
        self.entered.notify_one();
        if self.pause_next_start.swap(false, Ordering::SeqCst) {
            tokio::select! {
                _ = self.resume_start.notified() => {},
                _ = cancel.cancelled() => return Err(Unavailable.into()),
            }
        }
        if self.block.load(Ordering::SeqCst) {
            cancel.cancelled().await;
            return Err(Unavailable.into());
        }
        if cancel.is_cancelled() {
            return Err(Unavailable.into());
        }
        let (channel, peer) = tokio::io::duplex(1024);
        self.runs.lock().unwrap().insert(
            object.into(),
            (
                RunRecord {
                    context: context.clone(),
                    ..record(object)
                },
                Some(peer),
            ),
        );
        self.launches.fetch_add(1, Ordering::SeqCst);
        if self.cancel_after_start.load(Ordering::SeqCst) {
            cancel.cancel();
        }
        if self.fail_start.load(Ordering::SeqCst) {
            let cleanup = *self.start_cleanup.lock().unwrap();
            if cleanup == Cleanup::Absent {
                // The backend removed what it made and proved the tuple empty.
                self.runs.lock().unwrap().remove(object);
            }
            Err(StartFailed {
                reason: fake_error(&self.start_reason),
                cleanup,
            })
        } else {
            Ok(Box::new(channel))
        }
    }
    async fn deliver(&self, _: &mut Channel, workload: &Identity) -> Result<()> {
        assert!(
            workload.files.len() == 4
                && workload.files.contains_key("token")
                && !workload.files.contains_key("tls.key")
        );
        Ok(())
    }
    async fn stop(&self, context: &CallContext, object: &str) -> Result<()> {
        self.note(context);
        self.call_order
            .lock()
            .unwrap()
            .push(("stop", object.into()));
        self.stops.fetch_add(1, Ordering::SeqCst);
        if self.pause_next_stop.swap(false, Ordering::SeqCst) {
            self.stop_entered.notify_one();
            self.resume_stop.notified().await;
        }
        if self.unavailable.load(Ordering::SeqCst) {
            return Err(fake_error(&self.failure_reason));
        }
        let mut runs = self.runs.lock().unwrap();
        if runs.get(object).is_some_and(|(r, _)| {
            r.context.instance == context.instance && r.context.machine_id == context.machine_id
        }) {
            runs.remove(object);
        }
        Ok(())
    }
    async fn presence(&self, context: &CallContext, object: &str) -> Cleanup {
        if self.fail_presence.load(Ordering::SeqCst) {
            return Cleanup::Unknown;
        }
        if self.contains(context, object) {
            Cleanup::Present
        } else {
            Cleanup::Absent
        }
    }
    async fn observe(&self, context: &CallContext, object: &str) -> Result<Observation> {
        if let Some(facts) = self.observation.lock().unwrap().clone() {
            return Ok(facts);
        }
        self.note(context);
        if self.fail_state.load(Ordering::SeqCst) {
            return Err(fake_error(&self.failure_reason));
        }
        if self.pause_next_state.swap(false, Ordering::SeqCst) {
            self.state_entered.notify_one();
            self.resume_state.notified().await;
        }
        if self.unknown.load(Ordering::SeqCst) {
            return Ok(RunState::Unknown.into());
        }
        // An exited unit: it cannot run, yet it is still present until removed.
        if self
            .present_after_end
            .lock()
            .unwrap()
            .iter()
            .any(|id| id == &context.instance)
        {
            return Ok(Observation {
                presence: Cleanup::Present,
                ..RunState::Stopped.into()
            });
        }
        Ok(if self.contains(context, object) {
            Observation {
                presence: Cleanup::Present,
                ..RunState::Running.into()
            }
        } else {
            Observation {
                presence: Cleanup::Absent,
                ..RunState::Stopped.into()
            }
        })
    }
}
#[derive(Default)]
pub struct FakeGate {
    pub pause: AtomicBool,
    pub opening: Notify,
    pub handles: Mutex<Vec<Arc<Handle>>>,
    pub opens: AtomicUsize,
    pub fail: AtomicBool,
    pub failure_reason: Mutex<Option<String>>,
    pub url_override: Mutex<Option<String>>,
}
pub struct Handle {
    pub close: CancellationToken,
    done: CancellationToken,
    pub url: Mutex<String>,
}
#[async_trait]
impl GateHandle for Handle {
    fn url(&self) -> String {
        self.url.lock().unwrap().clone()
    }
    async fn close(&self) {
        self.close.cancel();
        self.done.cancelled().await;
    }
    async fn ended(&self) {
        self.done.cancelled().await;
    }
}
#[async_trait]
impl Gate for FakeGate {
    const VERIFY_CREDENTIALS: bool = false;
    async fn open(
        &self,
        mut channel: Channel,
        identity: &Identity,
        cancel: &CancellationToken,
    ) -> Result<Arc<dyn GateHandle>> {
        if self.pause.load(Ordering::SeqCst) {
            self.opening.notify_one();
            cancel.cancelled().await;
        }
        if self.fail.load(Ordering::SeqCst) {
            return Err(fake_error(&self.failure_reason));
        }
        assert!(identity.files.len() == 5 && !identity.files.contains_key("token"));
        let n = self.opens.fetch_add(1, Ordering::SeqCst);
        let handle = Arc::new(Handle {
            close: CancellationToken::new(),
            done: CancellationToken::new(),
            url: Mutex::new(
                self.url_override
                    .lock()
                    .unwrap()
                    .clone()
                    .unwrap_or_else(|| format!("https://127.0.0.1:{}/mcp", 41000 + n)),
            ),
        });
        let task_handle = handle.clone();
        tokio::spawn(async move {
            let mut buf = [0u8; 256];
            loop {
                tokio::select! { _=task_handle.close.cancelled()=>break,result=channel.read(&mut buf)=>match result { Ok(0)|Err(_)=>break,_=>{} } }
            }
            drop(channel);
            task_handle.done.cancel();
        });
        self.handles.lock().unwrap().push(handle.clone());
        Ok(handle)
    }
}
pub type Server = RuntimeServer<FakeBackend, FileStore, FakeGate>;
pub type Client = RunningService<RoleClient, ()>;
pub struct Harness {
    pub server: Server,
    pub backend: Arc<FakeBackend>,
    pub store: Arc<FileStore>,
    pub gate: Arc<FakeGate>,
    pub client: Client,
    task: tokio::task::JoinHandle<Result<()>>,
    pub directory: tempfile::TempDir,
}
impl Harness {
    pub async fn new() -> Self {
        Self::with_options(options()).await
    }
    pub async fn with_options(options: Options) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let store = Arc::new(FileStore::new(directory.path().join("ledger.json")));
        let backend = Arc::new(FakeBackend::default());
        Self::with_backend(directory, store, backend, options).await
    }
    pub async fn with_backend(
        directory: tempfile::TempDir,
        store: Arc<FileStore>,
        backend: Arc<FakeBackend>,
        options: Options,
    ) -> Self {
        let gate = Arc::new(FakeGate::default());
        let server = Server::new(backend.clone(), store.clone(), gate.clone(), options)
            .await
            .unwrap();
        let (client, transport) = tokio::io::duplex(65536);
        let running = server.clone();
        let task = tokio::spawn(async move { running.serve_transport(transport).await });
        let client = ().serve(client).await.unwrap();
        Self {
            server,
            backend,
            store,
            gate,
            client,
            task,
            directory,
        }
    }
    pub async fn call(&self, name: &str, args: Value) -> rmcp::model::CallToolResult {
        self.client.call_tool(call(name, args)).await.unwrap()
    }
    pub async fn finish(self) -> tempfile::TempDir {
        self.transport_exit().await.1
    }
    /// End the transport and return the server's own result for it.
    pub async fn transport_exit(self) -> (Result<()>, tempfile::TempDir) {
        self.client.cancel().await.unwrap();
        let result = tokio::time::timeout(Duration::from_secs(3), self.task)
            .await
            .expect("runtime server shutdown waited for lifetime cleanup")
            .unwrap();
        (result, self.directory)
    }
    pub async fn close(self) {
        drop(self.finish().await);
    }
}
pub async fn eventually(what: &str, bound: Duration, mut condition: impl FnMut() -> bool) {
    wait_support::future(what, bound, async {
        while !condition() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await;
}
