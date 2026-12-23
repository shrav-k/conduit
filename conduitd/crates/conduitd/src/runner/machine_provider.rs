//! The role owns this stdio child, independently of the table of running Instances.
//! Only the controller embedding supplies committed subjects and calls provider operations.
use super::*;
use crate::identity::Pin;
use conduit_controller::{State, lifecycle::launch_bindings};
use tokio::sync::oneshot;
use zeroize::Zeroizing;

const UNAVAILABLE: &str =
    "Provider unavailable (IFC-055). Check the installed program and its private stream.";
const STALE: &str =
    "Stale provider attempt (MCH-036, INST-008). Reconcile the committed subject before sending.";
const GUEST: &str = "Machine is not an admitted guest of this host (MCH-019, CTR-019). Use the computer's own role for a native Machine.";
const PLACEMENT: &str =
    "Subject is not placed on this Machine (MCH-001). Check the committed object and Machine.";
const CHANGED: &str = "Machine provider changed (MCH-019, PRV-013). Stop the live Instances before changing provider programs.";
const INVALID: &str =
    "Unsafe launch binding (IFC-057, SEC-025). Remove reserved names and private inputs.";
const AMBIGUOUS: &str = "Provider result uncertain (OPS-007, INST-008). Inspect this ID, or stop it to settle (INST-005), before further work.";

/// Supplied by the admission and reservation writer. The role never generates a candidate.
#[derive(Clone, PartialEq, Eq)]
pub struct Committed {
    pub object: String,
    pub machine: String,
    pub instance: String,
    pub provider: String,
    pub revision: String,
    pub runtime: String,
    pub epoch: u64,
    pub generation: u64,
    pub attempt: String,
}
pub struct Admission {
    pub machine: String,
    pub host: String,
    pub runtime: String,
    pub platform: String,
    pub isolation: String,
}
pub struct Enclosing<'a> {
    pub invocation: &'a str,
    pub caller: Option<&'a str>,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    Start,
    Inspect,
    Stop,
}
impl Operation {
    fn name(self) -> &'static str {
        match self {
            Self::Start => "start-instance.v1",
            Self::Inspect => "inspect-instance.v1",
            Self::Stop => "stop-instance.v1",
        }
    }
}
/// Safe projection for the controller writer, including when no result came back.
pub struct Report {
    pub record: Value,
    pub observation: Option<Value>,
    binding: Committed,
}
pub struct Provider<'a> {
    inner: &'a Arc<Inner>,
    session: Arc<Session>,
    admission: Admission,
    binding: Committed,
    // A fresh unregister stop or erasure can name an earlier reservation.
    launch_epoch: u64,
}
type Waiters = Arc<Mutex<HashMap<String, oneshot::Sender<Value>>>>;
/// The child serves one provider program for one role generation and epoch, never one Instance.
#[derive(Clone, PartialEq, Eq)]
struct ChildBinding {
    provider: String,
    revision: String,
    epoch: u64,
    generation: u64,
}
impl From<&Committed> for ChildBinding {
    fn from(b: &Committed) -> Self {
        Self {
            provider: b.provider.clone(),
            revision: b.revision.clone(),
            epoch: b.epoch,
            generation: b.generation,
        }
    }
}
// A changed binding requires a handover check. A config-only revision can reuse the program.
fn supervised_refusal(old: &ChildBinding, new: &Committed) -> Option<&'static str> {
    if old.generation != new.generation || old.epoch != new.epoch {
        Some(STALE)
    } else if old.provider != new.provider {
        Some(CHANGED)
    } else {
        None
    }
}
// A revision can change just the configuration. Compare the resolved
// program separately, and fence replacement until all owners have left.
fn can_replace(live: BTreeSet<String>) -> Result<()> {
    if live.is_empty() {
        return Ok(());
    }
    Err(format!(
        "{CHANGED} Instances {}",
        live.into_iter().collect::<Vec<_>>().join(", ")
    ))
}

pub(super) struct Supervised {
    binding: ChildBinding,
    session: Arc<Session>,
    program: Value,
}
impl Drop for Supervised {
    fn drop(&mut self) {
        self.session.group.stop();
    }
}
struct Session {
    discovered: Mutex<BTreeSet<Attempt>>,
    reinspect: Mutex<BTreeSet<String>>,
    attempts: Mutex<HashMap<String, Committed>>,
    active: Mutex<HashMap<String, Committed>>,
    draining: Arc<AtomicBool>,
    // Only the new Instance receives the candidate leaf. A retry returning
    // an incumbent must keep using the leaf from its original start (IFC-060).
    pins: Mutex<HashMap<String, Pin>>,
    closed: Arc<AtomicBool>,
    writer: AsyncMutex<Option<ChildStdin>>,
    pending: Waiters,
    group: Arc<ProcessGroup>,
    timeout: Duration,
}
impl Drop for Session {
    fn drop(&mut self) {
        self.group.stop();
    }
}
impl Session {
    async fn read_replies(mut reader: impl tokio::io::AsyncBufRead + Unpin, waiters: &Waiters) {
        loop {
            let mut line = Zeroizing::new(Vec::new());
            let Ok(1..) = (&mut reader)
                .take(4 * 1024 * 1024)
                .read_until(b'\n', &mut line)
                .await
            else {
                break;
            };
            if line.last() != Some(&b'\n') {
                break;
            }
            let Ok(value) = serde_json::from_slice::<Value>(&line) else {
                break;
            };
            // A notification (a method and no ID) is not a reply, such as a mixed Type's log
            // or progress message. A server request or a malformed message ends the session.
            if value["jsonrpc"] == "2.0"
                && value["method"].is_string()
                && ["id", "result", "error"]
                    .iter()
                    .all(|key| value.get(key).is_none())
            {
                continue;
            }
            if value["jsonrpc"] != "2.0"
                || value.get("method").is_some()
                || value.get("result").is_some() == value.get("error").is_some()
            {
                break;
            }
            let Some(id) = value["id"].as_str() else {
                break;
            };
            if let Some(tx) = waiters.lock().unwrap().remove(id) {
                let _ = tx.send(value);
            }
        }
    }

    async fn open(
        inner: &Inner,
        program: &Path,
        args: &[String],
        home: &Path,
        env: &BTreeMap<String, String>,
        timeout: Duration,
        (launch, setup): (Launch, &str),
    ) -> Result<Self> {
        let (mut child, group, _) = inner.spawn(
            program,
            args,
            home,
            env,
            (setup, None, launch),
            SpawnMode::Standard,
        )?;
        let writer = AsyncMutex::new(Some(child.stdin.take().ok_or(UNAVAILABLE)?));
        let reader = BufReader::new(child.stdout.take().ok_or(UNAVAILABLE)?);
        let pending = Waiters::default();
        let waiters = pending.clone();
        let closed = Arc::<AtomicBool>::default();
        let eof = closed.clone();
        let draining = Arc::<AtomicBool>::default();
        let closing = draining.clone();
        tokio::spawn(async move {
            Self::read_replies(reader, &waiters).await;
            eof.store(true, Ordering::Release);
            waiters.lock().unwrap().clear();
            if !closing.load(Ordering::Acquire) {
                let _ = child.kill().await;
            }
            let _ = child.wait().await;
        });
        let session = Self {
            writer,
            pending,
            group,
            timeout,
            closed,
            discovered: Default::default(),
            draining,
            active: Default::default(),
            reinspect: Default::default(),
            attempts: Default::default(),
            pins: Default::default(),
        };
        let init=session.rpc("initialize",json!({"protocolVersion":"2026-07-28","capabilities":{},"clientInfo":{"name":"conduit","version":"0"}}),||Ok(())).await?;
        // The stdio initialize handshake and the per-request discovery version are separate.
        if !matches!(
            init["result"]["protocolVersion"].as_str(),
            Some("2025-11-25" | "2026-07-28")
        ) {
            return Err(UNAVAILABLE.into());
        }
        session
            .writer
            .lock()
            .await
            .as_mut()
            .ok_or(UNAVAILABLE)?
            .write_all(b"{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n")
            .await
            .map_err(|_| UNAVAILABLE)?;
        Ok(session)
    }
    async fn rpc(
        &self,
        method: &str,
        params: Value,
        before: impl FnOnce() -> Result<()>,
    ) -> Result<Value> {
        let id = Uuid::new_v4().to_string();
        let (send, receive) = oneshot::channel();
        let mut message = json!({"jsonrpc":"2.0","id":id,"method":method});
        message["params"] = params;
        let mut bytes = Zeroizing::new(serde_json::to_vec(&message).map_err(|_| UNAVAILABLE)?);
        clear_strings(&mut message);
        bytes.push(b'\n');
        self.pending.lock().unwrap().insert(id.clone(), send);
        let result = tokio::time::timeout(self.timeout, async {
            let mut writer = self.writer.lock().await;
            let stream = writer.as_mut().ok_or(UNAVAILABLE)?;
            if self.closed.load(Ordering::Acquire) || self.draining.load(Ordering::Acquire) {
                return Err(UNAVAILABLE.into());
            }
            before()?;
            stream.write_all(&bytes).await.map_err(|_| UNAVAILABLE)?;
            stream.flush().await.map_err(|_| UNAVAILABLE)?;
            drop(bytes);
            drop(writer);
            receive.await.map_err(|_| UNAVAILABLE.to_owned())
        })
        .await;
        self.pending.lock().unwrap().remove(&id);
        result.map_err(|_| UNAVAILABLE)?
    }
}
// A mixed Type has one supervised program. Route only the controller's already
// authorized ordinary dispatch through it. Provider calls use Provider::exchange.
pub(super) fn dispatch(
    inner: &Arc<Inner>,
    intent: &Value,
    generation: u64,
    key: &Attempt,
    refresh: bool,
) -> Result<Option<Execution>> {
    let (binding, session) = {
        let child = inner.machine_child.lock().unwrap();
        let Some(child) = child
            .as_ref()
            .filter(|s| intent["target"] == s.binding.provider)
        else {
            return Ok(None);
        };
        (child.binding.clone(), child.session.clone())
    };
    let shell = inner.shell.upgrade().ok_or(UNAVAILABLE)?;
    let state = shell.state()?;
    let Ok(object) = provider(&state, &shell, &binding.provider, &binding.revision) else {
        return Ok(Some(Execution::Missing));
    };
    let core = &shell.context.core_package;
    let held = &object["resolved_implementations"];
    let selection = &held[format!("{core}#start-instance.v1")]["selection"];
    let call = &intent["call"];
    let discovery = call["method"] == "server/discover";
    if binding.generation != generation
        || binding.epoch != shell.epoch()?
        || intent["implementation"]["selection"] != *selection
    {
        return Ok(Some(Execution::Missing));
    }
    if !discovery {
        let meta = &call["params"]["_meta"];
        let field = |k: &str| format!("{}{k}", shell.context.meta_prefix);
        let op = meta[field("operation")].as_str().unwrap_or_default();
        if call["method"] != "tools/call"
            || meta[field("object")] != binding.provider
            || meta[field("revision")] != binding.revision
            || op
                .strip_prefix(&format!("{core}#"))
                .is_some_and(conduit_controller::packages::provider_operation)
            || held[op]["selection"] != *selection
            || op
                .rsplit_once('#')
                .is_none_or(|(_, name)| call["params"]["name"] != name)
            || !session.discovered.lock().unwrap().remove(key)
        {
            return Ok(Some(Execution::Missing));
        }
    }
    let this = inner.clone();
    let key = key.clone();
    let params = call["params"].clone();
    inner.handle.spawn(async move {
        let current = || {
            if this.check(false) != Some(generation)
                || shell.epoch()? != binding.epoch
                || this.cancelled_attempts.lock().unwrap().contains(&key)
                || !this
                    .machine_child
                    .lock()
                    .unwrap()
                    .as_ref()
                    .is_some_and(|c| Arc::ptr_eq(&c.session, &session))
            {
                return Err(STALE.to_owned());
            }
            provider(
                shell.state()?.as_ref(),
                &shell,
                &binding.provider,
                &binding.revision,
            )
            .map(|_| ())
        };
        let method = if discovery {
            "server/discover"
        } else {
            "tools/call"
        };
        let mut sent = false;
        let mut completion = json!({"kind":"missing"});
        let refreshed = !refresh
            || discovery
            || session
                .rpc("tools/list", json!({}), current)
                .await
                .is_ok_and(|reply| reply.get("result").is_some());
        if refreshed
            && let Ok(answer) = session
                .rpc(method, params, || {
                    current()?;
                    sent = !discovery;
                    Ok(())
                })
                .await
            && current().is_ok()
        {
            if let Some(result) = answer.get("result") {
                completion = json!({"kind":"result","result":result});
            } else if let Some(code) = answer["error"]["code"].as_i64() {
                completion = json!({"kind":"protocol-error","code":code});
                if let Some(data) = answer["error"].get("data") {
                    completion["data"] = data.clone();
                }
            }
        }
        let executor = this
            .completion_executor
            .lock()
            .unwrap()
            .as_ref()
            .and_then(Weak::upgrade);
        // As with ordinary runs, fence replacement through commit. Release the
        // child lock before driving any new intents, including the discovered call.
        let valid = this.check(false) == Some(generation);
        let committed = {
            let child = this.machine_child.lock().unwrap();
            if !valid {
                completion = json!({"kind":"lease-expired","sent":sent});
            } else if !child
                .as_ref()
                .is_some_and(|c| Arc::ptr_eq(&c.session, &session))
            {
                completion = json!({"kind":"missing"});
            } else if discovery && completion["kind"] == "result" {
                session.discovered.lock().unwrap().insert(key.clone());
            }
            shell.commit_input(
                json!({"kind":"complete","invocation":key.0,
                "attempt":key.1,"completion":completion}),
                true,
            )
        };
        if let Err(error) = committed.and_then(|next| {
            shell.drive_committed(
                next.intents,
                next.notifications,
                next.guard_asks,
                next.fault_endings.is_some(),
                executor.as_deref().unwrap_or(&this),
            )
        }) {
            this.errors.lock().unwrap().push(error);
        }
        if discovery {
            session.discovered.lock().unwrap().remove(&key);
        }
    });
    Ok(Some(Execution::Deferred))
}

fn clear_strings(value: &mut Value) {
    use zeroize::Zeroize;
    match value {
        Value::String(s) => s.zeroize(),
        Value::Array(a) => a.iter_mut().for_each(clear_strings),
        Value::Object(m) => m.values_mut().for_each(clear_strings),
        _ => {}
    }
}
pub(crate) fn safe_bindings(
    shell: &Shell,
    state: &State,
    config: &Value,
    item: &Value,
) -> Result<(BTreeMap<String, String>, BTreeMap<String, String>)> {
    let env = launch_bindings(config, &item["environment"])?;
    let arguments = launch_bindings(config, &item["packageArguments"])?;
    let reserved = |k: &str| {
        [
            "CONDUIT_URL",
            "CONDUIT_HOME",
            "CONDUIT_ISOLATION",
            "CONDUIT_IDENTITY_DIR",
        ]
        .iter()
        .any(|x| x.eq_ignore_ascii_case(k))
            || k.contains(['=', '\0'])
    };
    fn private(shell: &Shell, state: &State, v: &Value) -> bool {
        match v {
            Value::String(s) => {
                s.contains(&shell.config.controller_url)
                    || shell.client_credential(state, s)
                    || s.contains("PRIVATE KEY-----")
                    || s.contains("BEGIN CERTIFICATE")
            }
            Value::Array(a) => a.iter().any(|v| private(shell, state, v)),
            Value::Object(m) => {
                v["isSecret"] == true || m.values().any(|v| private(shell, state, v))
            }
            _ => false,
        }
    }
    if private(shell, state, config)
        || item["environment"]
            .as_object()
            .is_some_and(|m| m.keys().any(|k| reserved(k)))
        || item["package"]["environmentVariables"]
            .as_array()
            .is_some_and(|a| a.iter().any(|v| v["name"].as_str().is_some_and(reserved)))
        || private(shell, state, item)
        || private(shell, state, &json!([env, arguments]))
    {
        return Err(INVALID.into());
    }
    Ok((env, arguments))
}
fn check_program(item: &Value) -> Result<()> {
    if item["plain"] == true || item.get("command").is_none() {
        return Err("Machine provider needs a command item (MCH-019). Select an item that is not plain and starts by command for start-instance.v1.".into());
    }
    Ok(())
}

fn provider<'a>(state: &'a State, shell: &Shell, id: &str, revision: &str) -> Result<&'a Value> {
    let op = format!("{}#start-instance.v1", shell.context.core_package);
    state
        .objects
        .iter()
        .find(|v| {
            v["kind"] == "Resource"
                && v.get("spec").is_none()
                && v["id"] == id
                && v["revision"] == revision
                && v["state"] != "retired"
                && v["resolved_implementations"].get(&op).is_some()
        })
        .ok_or_else(|| STALE.into())
}
// An admission supplied when the child attached can expire before
// discovery, delivery, a reply or autonomous cleanup. Recheck the durable
// binding each time. Only unfounded, direct role fixtures model reservations
// held by a separate controller.
fn tracked_binding(state: &State, b: &Committed, launch_epoch: u64) -> Result<bool> {
    let Some(k) = conduit_controller::instances::recorded_key(state, &b.instance) else {
        #[cfg(feature = "store-checks")]
        if matches!(state.trust, conduit_controller::authority::Trust::Empty)
            && state
                .objects
                .iter()
                .any(|m| m["id"] == b.machine && m["state"] == "registered")
        {
            return Ok(false);
        }
        return Err(STALE.into());
    };
    if k.object != b.object
        || k.machine != b.machine
        || k.provider != b.provider
        || k.runtime.as_ref() != Some(&b.runtime)
        || k.epoch != launch_epoch
        || k.placement != b.attempt
    {
        return Err(STALE.into());
    }
    if conduit_controller::machines::admitted_runtime(state, &k.machine) != Some(&b.runtime) {
        return Err(
            "Guest binding revoked (MCH-026). Inspect the Machine before further use.".into(),
        );
    }
    Ok(true)
}

fn check(
    inner: &Inner,
    shell: &Shell,
    b: &Committed,
    a: &Admission,
    launch_epoch: u64,
) -> Result<()> {
    if b.runtime.is_empty() || b.runtime != a.runtime {
        return Err("Missing or changed runtime identity (MCH-026). Check the Machine's admission before calling its provider.".into());
    }
    if b.machine != a.machine
        || [b.object.as_str(), &b.instance, &b.attempt, &a.machine].contains(&"")
        || inner.stopping.load(Ordering::SeqCst)
        || shell.epoch()? != b.epoch
        || inner.check(false) != Some(b.generation)
    {
        return Err(STALE.into());
    }
    if !matches!(a.isolation.as_str(), "container" | "vm") {
        return Err(GUEST.into());
    }
    let state = shell.state()?;
    tracked_binding(&state, b, launch_epoch)?;
    let host = state
        .objects
        .iter()
        .find(|v| v["kind"] == "Machine" && v["first_start"] == true && v.get("spec").is_none())
        .ok_or(GUEST)?;
    if host["id"] != a.host || host["id"] == a.machine {
        return Err(GUEST.into());
    }
    let m = state
        .objects
        .iter()
        .find(|v| v["id"] == a.machine)
        .ok_or(GUEST)?;
    if m["kind"] != "Machine"
        || !conduit_controller::registration::provider_guest(
            m,
            &a.isolation,
            &shell.context.core_package,
        )
        || m.get("host")
            .is_some_and(|h| h["id"] != a.host && *h != a.host)
        || m["platform"] != a.platform
    {
        return Err(GUEST.into());
    }
    let program = provider(&state, shell, &b.provider, &b.revision)?;
    conduit_controller::registration::provider_host(program, host, &shell.context.core_package)
}
impl Runner {
    /// LIF-036 fixture. Carry the durable reservations into a fresh test
    /// store at a later epoch, without carrying the previous role child.
    #[cfg(feature = "store-checks")]
    pub fn test_next_provider_epoch(&self, directory: &Path) {
        use crate::store::{Store, backend::Marker};
        let shell = self.inner.shell.upgrade().unwrap();
        self.inner.machine_child.lock().unwrap().take();
        let mut role = self.inner.role.lock().unwrap();
        let mut writer = shell.writer.lock().unwrap();
        let mut saved = writer.store.read().unwrap();
        let backend = crate::store_checks::kind().into();
        let mut marker = Marker::of(backend);
        marker.epoch = saved.epoch + 1;
        let pool = saved
            .state
            .objects
            .iter_mut()
            .find(|o| o["kind"] == "Pool" && o["name"] == "core")
            .unwrap();
        pool["status"]["epoch"] = json!(marker.epoch);
        let next = Store::open(directory, backend, marker).unwrap();
        assert!(!next.has_commit().unwrap());
        next.write_state(&saved.state, &saved.output_times).unwrap();
        assert_eq!(next.snapshot().unwrap().instances, saved.state.instances);
        writer.store = next;
        drop(writer);
        // The fresh instruction and lease share an epoch. Only the
        // reservation keeps the epoch of the original launch.
        let mut fence = self.inner.fence.lock().unwrap();
        *role = Role::attach(Arc::downgrade(&shell), &mut fence).unwrap();
        assert_eq!(role.current().epoch, saved.epoch + 1);
    }

    #[cfg(feature = "store-checks")]
    pub fn test_machine_provider_closed(&self) -> bool {
        let child = self.inner.machine_child.lock().unwrap();
        let provider = child.as_ref().expect("missing test provider");
        provider.session.closed.load(Ordering::Acquire)
    }

    pub fn role_generation(&self) -> Result<u64> {
        self.inner.check(false).ok_or_else(|| STALE.into())
    }
    /// Direct role fixtures only. The controller attaches from provider_later.
    #[cfg(feature = "store-checks")]
    pub fn attach_provider(
        &self,
        binding: Committed,
        admission: Admission,
    ) -> Result<Provider<'_>> {
        self.inner.attach(binding.epoch, binding, admission)
    }
}
impl Inner {
    fn attach(
        self: &Arc<Self>,
        launch_epoch: u64,
        binding: Committed,
        admission: Admission,
    ) -> Result<Provider<'_>> {
        let _attach = self.machine_attach.lock().unwrap();
        let shell = self.shell.upgrade().ok_or(UNAVAILABLE)?;
        check(self, &shell, &binding, &admission, launch_epoch)?;
        let state = shell.state()?;
        let p = provider(&state, &shell, &binding.provider, &binding.revision)?;
        let selection = &p["resolved_implementations"]
            [format!("{}#start-instance.v1", shell.context.core_package)];
        let item = &selection["item"];
        check_program(item)?;
        if p.get("machine").is_some() {
            return Err(
                "Machine provider needs a private role child (MCH-019). Remove document placement."
                    .into(),
            );
        }
        let (mut env, _) = safe_bindings(&shell, &state, &p["config"], item)?;
        let home = self.directory.join("providers");
        private_directory(&home)?;
        let home = home.join(
            Uuid::parse_str(&binding.provider)
                .map_err(|_| STALE)?
                .to_string(),
        );
        private_directory(&home)?;
        env.insert("CONDUIT_HOME".into(), home.to_string_lossy().into());
        env.insert("CONDUIT_ISOLATION".into(), "none".into());
        let (program, args) = self.command(item, &binding.provider, &state)?;
        let selected = json!({"program":program,"args":args,"item":item});
        let old = {
            let mut child = self.machine_child.lock().unwrap();
            if let Some(old) = child.as_mut() {
                let refusal = supervised_refusal(&old.binding, &binding);
                if refusal == Some(STALE) {
                    return Err(STALE.into());
                }
                if old.binding.provider == binding.provider && old.program == selected {
                    if !old.session.closed.load(Ordering::Acquire) {
                        old.binding.revision = binding.revision.clone();
                        return Ok(Provider {
                            inner: self,
                            session: old.session.clone(),
                            admission,
                            binding,
                            launch_epoch,
                        });
                    }
                } else {
                    let mut live = conduit_controller::instances::live_for_provider(
                        &state,
                        &old.binding.provider,
                    )
                    .into_iter()
                    .map(|k| k.instance)
                    .collect::<BTreeSet<_>>();
                    live.extend(old.session.active.lock().unwrap().keys().cloned());
                    can_replace(live)?;
                }
            }
            child.take()
        };
        let mut retained = None;
        if let Some(old) = old {
            if old.binding.provider == binding.provider && old.program == selected {
                retained = Some((
                    old.session.pins.lock().unwrap().clone(),
                    old.session.active.lock().unwrap().clone(),
                ));
            }
            self.handle
                .block_on(old.session.close(shell.config.stop_grace));
        }
        let session = Arc::new(self.handle.block_on(Session::open(
            self,
            &program,
            &args,
            &home,
            &env,
            shell.config.initialize_timeout,
            (Launch::MachineProvider, "machine-provider"),
        ))?);
        if let Some((pins, active)) = retained {
            session
                .reinspect
                .lock()
                .unwrap()
                .extend(active.keys().cloned());
            *session.pins.lock().unwrap() = pins;
            *session.active.lock().unwrap() = active;
        }
        check(self, &shell, &binding, &admission, launch_epoch)?;
        *self.machine_child.lock().unwrap() = Some(Supervised {
            program: selected,
            binding: ChildBinding::from(&binding),
            session: session.clone(),
        });
        Ok(Provider {
            inner: self,
            session,
            admission,
            binding,
            launch_epoch,
        })
    }
}
impl Report {
    fn completion(self, bridge: Option<&str>) -> Value {
        json!({"kind":"provider-reply","record":self.record,"observation":self.observation,"bridge":bridge})
    }
}
impl Provider<'_> {
    fn check(&self, shell: &Shell, b: &Committed) -> Result<()> {
        if b.provider != self.binding.provider
            || b.revision != self.binding.revision
            || b.generation != self.binding.generation
            || b.epoch != self.binding.epoch
        {
            return Err(STALE.into());
        }
        check(self.inner, shell, b, &self.admission, self.launch_epoch)?;
        if !self
            .inner
            .machine_child
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|child| Arc::ptr_eq(&child.session, &self.session))
        {
            return Err(STALE.into());
        }
        let mut attempts = self.session.attempts.lock().unwrap();
        let attempt = attempts
            .entry(b.attempt.clone())
            .or_insert_with(|| b.clone());
        if attempt.revision != b.revision {
            attempt.revision = b.revision.clone();
        }
        if attempt != b {
            return Err(STALE.into());
        }
        Ok(())
    }
    fn launch(
        &self,
        shell: &Shell,
        state: &State,
        b: &Committed,
        input: &mut Value,
    ) -> Result<Pin> {
        if state
            .objects
            .iter()
            .any(|m| m["id"] == b.machine && m["state"] == "retired")
        {
            return Err(PLACEMENT.into());
        }
        let subject = state
            .objects
            .iter()
            .find(|v| {
                v["id"] == b.object
                    && v.get("spec").is_none()
                    && matches!(v["kind"].as_str(), Some("Agent" | "Resource"))
                    && v["state"] != "retired"
            })
            .ok_or(PLACEMENT)?;
        if subject["machine"]["id"] != b.machine {
            return Err(PLACEMENT.into());
        }
        let selected = subject["resolved_implementations"]
            .as_object()
            .and_then(|m| {
                m.values().find(|s| {
                    s["item"].get("command").is_some() || s["item"].get("package").is_some()
                })
            })
            .ok_or("Missing held program (INST-001). Check the selected item.")?;
        let mut item = &selected["item"];
        if conduit_controller::selected_relative_program(subject, selected) {
            let name = selected["selection"].as_str().unwrap_or("implementation");
            let (package, original) =
                state
                    .selected_package_item(subject, selected)
                    .ok_or_else(|| {
                        format!("Install the archive for relative item {name} (INST-001).")
                    })?;
            let key = name.rsplit('#').next().unwrap();
            let program = package
                .programs
                .get(key)
                .ok_or("Missing installed program (MAN-013)")?
                .path(key, "guest", Some(&self.admission.platform))?;
            input["program"] = json!(program);
            input["archive"] = shell
                .writer
                .lock()
                .map_err(|_| UNAVAILABLE)?
                .store
                .archive_descriptor(&package.package.digest)
                .map_err(|_| "Restore the installed archive (INST-004).")?;
            item = original;
        }
        let (env, arguments) = safe_bindings(shell, state, &subject["config"], item)?;
        input["item"] = item.clone();
        input["environment"] = json!(env);
        input["packageArguments"] = json!(arguments);
        let (identity, pin) = shell.authority.guest_identity(&b.object)?;
        input["identity"] = identity;
        Ok(pin)
    }
    /// Blocks; never call from an async context.
    pub fn call(&self, b: &Committed, op: Operation, enclosing: Option<Enclosing<'_>>) -> Report {
        self.call_checked(b, op, enclosing, || Ok(()))
    }
    fn call_checked(
        &self,
        b: &Committed,
        op: Operation,
        enclosing: Option<Enclosing<'_>>,
        claim: impl FnOnce() -> Result<()>,
    ) -> Report {
        let mut data = json!({"instance":b.instance,"machine":b.machine,"provider":b.provider,"attempt":b.attempt,"operation":self.inner.shell.upgrade().map(|s|format!("{}#{}",s.context.core_package,op.name()))});
        if let Some(e) = &enclosing {
            data["invocation"] = json!(e.invocation);
            if let Some(caller) = e.caller {
                data["caller"] = json!(caller);
            }
        }
        let sent = AtomicBool::new(false);
        let result = self
            .inner
            .handle
            .block_on(self.exchange(b, op, enclosing, &sent, claim));
        let observation = record_answer(result, sent.load(Ordering::Acquire), &mut data);
        Report {
            record: json!({"type":"provider-call","subject":b.object,"data":data}),
            observation,
            binding: b.clone(),
        }
    }
    async fn exchange(
        &self,
        b: &Committed,
        op: Operation,
        enclosing: Option<Enclosing<'_>>,
        sent: &AtomicBool,
        claim: impl FnOnce() -> Result<()>,
    ) -> Result<Reply> {
        let shell = self.inner.shell.upgrade().ok_or(UNAVAILABLE)?;
        self.check(&shell, b)?;
        let c = &shell.context;
        let name = op.name();
        let meta = |key: &str| format!("{}{key}", c.meta_prefix);
        let ext = meta("implementation-interface");
        let mut settings = json!({"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":{"extensions":{&ext:{"revision":"v0"}}}});
        let found = self
            .session
            .rpc("server/discover", json!({"_meta":settings}), || {
                self.check(&shell, b)
            })
            .await?;
        require_interface(&found, &ext)?;
        let state = shell.state()?;
        let p = provider(&state, &shell, &b.provider, &b.revision)?;
        let qualified = format!("{}#{name}", c.core_package);
        if p["resolved_implementations"][&qualified]["selection"]
            != p["resolved_implementations"][format!("{}#start-instance.v1", c.core_package)]["selection"]
        {
            return Err(STALE.into());
        }
        settings[meta("operation")] = json!(qualified);
        settings[meta("object")] = json!(b.provider);
        settings[meta("config")] = p["config"].clone();
        settings[meta("revision")] = json!(b.revision);
        if let Some(e) = enclosing {
            settings[meta("invocation")] = json!(e.invocation);
            if let Some(caller) = e.caller {
                settings[meta("caller")] = json!(caller);
            }
        }
        let mut input = json!({"instance":b.instance,"object":b.object,"machine":b.machine,"runtimeIdentity":b.runtime});
        if let Some(facts) = conduit_controller::machines::guest_facts(&state, &b.machine) {
            input["facts"] = facts;
        }
        let candidate = if op == Operation::Start {
            Some(self.launch(&shell, &state, b, &mut input)?)
        } else {
            None
        };
        let schemas = &c.core_environment.scopes["core"].contracts[name]["spec"];
        let valid = |key: &str, v: &Value| {
            schemas.get(key).is_some_and(|s| {
                c.core_environment
                    .valid("core", s, v, &c.core_package)
                    .unwrap_or(false)
            })
        };
        if !valid("inputSchema", &input) {
            clear_strings(&mut input);
            return Err("Invalid held provider input (INST-001). Check the selection.".into());
        }
        let mut params = json!({"name":name,"_meta":settings});
        params["arguments"] = input;
        let answer = self
            .session
            .rpc("tools/call", params, || {
                self.check(&shell, b)?;
                claim()?;
                if op == Operation::Start {
                    self.session
                        .active
                        .lock()
                        .unwrap()
                        .insert(b.instance.clone(), b.clone());
                }
                sent.store(true, Ordering::Release);
                Ok(())
            })
            .await
            .map_err(|_| AMBIGUOUS)?;
        let reply = answered(
            &answer,
            &c.meta_prefix,
            op,
            b,
            |v| valid("outputSchema", v),
            || self.check(&shell, b),
        )?;
        if !reply.stale
            && ((op == Operation::Start && reply.outcome == "failed")
                || reply
                    .observation
                    .as_ref()
                    .is_some_and(|obs| obs["state"] == "stopped"))
        {
            self.session.active.lock().unwrap().remove(&b.instance);
        }
        if let Some(observation) = &reply.observation {
            if op == Operation::Inspect && observation["state"] == "running" {
                self.session.reinspect.lock().unwrap().remove(&b.instance);
            }
            let mut pins = self.session.pins.lock().unwrap();
            if let Some(pin) = candidate
                && observation["existing"] == false
            {
                pins.entry(b.instance.clone()).or_insert(pin);
            } else if observation["state"] == "stopped" {
                pins.remove(&b.instance);
            }
        }
        Ok(reply)
    }
}
fn answered(
    answer: &Value,
    prefix: &str,
    op: Operation,
    b: &Committed,
    valid: impl FnOnce(&Value) -> bool,
    recheck: impl FnOnce() -> Result<()>,
) -> Result<Reply> {
    // A stale binding invalidates the observation, not the provider's answer.
    let result = interpret(answer, prefix, op, b, valid);
    if recheck().is_ok() {
        return result;
    }
    let mut reply = result.map_err(|_| format!("{AMBIGUOUS} {STALE}"))?;
    reply.observation = None;
    reply.stale = true;
    Ok(reply)
}

fn record_answer(result: Result<Reply>, sent: bool, data: &mut Value) -> Option<Value> {
    let mut observation = None;
    match result {
        Ok(reply) => {
            reply.record(data);
            observation = reply.observation;
        }
        Err(reason) => {
            data["outcome"] = json!(if sent { "unknown" } else { "unavailable" });
            data["reason"] = json!(reason);
        }
    }
    observation
}

// Classify only local failures before a claim. After the claim, a
// transport error cannot prove that the effect did not happen.
pub(crate) fn erasure_rule(error: &str) -> &'static str {
    if error == STALE {
        "MCH-036"
    } else if error == INVALID {
        "IFC-057"
    } else if error.starts_with("Missing held provider Type (CTR-017)") {
        "CTR-017"
    } else if error.starts_with(CHANGED) || error.starts_with("PRV-013:") {
        "PRV-013"
    } else if error.starts_with("IFC-037:") {
        "IFC-037"
    } else if error.starts_with("LIF-035:") {
        "LIF-035"
    } else if error.starts_with("REC-007:") {
        "REC-007"
    } else if error.contains("(MCH-019") {
        "MCH-019"
    } else if error.contains("(MCH-026") {
        "MCH-026"
    } else {
        "IFC-055"
    }
}

fn require_erasure(found: &Value, ext: &str) -> Result<()> {
    require_interface(found, ext)?;
    if found["result"]["capabilities"]["extensions"][ext]["resourceErasure"] != "v1" {
        return Err(UNAVAILABLE.into());
    }
    Ok(())
}

fn require_interface(found: &Value, ext: &str) -> Result<()> {
    if !found["result"]["supportedVersions"]
        .as_array()
        .is_some_and(|a| a.iter().any(|v| v == "2026-07-28"))
        || found["result"]["capabilities"]["extensions"][ext]["revision"] != "v0"
    {
        return Err(
            "Missing implementation-interface v0 (IFC-055). Install a compatible provider.".into(),
        );
    }
    Ok(())
}
#[derive(Debug)]
struct Reply {
    outcome: &'static str,
    observation: Option<Value>,
    reason: Option<&'static str>,
    stale: bool,
    rejected_extension: bool,
}
impl Reply {
    fn record(&self, data: &mut Value) {
        data["outcome"] = json!(self.outcome);
        if self.stale {
            data["stale"] = json!(true);
            data["reason"] = json!(match self.reason {
                Some(reason) => format!("{reason} {STALE}"),
                None => STALE.to_owned(),
            });
        } else if let Some(reason) = self.reason {
            data["reason"] = json!(reason);
        }
        if self.rejected_extension {
            data["extensionRevision"] = json!("v0");
        }
    }
}

// Only recognized causes select local wording. Never copy child text or arbitrary metadata.
fn failure(cause: Option<&str>) -> &'static str {
    if let Some((_, _, text)) = conduit_controller::lifecycle::UNSUPPORTED_FORMS
        .iter()
        .find(|(id, _, _)| Some(*id) == cause)
    {
        return text;
    }
    match cause {
        Some("input") => "Invalid call (IFC-055). Check the operation schema and committed IDs.",
        Some("metadata") => {
            "Invalid metadata (IFC-055). Refresh the provider object, configuration and revision."
        }
        Some("identity") => {
            "Invalid identity (IFC-057). Check the subject, audience and separate recipients."
        }
        Some("runtime") => {
            "Conflicting runtime identity (MCH-026). Check the Machine's original admission."
        }
        Some("ledger") => "Ledger unavailable (INST-005). Restore the ledger and reconcile stops.",
        Some("subject") => "Conflicting Instance ID (INST-008). Check the committed IDs.",
        Some("ended") => "Ended Instance (PRV-010). Reserve a fresh ID.",
        Some("stage") => {
            "Staging failed (INST-003). Check the selected program and provider settings."
        }
        Some("delivery") => "Private delivery failed (IFC-057). Check the attached stream.",
        Some("start") => "Start failed (INST-004). Check the program before a fresh start.",
        Some("stop") => {
            "Stop pending or start canceled (INST-005). Confirm the end before a fresh start."
        }
        _ => {
            "Provider rejected the operation (IFC-055). Check the held selection and provider configuration."
        }
    }
}

fn interpret(
    answer: &Value,
    prefix: &str,
    op: Operation,
    b: &Committed,
    valid: impl FnOnce(&Value) -> bool,
) -> Result<Reply> {
    if let Some(error) = answer.get("error") {
        if answer.get("result").is_some()
            || error["code"] != -32021
            || !error["message"].is_string()
            || !super::provider::capability_performed_nothing(&error["data"])
        {
            return Err(AMBIGUOUS.into());
        }
        let rejected_extension = error["data"]["requiredCapabilities"]["extensions"]
            .get(format!("{prefix}implementation-interface"))
            .is_some();
        let reason = if rejected_extension {
            "Provider rejected implementation-interface v0 (IFC-008). Install a compatible provider."
        } else {
            "Required capability missing (IFC-047). Check the provider's required capabilities."
        };
        return Ok(Reply {
            outcome: "failed",
            observation: None,
            reason: Some(reason),
            stale: false,
            rejected_extension,
        });
    }
    let r = &answer["result"];
    let typed = super::provider::tool_result(r).ok_or(AMBIGUOUS)?;
    if r["_meta"].get(format!("{prefix}reason")).is_some() {
        return Err(AMBIGUOUS.into());
    }
    let output = typed.structured_content.unwrap_or(&Value::Null);
    let outcome = match (
        r["_meta"][format!("{prefix}outcome")].as_str(),
        typed.is_error,
    ) {
        (Some("succeeded"), None | Some(false)) => "succeeded",
        // IFC-009 and OPS-007. Only success requires outputs. A failure's structured
        // content (including diagnostics) supplies neither an observation nor a cause.
        (Some("failed"), Some(true)) => {
            return Ok(Reply {
                outcome: "failed",
                observation: None,
                reason: Some(failure(r["_meta"][format!("{prefix}cause")].as_str())),
                stale: false,
                rejected_extension: false,
            });
        }
        (Some("unknown"), Some(true)) if output.is_null() => {
            return Err(AMBIGUOUS.into());
        }
        (Some("unknown"), Some(true)) if op == Operation::Stop => "unknown",
        _ => return Err(AMBIGUOUS.into()),
    };
    if !valid(output)
        || output["instance"] != b.instance
        || (op == Operation::Inspect
            && (output["source"] != b.provider
                || (output["state"] != "unknown" && output.get("observedAt").is_none())
                || (output["state"] == "stopped" && output.get("url").is_some())
                || (output["state"] != "stopped"
                    && ["exitCode", "signal", "outOfMemory", "expired"]
                        .iter()
                        .any(|key| output.get(key).is_some()))
                || output.get("providerId").is_some_and(|v| {
                    v.as_str().is_none_or(|id| {
                        id.len() > 128
                            || !id
                                .bytes()
                                .all(|c| c.is_ascii_alphanumeric() || b"-_:.".contains(&c))
                    })
                })))
        || (op == Operation::Stop && (output["state"] == "stopped") != (outcome == "succeeded"))
    {
        return Err(AMBIGUOUS.into());
    }
    if output
        .get("url")
        .is_some_and(|v| !v.as_str().is_some_and(loopback_gate))
    {
        return Err(AMBIGUOUS.into());
    }
    Ok(Reply {
        outcome,
        observation: Some(output.clone()),
        reason: (outcome == "unknown").then_some(
            "Stop unconfirmed (INST-005). Inspect this Instance and reconcile the stop.",
        ),
        stale: false,
        rejected_extension: false,
    })
}

fn loopback_gate(url: &str) -> bool {
    url.strip_prefix("https://127.0.0.1:")
        .and_then(|s| s.strip_suffix("/mcp"))
        .and_then(|p| p.parse::<u16>().ok())
        .is_some_and(|p| p != 0)
}
impl Provider<'_> {
    /// Use the same verifier and stdio bridge as other provider-backed runs. A failure here
    /// cannot change the provider's observation or authorize a replacement.
    pub fn bridge_call(
        &self,
        b: &Committed,
        report: &Report,
        name: &str,
        arguments: Value,
    ) -> Result<Value> {
        let inner = self.inner;
        let shell = inner.shell.upgrade().ok_or(UNAVAILABLE)?;
        self.check(&shell, b)?;
        let observation = report.observation.as_ref().ok_or(AMBIGUOUS)?;
        if self.session.closed.load(Ordering::Acquire)
            || self.session.reinspect.lock().unwrap().contains(&b.instance)
            || report.binding != *b
            || observation["instance"] != b.instance
            || report.record["subject"] != b.object
            || report.record["data"]["machine"] != b.machine
            || observation["state"] != "running"
        {
            return Err(STALE.into());
        }
        let url = observation["url"]
            .as_str()
            .filter(|u| loopback_gate(u))
            .ok_or("The running Instance supplied no URL to prove (IFC-060).")?;
        let pin = self.session.pins.lock().unwrap().get(&b.instance).cloned()
            .ok_or("No gate certificate is bound to this Instance (IFC-060). Inspect the original start.")?;
        let parent = inner.directory.join("http-bridges");
        private_directory(&parent).map_err(
            |_| "The bridge could not be started (IFC-017). Check the private directory.",
        )?;
        let directory = super::provider::BridgeDirectory(parent.join(Uuid::new_v4().to_string()));
        private_directory(&directory.0)?;
        crate::store::atomic_write(&directory.0, "pin", pin.line().as_bytes())?;
        for (name, value) in shell.authority.bridge_files(&b.object)? {
            crate::store::atomic_write(&directory.0, &name, value.as_bytes())?;
        }
        let env = BTreeMap::from([
            (
                "HTTP_BRIDGE_DIR".into(),
                directory.0.to_string_lossy().into_owned(),
            ),
            ("CONDUIT_ISOLATION".into(), self.admission.isolation.clone()),
        ]);
        self.inner.handle.block_on(async {
            let session = Session::open(
                inner,
                &inner.guard,
                &["__http-bridge".into(), url.into()],
                &inner.directory,
                &env,
                shell.config.initialize_timeout,
                (Launch::Bridge,report.record["data"]["invocation"].as_str().unwrap_or("bridge")),
            )
            .await.map_err(|_|"The gate could not be reached or proved (IFC-017, IFC-060). Check the Instance endpoint.")?;
            let result = session
                .rpc(
                    "tools/call",
                    json!({"name":name,"arguments":arguments}),
                    || self.check(&shell, b),
                )
                .await?;
            self.check(&shell, b)?;
            result
                .get("result")
                .cloned()
                .ok_or_else(|| UNAVAILABLE.into())
        })
    }
}

impl Session {
    async fn close(&self, grace: Duration) -> bool {
        self.draining.store(true, Ordering::Release);
        let clean = tokio::time::timeout(grace, async {
            // AsyncWrite shutdown can leave a pipe descriptor open. Give
            // the child EOF before waiting for a clean exit.
            drop(self.writer.lock().await.take());
            super::provider::bridge_exit_status(&self.group).await
        })
        .await
            == Ok(Some(0));
        self.group.stop();
        clean
    }

    // Lease expiry authorizes only cleanup of the original binding. Neither
    // discovery nor the stop can open a new session or start another unit.
    async fn cleanup(&self, shell: &Shell, b: &Committed) -> Result<()> {
        let c = &shell.context;
        let state = shell.state()?;
        let tracked = tracked_binding(&state, b, b.epoch)?;
        let p = provider(&state, shell, &b.provider, &b.revision)?;
        let op = Operation::Stop;
        let prefix = &c.meta_prefix;
        let ext = format!("{prefix}implementation-interface");
        let mut meta = json!({"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":{"extensions":{&ext:{"revision":"v0"}}}});
        let current = || {
            if shell.epoch()? == b.epoch
                && !self.closed.load(Ordering::Acquire)
                && tracked_binding(shell.state()?.as_ref(), b, b.epoch)? == tracked
            {
                Ok(())
            } else {
                Err(STALE.to_owned())
            }
        };
        require_interface(
            &self
                .rpc("server/discover", json!({"_meta":meta}), current)
                .await?,
            &ext,
        )?;
        meta[format!("{prefix}object")] = json!(b.provider);
        meta[format!("{prefix}operation")] = json!(format!("{}#{}", c.core_package, op.name()));
        meta[format!("{prefix}revision")] = json!(b.revision);
        meta[format!("{prefix}config")] = p["config"].clone();
        let mut input = json!({"object":b.object,"machine":b.machine,"instance":b.instance,"runtimeIdentity":b.runtime});
        if let Some(facts) = conduit_controller::machines::guest_facts(&state, &b.machine) {
            input["facts"] = facts;
        }
        let mut call = json!({"kind":"role-provider-stop","subject":b.object,"target":b.provider,"instance":b.instance});
        // An exit can precede cleanup. Keep receipts for the original
        // binding even when its program is no longer live (INST-005).
        let mut claimed = false;
        let answer = self
            .rpc(
                "tools/call",
                json!({"name":op.name(),"arguments":input,"_meta":meta}),
                || {
                    current()?;
                    if tracked {
                        shell.submit(call.clone(), &crate::MissingExecutor)?;
                    }
                    claimed = true;
                    Ok(())
                },
            )
            .await;
        // Discovery or the writer can veto the stop before any request
        // leaves the role. Only a claimed call can have a receipt.
        if !claimed {
            return answer.map(drop);
        }
        let schema =
            &c.core_environment.scopes["core"].contracts[op.name()]["spec"]["outputSchema"];
        let result = answer.and_then(|answer| {
            answered(
                &answer,
                prefix,
                op,
                b,
                |v| {
                    c.core_environment
                        .valid("core", schema, v, &c.core_package)
                        .unwrap_or(false)
                },
                current,
            )
        });
        let mut data = json!({});
        call["outputs"] = record_answer(result, true, &mut data).unwrap_or_else(|| json!({}));
        call["outcome"] = data["outcome"].clone();
        call["reason"] = data["reason"].clone();
        call["extensionRejected"] = json!(data["extensionRevision"] == "v0");
        if tracked {
            shell.submit(call, &crate::MissingExecutor)?;
        }
        Ok(())
    }
}

impl Inner {
    // Loss of the provider stream does not end a guest. A fresh role
    // observation must re-establish the route before any workload call.
    // Pin the child before taking the shell writer, as in dispatch completion.
    // The writer checks the route while deciding the workload claim.
    pub(super) fn guest_route<'a>(
        &'a self,
        key: &'a conduit_controller::instances::Key,
    ) -> impl Fn() -> bool + 'a {
        let child = key
            .runtime
            .as_ref()
            .map(|_| self.machine_child.lock().unwrap());
        move || {
            child.as_ref().is_none_or(|slot| {
                slot.as_ref().is_some_and(|child| {
                    child.binding.provider == key.provider
                        && !child.session.closed.load(Ordering::Acquire)
                        && !child
                            .session
                            .reinspect
                            .lock()
                            .unwrap()
                            .contains(&key.instance)
                        && child
                            .session
                            .pins
                            .lock()
                            .unwrap()
                            .contains_key(&key.instance)
                })
            })
        }
    }

    pub(super) fn is_provider_group(&self, group: &Arc<ProcessGroup>) -> bool {
        self.machine_child
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|child| Arc::ptr_eq(&child.session.group, group))
    }

    pub(super) async fn finish_provider(&self, lapse: bool) {
        let child = self.machine_child.lock().unwrap().take();
        let Some(child) = child else { return };
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        let session = &child.session;
        let grace = shell.config.stop_grace;
        let keys = shell
            .state()
            .map(|s| conduit_controller::instances::live_for_provider(&s, &child.binding.provider))
            .unwrap_or_default();
        if lapse {
            let active = session
                .active
                .lock()
                .unwrap()
                .values()
                .cloned()
                .collect::<Vec<_>>();
            let _ = tokio::time::timeout(grace.min(Duration::from_secs(3)), async {
                for b in active {
                    let _ = session.cleanup(&shell, &b).await;
                }
            })
            .await;
        }
        let clean = session.close(grace).await;
        for key in keys {
            let report = if lapse && clean {
                let observation = json!({"state":"ended","end":{"endCause":"lease-ended"}});
                json!({"kind":"instance-observed","key":key,"observation":observation})
            } else {
                json!({"kind":"instance-teardown","key":key,"groupAbsent":clean})
            };
            if shell.submit(report, &crate::MissingExecutor).is_err() {
                self.errors.lock().unwrap().push(format!("Instance {} shutdown evidence could not be committed (MCH-033). Inspect the Machine provider.",key.instance));
            }
        }
    }

    pub(super) fn provider_later(
        self: &Arc<Self>,
        intent: &Value,
        generation: u64,
    ) -> Result<Execution> {
        let shell = self.shell.upgrade().ok_or(UNAVAILABLE)?;
        let key = instance_key(intent)?;
        let operation = string(intent, "operation")?;
        let Some(op) = [Operation::Start, Operation::Inspect, Operation::Stop]
            .into_iter()
            .find(|op| operation == format!("{}#{}", shell.context.core_package, op.name()))
        else {
            return Ok(Execution::Missing);
        };
        let state = shell.state()?;
        let unavailable = || {
            Execution::SetupReport(
                json!({"kind":"provider-call-unavailable","operation":operation}),
            )
        };
        let Some(machine) = state
            .objects
            .iter()
            .find(|o| o["kind"] == "Machine" && o["id"] == key.machine)
        else {
            return Ok(unavailable());
        };
        let Some(pin) = conduit_controller::machines::admitted_runtime(&state, &key.machine) else {
            return Ok(unavailable());
        };
        let Some(isolation) =
            conduit_controller::machines::guest_isolation(machine, &shell.context.core_package)
        else {
            return Ok(unavailable());
        };
        if key.runtime.as_deref() != Some(pin) || key.provider != intent["provider"] {
            return Ok(unavailable());
        }
        let host = state
            .objects
            .iter()
            .find(|o| o["kind"] == "Machine" && o["first_start"] == true)
            .ok_or(GUEST)?;
        let admission = Admission {
            machine: key.machine.clone(),
            host: string(host, "id")?.into(),
            runtime: pin.into(),
            isolation: isolation.into(),
            platform: string(machine, "platform")?.into(),
        };
        let binding = Committed {
            object: key.object.clone(),
            instance: key.instance.clone(),
            provider: key.provider.clone(),
            revision: string(intent, "revision")?.into(),
            machine: key.machine.clone(),
            runtime: key.runtime.clone().unwrap(),
            epoch: intent["epoch"].as_u64().ok_or(STALE)?,
            generation,
            attempt: key.placement.clone(),
        };
        let start = {
            let mut runs = self.runs.lock().unwrap();
            if op == Operation::Stop {
                if !runs.matches_unit(&key.object, &key.instance) {
                    return Ok(unavailable());
                }
                if let Some(old) = runs.invalidate(&key.object)
                    && let Some(group) = old.initializing.get()
                {
                    group.stop();
                }
                if let Some(run) = runs.remove(&key.object) {
                    run.group.stop();
                }
            }
            let Ok(start) = runs.reserve_on(key.clone(), generation, isolation) else {
                return Ok(unavailable());
            };
            start
        };
        let send = if op == Operation::Stop {
            let (tx, rx) = std::sync::mpsc::channel();
            self.provider_stops
                .lock()
                .unwrap()
                .push((intent.clone(), rx));
            Some(tx)
        } else {
            None
        };
        let this = self.clone();
        let intent = intent.clone();
        self.handle.spawn_blocking(move || {
            let setup = intent["invocation"].as_str().unwrap_or_default();
            let operation = &intent["operation"];
            let mut veto = false;
            let mut claimed = false;
            let complete = || -> Result<Value> {
                // instance_key checked the epoch pair and permits a newer
                // instruction only for the last stop under LIF-036.
                let provider = this.attach(key.epoch, binding.clone(), admission)?;
                let enclosing = intent.get("caller").map(|caller| Enclosing {
                    invocation: setup,
                    caller: caller.as_str(),
                });
                let claim = || {
                    if op != Operation::Stop
                        && this.cancelled_setups.lock().unwrap().contains(setup)
                    {
                        return Err(STALE.into());
                    }
                    if !this.cut_retirement_stop(&intent) {
                        let ready = json!({"kind":"provider-call-ready","operation":operation,"placement":intent["placement"]});
                        let accepted = shell
                            .setup_report(setup, ready, &crate::MissingExecutor)?
                            .try_reply()?
                            .ok_or(STALE)?;
                        veto = accepted["placementLost"] == true;
                        if accepted["accepted"] != true {
                            return Err(STALE.into());
                        }
                    }
                    claimed = true;
                    if let Some(sent) = send {
                        let _ = sent.send(());
                    }
                    Ok(())
                };
                let response = provider.call_checked(&binding, op, enclosing, claim);
                if !claimed {
                    return Err(response.record["data"]["reason"]
                        .as_str()
                        .unwrap_or(UNAVAILABLE)
                        .into());
                }
                let mut bridge = None;
                if let Some(obs) = response.observation.as_ref() {
                    if obs["state"] == "running" {
                        let pin = provider
                            .session
                            .pins
                            .lock()
                            .unwrap()
                            .get(&binding.instance)
                            .cloned();
                        let status = this.handle.block_on(this.inspect_bridge(
                            &start,
                            setup,
                            obs["url"].as_str(),
                            operation.as_str().unwrap(),
                            pin,
                            &start.label(),
                        ));
                        bridge = match status {
                            super::provider::BridgeStart::Reached => None,
                            super::provider::BridgeStart::Unproved => Some("IFC-060"),
                            super::provider::BridgeStart::Uninitialized => Some("IFC-017"),
                        };
                    } else if obs["state"] == "stopped" {
                        let mut runs = this.runs.lock().unwrap();
                        if runs.reserved(&start) {
                            runs.providers.remove(&key.object);
                            if let Some(run) = runs.remove(&key.object) {
                                run.group.stop();
                            }
                        }
                    }
                }
                Ok(response.completion(bridge))
            };
            let report = complete().unwrap_or_else(|e| {
                this.errors
                    .lock()
                    .unwrap()
                    .push(format!("{}: {e}", start.label()));
                if veto {
                    json!({"kind":"placement-lost","placement":key.placement})
                } else {
                    json!({"kind":"provider-call-unavailable","operation":operation})
                }
            });
            let executor = this
                .completion_executor
                .lock()
                .unwrap()
                .as_ref()
                .and_then(Weak::upgrade);
            if let Err(e) = this.report_start(
                &shell,
                start,
                setup,
                report,
                None,
                executor.as_deref().unwrap_or(&this),
            ) {
                this.errors.lock().unwrap().push(e);
            }
        });
        Ok(Execution::Deferred)
    }
}
// This provider-only call is negotiated on the same supervised connection
// that receives it. Never pass the enclosing route, key or confirmation.
impl super::MachineDispatch<'_> {
    pub(crate) fn erase(
        &self,
        shell: &Shell,
        intent: &Value,
        claim: impl FnOnce() -> Result<()>,
    ) -> Result<Value> {
        let pin = &intent["binding"];
        let state = shell.state()?;
        let m = state
            .objects
            .iter()
            .find(|m| m["id"] == pin["machine"])
            .ok_or(GUEST)?;
        let host = state
            .objects
            .iter()
            .find(|m| m["first_start"] == true && m["kind"] == "Machine")
            .ok_or(GUEST)?;
        let admission = Admission {
            machine: string(pin, "machine")?.into(),
            host: string(host, "id")?.into(),
            runtime: string(pin, "runtimeIdentity")?.into(),
            platform: string(m, "platform")?.into(),
            isolation: conduit_controller::machines::guest_isolation(
                m,
                &shell.context.core_package,
            )
            .ok_or(GUEST)?
            .into(),
        };
        // The role checks the original placement and launch epoch against
        // the signed storage owner. The erasure itself uses the current epoch
        // and its own invocation and attempt at handoff.
        let instance = string(pin, "instance")?;
        let key = conduit_controller::instances::recorded_key(&state, instance).ok_or(STALE)?;
        let b = Committed {
            object: string(pin, "resourceId")?.into(),
            instance: instance.into(),
            provider: string(pin, "provider")?.into(),
            revision: string(pin, "providerRevision")?.into(),
            machine: admission.machine.clone(),
            runtime: admission.runtime.clone(),
            epoch: intent["epoch"].as_u64().ok_or(STALE)?,
            generation: self.0.check(false).ok_or(STALE)?,
            attempt: key.placement.clone(),
        };
        provider(&state, shell, &b.provider, &b.revision)
            .map_err(|_| "PRV-013: missing original provider revision")?;
        let connection = self.0.attach(key.epoch, b.clone(), admission)?;
        self.0.handle.block_on(async {
            let c = &shell.context;
            let meta = |name: &str| format!("{}{name}", c.meta_prefix);
            let ext = meta("implementation-interface");
            let mut settings = json!({
                "io.modelcontextprotocol/protocolVersion":"2026-07-28",
                "io.modelcontextprotocol/clientCapabilities":{
                    "extensions":{&ext:{"revision":"v0","resourceErasure":"v1"}}
                }
            });
            let found = connection
                .session
                .rpc("server/discover", json!({"_meta":settings}), || {
                    connection.check(shell, &b)
                })
                .await?;
            require_erasure(&found, &ext).map_err(|_| "IFC-037: missing erasure extension")?;
            let p = provider(&state, shell, &b.provider, &b.revision)?;
            settings[meta("operation")] = json!(format!("{}#erase-resource.v1", c.core_package));
            settings[meta("object")] = json!(b.provider);
            settings[meta("revision")] = json!(b.revision);
            settings[meta("config")] = p["config"].clone();
            settings[meta("invocation")] = intent["invocation"].clone();
            settings[meta("caller")] = intent["caller"].clone();
            let params = json!({"name":"erase-resource.v1",
                "arguments":conduit_controller::cleanup::input(pin),"_meta":settings});
            let answer = connection
                .session
                .rpc("tools/call", params, || {
                    connection.check(shell, &b)?;
                    claim()
                })
                .await?;
            connection.check(shell, &b)?;
            if answer.get("error").is_some() {
                return Err(AMBIGUOUS.into());
            }
            Ok(answer["result"].clone())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    mod blocks {
        include!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/provider_calls/blocks.rs"
        ));
    }
    mod inspection {
        include!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/provider_calls/inspection.rs"
        ));
    }

    // Each case here takes milliseconds, so this reader runs every generated row.
    fn runs_row(_: &Value) -> bool {
        true
    }

    fn check_cases(cases: impl IntoIterator<Item = inspection::Case>) {
        cases.into_iter().for_each(check_case);
    }

    fn check_case(case: inspection::Case) {
        // Exercise the session's line reader and waiter routing, including EOF
        // immediately after the response. Silence advances only the test clock.
        let answer = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .start_paused(true)
            .build()
            .unwrap()
            .block_on(async {
                let (mut peer, stream) = tokio::io::duplex(4096);
                let waiters = Waiters::default();
                let (send, receive) = oneshot::channel();
                waiters.lock().unwrap().insert("request".into(), send);
                tokio::spawn(async move {
                    Session::read_replies(BufReader::new(stream), &waiters).await;
                    waiters.lock().unwrap().clear();
                });
                if let Some(mut reply) = case.reply(true) {
                    if reply.get("id").is_none() {
                        reply["id"] = json!("request");
                    }
                    peer.write_all(format!("{reply}\n").as_bytes())
                        .await
                        .unwrap();
                }
                if case.eof() {
                    peer.shutdown().await.unwrap();
                }
                tokio::time::timeout(Duration::from_secs(3), receive)
                    .await
                    .ok()
                    .and_then(|r| r.ok())
            });
        let result = answer
            .ok_or_else(|| AMBIGUOUS.to_owned())
            .and_then(|answer| {
                answered(
                    &answer,
                    "io.github.shrav-k.conduit/",
                    Operation::Inspect,
                    &test_binding(),
                    |v| v["state"].is_string(),
                    || Ok(()),
                )
            });
        let mut data = json!({});
        let observed = record_answer(result, true, &mut data);
        case.check(&data, &observed.unwrap_or(Value::Null));
        assert!(data.get("outputs").is_none());
    }

    // A legal server notification is not a reply: the reader skips it and still routes the
    // reply. A server request or a malformed message still ends the session.
    #[test]
    fn a_notification_before_the_reply_keeps_the_session() {
        let reply = json!({"jsonrpc":"2.0","id":"request","result":{}});
        for (first, routed) in [
            (
                json!({"jsonrpc":"2.0","method":"notifications/message","params":{"level":"info","data":"private child text"}}),
                true,
            ),
            (
                json!({"jsonrpc":"2.0","method":"notifications/progress","params":{"progressToken":"t","progress":1}}),
                true,
            ),
            (
                json!({"jsonrpc":"2.0","id":"server","method":"sampling/createMessage","params":{}}),
                false,
            ),
            (json!({"jsonrpc":"2.0","method":7}), false),
            (
                json!({"jsonrpc":"2.0","method":"notifications/message","result":{}}),
                false,
            ),
            (
                json!({"jsonrpc":"1.0","method":"notifications/message"}),
                false,
            ),
        ] {
            let received = tokio::runtime::Builder::new_current_thread()
                .enable_time()
                .start_paused(true)
                .build()
                .unwrap()
                .block_on(async {
                    let (mut peer, stream) = tokio::io::duplex(4096);
                    let waiters = Waiters::default();
                    let (send, receive) = oneshot::channel();
                    waiters.lock().unwrap().insert("request".into(), send);
                    tokio::spawn(async move {
                        Session::read_replies(BufReader::new(stream), &waiters).await;
                        waiters.lock().unwrap().clear();
                    });
                    peer.write_all(format!("{first}\n{reply}\n").as_bytes())
                        .await
                        .unwrap();
                    tokio::time::timeout(Duration::from_secs(3), receive)
                        .await
                        .ok()
                        .and_then(|r| r.ok())
                });
            assert_eq!(received, routed.then(|| reply.clone()), "{first}");
        }
    }

    fn check_inspection(mode: &str, expected: &str) {
        let prefix = "io.github.shrav-k.conduit/";
        let answer = inspection::answer(mode, prefix, true);
        let result = answered(
            &answer,
            prefix,
            Operation::Inspect,
            &test_binding(),
            |v| v["state"].is_string(),
            || Ok(()),
        );
        let mut data = json!({});
        let observation = record_answer(result, true, &mut data);
        inspection::check(&data, expected, mode);
        assert!(data.get("outputs").is_none());
        assert_eq!(
            observation,
            (expected == "succeeded")
                .then(|| json!({"state":"unknown","instance":"i","source":"p"}))
        );
    }
    #[test]
    fn erasure_refusals_preserve_the_deciding_rule_without_private_prose() {
        for (error, rule) in [
            (STALE, "MCH-036"),
            (GUEST, "MCH-019"),
            (CHANGED, "PRV-013"),
            (INVALID, "IFC-057"),
            (UNAVAILABLE, "IFC-055"),
            (
                "Missing held provider Type (CTR-017). Restore the installed provider.",
                "CTR-017",
            ),
            ("Missing or changed runtime identity (MCH-026).", "MCH-026"),
            ("IFC-037: missing erasure extension", "IFC-037"),
            ("PRV-013: missing original provider revision", "PRV-013"),
            ("LIF-035: changed storage at handoff", "LIF-035"),
            ("REC-007: cleanup cancelled", "REC-007"),
            ("unrecognized private error", "IFC-055"),
        ] {
            assert_eq!(erasure_rule(error), rule);
            let repair = conduit_controller::cleanup::repair(rule).unwrap();
            assert!(!repair.contains(error));
        }
    }

    #[test]
    fn require_discovery_and_a_correlated_reply_without_reflecting_prose() {
        let mut discovery =
            json!({"result":{"supportedVersions":["2026-07-28"],"capabilities":{"extensions":{}}}});
        assert!(require_interface(&discovery, "extension").is_err());
        discovery["result"]["capabilities"]["extensions"]["extension"] = json!({"revision":"v0"});
        require_interface(&discovery, "extension").unwrap();
        assert!(require_erasure(&discovery, "extension").is_err());
        discovery["result"]["capabilities"]["extensions"]["extension"]["resourceErasure"] =
            json!("v1");
        require_erasure(&discovery, "extension").unwrap();
        let b = Committed {
            object: "o".into(),
            machine: "m".into(),
            provider: "p".into(),
            instance: "i".into(),
            epoch: 1,
            generation: 1,
            attempt: "a".into(),
            revision: "r".into(),
            runtime: "runtime".into(),
        };
        let mut reply = json!({"result":{"content":[{"type":"text","text":"never relay"}],"structuredContent":{"instance":"i","state":"running","existing":false},"_meta":{"outcome":"succeeded"},"isError":false}});
        let read = |v: &Value| interpret(v, "", Operation::Start, &b, |_| true);
        assert_eq!(read(&reply).unwrap().outcome, "succeeded");
        assert!(interpret(&reply, "", Operation::Start, &b, |_| false).is_err());
        for (ptr, bad) in [
            ("/result/structuredContent/instance", json!("different")),
            ("/result/isError", json!(true)),
            ("/result/_meta/outcome", json!("other")),
            ("/result/content", Value::Null),
        ] {
            let mut malformed = reply.clone();
            *malformed.pointer_mut(ptr).unwrap() = bad;
            assert_eq!(read(&malformed).unwrap_err(), AMBIGUOUS);
        }
        reply["result"]["structuredContent"]["url"] = json!("https://127.0.0.1:123/mcp?private");
        assert_eq!(read(&reply).unwrap_err(), AMBIGUOUS);
    }
    fn classify(v: Value) -> Value {
        classify_for(Operation::Start, v)
    }
    // One runner mapping test. Use the actual K reader, including the
    // post-answer stale check. A lost reservation cannot turn these into
    // starts, erase a definite failure or give a failed inspection a state.
    #[test]
    fn runtime_provider_autonomous_stop_keeps_the_failure_after_lease_loss() {
        let prefix = "io.github.shrav-k.conduit/";
        for (op, mode, outcome, rejected, stale) in [
            (
                Operation::Inspect,
                "inspect-unknown",
                "unknown",
                false,
                false,
            ),
            (
                Operation::Inspect,
                "inspect-known-unknown",
                "succeeded",
                false,
                false,
            ),
            (
                Operation::Inspect,
                "inspect-known-unknown",
                "succeeded",
                false,
                true,
            ),
            (
                Operation::Inspect,
                "inspect-sampling",
                "failed",
                false,
                false,
            ),
            (
                Operation::Start,
                "inspect-other-revision",
                "failed",
                true,
                false,
            ),
            (Operation::Stop, "inspect-failed", "failed", false, true),
            (
                Operation::Stop,
                "inspect-other-revision",
                "failed",
                true,
                true,
            ),
        ] {
            let b = test_binding();
            let answer = inspection::answer(mode, prefix, true);
            let result = answered(
                &answer,
                prefix,
                op,
                &b,
                |o| o["state"].is_string(),
                || if stale { Err(STALE.to_owned()) } else { Ok(()) },
            );
            let operation = format!("test.core#{}", op.name());
            let mut data = json!({"operation":operation,"provider":b.provider,"machine":b.machine,"instance":b.instance,"attempt":b.attempt});
            let observation = record_answer(result, true, &mut data);
            let record = json!({"type":"provider-call","subject":b.object,"data":data});
            let report = Report {
                record: record.clone(),
                observation,
                binding: b,
            };
            let input = report.completion(None);
            assert_eq!(input["record"], record);
            assert_eq!(input["record"]["data"]["operation"], operation);
            assert_eq!(input["record"]["data"]["outcome"], outcome);
            assert_eq!(
                input["record"]["data"].get("extensionRevision").is_some(),
                rejected
            );
            assert_eq!(
                data.get("extensionRevision"),
                rejected.then_some(&json!("v0"))
            );
            if stale {
                assert!(data["reason"].as_str().unwrap().contains("MCH-036"));
            }
            if outcome == "succeeded" && !stale {
                assert_eq!(input["observation"]["state"], "unknown");
            } else {
                assert!(input["observation"].is_null());
            }
        }
    }

    #[test]
    fn machine_provider_requires_a_command_item() {
        for item in [
            json!({"plain":true,"command":["private"]}),
            json!({"package":{}}),
        ] {
            let why = check_program(&item).unwrap_err();
            assert!(
                why.contains("command item")
                    && why.contains("MCH-019")
                    && why.contains("start-instance.v1")
            );
        }
    }
    fn test_binding() -> Committed {
        Committed {
            object: "o".into(),
            machine: "m".into(),
            instance: "i".into(),
            provider: "p".into(),
            revision: "r".into(),
            runtime: "x".into(),
            epoch: 1,
            generation: 1,
            attempt: "a".into(),
        }
    }

    // The cause codes IFC-055 lists, read from the sentence that names the metadata key.
    fn listed_causes() -> Vec<String> {
        let spec = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../spec/interface/implementation.yaml"
        ))
        .unwrap();
        let (_, list) = spec
            .split_once("`io.github.shrav-k.conduit/cause` metadata, one of:")
            .expect("IFC-055 lists the cause codes");
        let list = &list[..list.find('.').unwrap()];
        list.split('`')
            .skip(1)
            .step_by(2)
            .map(str::to_owned)
            .collect()
    }

    // Each code has its own wording, so no code silently falls back to the generic text.
    #[test]
    fn every_listed_cause_has_its_own_failure_wording() {
        let codes = listed_causes();
        assert!(codes.len() > 1);
        let mut wordings = BTreeSet::new();
        for code in &codes {
            let wording = failure(Some(code));
            assert_ne!(wording, failure(None), "{code}");
            assert!(wordings.insert(wording), "{code}");
        }
    }

    // Config-only changes keep the live child. Program identity is checked at attach.
    #[test]
    fn machine_provider_change_waits_for_no_live_instance() {
        assert!(can_replace(BTreeSet::new()).is_ok());
        let reason = can_replace(BTreeSet::from(["one".into(), "two".into()])).unwrap_err();
        assert!(reason.contains("PRV-013") && reason.contains("one, two"));
    }

    #[test]
    fn a_changed_provider_is_not_reported_stale() {
        let old = ChildBinding::from(&test_binding());
        let mut other_instance = test_binding();
        other_instance.instance = "j".into();
        other_instance.object = "q".into();
        other_instance.attempt = "b".into();
        assert_eq!(supervised_refusal(&old, &other_instance), None);
        let changed: [fn(&mut Committed); 4] = [
            |b| b.provider = "q".into(),
            |b| b.revision = "s".into(),
            |b| b.generation = 2,
            |b| b.epoch = 2,
        ];
        for (i, change) in changed.into_iter().enumerate() {
            let mut b = test_binding();
            change(&mut b);
            let expected = match i {
                0 => Some(CHANGED),
                1 => None,
                _ => Some(STALE),
            };
            assert_eq!(supervised_refusal(&old, &b), expected);
        }
    }

    #[test]
    fn a_reply_after_the_binding_goes_stale_keeps_its_outcome_and_revision() {
        let rejection = json!({"error":{"code":-32021,"message":"private child text","data":{"requiredCapabilities":{"extensions":{"io.github.shrav-k.conduit/implementation-interface":{"revision":"v0"}}}}}});
        let success = json!({"result":{"content":[],"structuredContent":{"instance":"i","source":"p","state":"unknown"},"_meta":{"io.github.shrav-k.conduit/outcome":"succeeded"}}});
        for (answer, outcome, rule, revision) in [
            (rejection, "failed", "IFC-008", Some("v0")),
            (failed_reply(), "failed", "INST-003", None),
            (success, "succeeded", "MCH-036", None),
        ] {
            let mut data = json!({});
            let result = answered(
                &answer,
                "io.github.shrav-k.conduit/",
                Operation::Inspect,
                &test_binding(),
                |_| true,
                || Err(STALE.into()),
            );
            assert!(record_answer(result, true, &mut data).is_none());
            assert_eq!(data["outcome"], outcome);
            assert_eq!(data["extensionRevision"].as_str(), revision);
            for part in [rule, "MCH-036", "INST-008"] {
                assert!(data["reason"].as_str().unwrap().contains(part));
            }
            assert!(!data.to_string().contains("private child text"));
        }
    }

    fn classify_for(op: Operation, v: Value) -> Value {
        let b = test_binding();
        let mut data = json!({});
        match interpret(&v, "io.github.shrav-k.conduit/", op, &b, |v| {
            v == &json!({"instance":"i","state":"running","existing":false})
        }) {
            Ok(reply) => {
                if reply.outcome == "failed" {
                    assert!(reply.observation.is_none());
                }
                reply.record(&mut data)
            }
            Err(_) => data["outcome"] = json!("unknown"),
        }
        data
    }
    fn failed_reply() -> Value {
        json!({"result":{
            "content":[{"type":"text","text":"private child text"}],
            "isError":true,
            "_meta":{"io.github.shrav-k.conduit/outcome":"failed","io.github.shrav-k.conduit/cause":"command"}
        }})
    }

    fn assert_definite_failure(reply: Value) {
        for op in [Operation::Start, Operation::Inspect, Operation::Stop] {
            let data = classify_for(op, reply.clone());
            assert_eq!(data["outcome"], "failed", "{}", op.name());
            assert!(data["reason"].as_str().unwrap().contains("INST-003"));
            assert!(!data.to_string().contains("private child text"));
        }
    }

    #[test]
    fn null_structured_failure_is_uncertain_for_both_readers() {
        let mut v = failed_reply();
        v["result"]["structuredContent"] = Value::Null;
        assert!(super::super::provider::tool_result(&v["result"]).is_none());
        assert_eq!(classify(v)["outcome"], "unknown");
    }

    #[test]
    fn failure_with_only_diagnostics() {
        let mut reply = failed_reply();
        reply["result"]["structuredContent"] = json!({"diagnostics":[{
            "level":"error","ruleId":"INST-003","message":{"text":"private child text"}
        }]});
        assert_definite_failure(reply);
    }

    #[test]
    fn failure_with_empty_output_map() {
        let mut reply = failed_reply();
        reply["result"]["structuredContent"] = json!({});
        assert_definite_failure(reply);
    }

    #[test]
    fn failures_never_supply_observations_or_child_reasons() {
        let mut reply = failed_reply();
        assert_definite_failure(reply.clone());
        reply["result"]["structuredContent"] =
            json!({"instance":"other","state":"running","url":"private child text"});
        assert_definite_failure(reply.clone());
        reply["result"]["_meta"]["io.github.shrav-k.conduit/cause"] = json!("private child text");
        let data = classify(reply);
        assert_eq!(data["outcome"], "failed");
        assert!(data["reason"].as_str().unwrap().contains("IFC-055"));
        assert!(!data.to_string().contains("private child text"));
    }

    #[test]
    fn contradictory_or_incomplete_failure_is_unknown() {
        let mut reply = failed_reply();
        reply["result"]["structuredContent"] = json!({"diagnostics":[]});
        for (field, bad) in [
            ("isError", json!(false)),
            ("isError", json!("true")),
            ("content", json!({})),
            ("resultType", json!("input_required")),
            ("structuredContent", json!([])),
            (
                "_meta",
                json!({"io.github.shrav-k.conduit/outcome":"failed","io.github.shrav-k.conduit/reason":"refused"}),
            ),
        ] {
            let mut malformed = reply.clone();
            malformed["result"][field] = bad;
            for op in [Operation::Start, Operation::Inspect, Operation::Stop] {
                assert_eq!(
                    classify_for(op, malformed.clone())["outcome"],
                    "unknown",
                    "{field}"
                );
            }
        }
    }

    #[test]
    fn both_reason_and_outcome_are_unknown() {
        assert_eq!(
            classify(
                json!({"result":{"_meta":{"io.github.shrav-k.conduit/outcome":"succeeded","io.github.shrav-k.conduit/reason":"refused"},"content":[],"isError":false,"structuredContent":{"instance":"i","state":"running","existing":false}}})
            )["outcome"],
            "unknown"
        );
    }
    #[test]
    fn extension_rejected_at_use_is_failure() {
        for op in [Operation::Start, Operation::Inspect, Operation::Stop] {
            let data = classify_for(
                op,
                json!({"error":{"code":-32021,"message":"private child text","data":{"requiredCapabilities":{"extensions":{"io.github.shrav-k.conduit/implementation-interface":{"revision":"v0"}}}}}}),
            );
            assert_eq!(data["outcome"], "failed");
            assert_eq!(data["extensionRevision"], "v0");
            assert!(!data.to_string().contains("private child text"));
            let missing = classify_for(
                op,
                json!({"error":{"code":-32021,"message":"private child text","data":{"requiredCapabilities":{"sampling":{}}}}}),
            );
            assert_eq!(missing["outcome"], "failed");
            assert!(missing["reason"].as_str().unwrap().contains("IFC-047"));
            assert!(!missing.to_string().contains("private child text"));
        }
        for error in [
            json!({"code":-32021,"message":"missing data"}),
            json!({"code":-32021,"message":"bad data","data":{"requiredCapabilities":{"extensions":{}}}}),
            json!({"code":-32000,"message":"failed"}),
        ] {
            assert_eq!(classify(json!({"error":error}))["outcome"], "unknown");
        }
    }
    #[test]
    fn ordinary_success_is_preserved() {
        assert_eq!(
            classify(
                json!({"result":{"_meta":{"io.github.shrav-k.conduit/outcome":"succeeded"},"content":[],"isError":false,"structuredContent":{"instance":"i","state":"running","existing":false}}})
            )["outcome"],
            "succeeded"
        );
    }
}
