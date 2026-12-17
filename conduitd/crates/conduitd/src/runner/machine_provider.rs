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
const CHANGED: &str = "Machine provider changed (MCH-019, PRV-013). Restart the machine role to supervise the new provider.";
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
    runner: &'a Runner,
    session: Arc<Session>,
    admission: Admission,
    binding: Committed,
}
type Waiters = Arc<Mutex<HashMap<String, oneshot::Sender<Value>>>>;
/// The child serves one provider revision for one role generation and epoch, never one Instance.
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
// A live child keeps serving the revision it started with until the role restarts.
fn supervised_refusal(old: &ChildBinding, new: &Committed) -> Option<&'static str> {
    if old.generation != new.generation || old.epoch != new.epoch {
        Some(STALE)
    } else if old.provider != new.provider || old.revision != new.revision {
        Some(CHANGED)
    } else {
        None
    }
}
pub(super) struct Supervised {
    binding: ChildBinding,
    session: Arc<Session>,
}
impl Drop for Supervised {
    fn drop(&mut self) {
        self.session.group.stop();
    }
}
struct Session {
    discovered: Mutex<BTreeSet<Attempt>>,
    attempts: Mutex<HashMap<String, Committed>>,
    // Only the new Instance receives the candidate leaf. A retry returning
    // an incumbent must keep using the leaf from its original start (IFC-060).
    pins: Mutex<HashMap<String, Pin>>,
    closed: Arc<AtomicBool>,
    writer: AsyncMutex<ChildStdin>,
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
        launch: Launch,
    ) -> Result<Self> {
        let (mut child, group, _) = inner.spawn(
            program,
            args,
            home,
            env,
            ("machine-provider", None, launch),
            SpawnMode::Standard,
        )?;
        let writer = AsyncMutex::new(child.stdin.take().ok_or(UNAVAILABLE)?);
        let reader = BufReader::new(child.stdout.take().ok_or(UNAVAILABLE)?);
        let pending = Waiters::default();
        let waiters = pending.clone();
        let closed = Arc::<AtomicBool>::default();
        let eof = closed.clone();
        tokio::spawn(async move {
            Self::read_replies(reader, &waiters).await;
            eof.store(true, Ordering::Release);
            waiters.lock().unwrap().clear();
            let _ = child.kill().await;
            let _ = child.wait().await;
        });
        let session = Self {
            writer,
            pending,
            group,
            timeout,
            closed,
            discovered: Default::default(),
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
            let mut stream = self.writer.lock().await;
            before()?;
            stream.write_all(&bytes).await.map_err(|_| UNAVAILABLE)?;
            stream.flush().await.map_err(|_| UNAVAILABLE)?;
            drop(bytes);
            drop(stream);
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
                    || shell
                        .config
                        .controller_https_url
                        .as_ref()
                        .is_some_and(|url| !url.is_empty() && s.contains(url))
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
fn check(inner: &Inner, shell: &Shell, b: &Committed, a: &Admission) -> Result<()> {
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
    pub fn role_generation(&self) -> Result<u64> {
        self.inner.check(false).ok_or_else(|| STALE.into())
    }
    /// The controller reattaches the held program when it attaches a new role.
    /// Blocks; never call from an async context.
    pub fn attach_provider(
        &self,
        binding: Committed,
        admission: Admission,
    ) -> Result<Provider<'_>> {
        let shell = self.inner.shell.upgrade().ok_or(UNAVAILABLE)?;
        check(&self.inner, &shell, &binding, &admission)?;
        let state = shell.state()?;
        let p = provider(&state, &shell, &binding.provider, &binding.revision)?;
        let selection = &p["resolved_implementations"]
            [format!("{}#start-instance.v1", shell.context.core_package)];
        let item = &selection["item"];
        if item["plain"] == true || item.get("command").is_none() {
            return Err("Machine provider needs a command item (MCH-019). Select an item that is not plain and starts by command for start-instance.v1.".into());
        }
        if p.get("machine").is_some() || p.get("runtime").is_some() {
            return Err(
                "Machine provider needs a private role child (MCH-019). Remove document placement."
                    .into(),
            );
        }
        let (mut env, _) = safe_bindings(&shell, &state, &p["config"], item)?;
        let home = self.inner.directory.join("providers");
        private_directory(&home)?;
        let home = home.join(
            Uuid::parse_str(&binding.provider)
                .map_err(|_| STALE)?
                .to_string(),
        );
        private_directory(&home)?;
        env.insert("CONDUIT_HOME".into(), home.to_string_lossy().into());
        env.insert("CONDUIT_ISOLATION".into(), "none".into());
        let (program, args) = self.inner.command(item, &binding.provider, &state)?;
        let mut child = self.inner.machine_child.lock().unwrap();
        if let Some(old) = child.as_ref()
            && !old.session.closed.load(Ordering::Acquire)
        {
            if let Some(refused) = supervised_refusal(&old.binding, &binding) {
                return Err(refused.into());
            }
            return Ok(Provider {
                runner: self,
                session: old.session.clone(),
                admission,
                binding,
            });
        }
        child.take();
        let session = Arc::new(self._runtime.block_on(Session::open(
            &self.inner,
            &program,
            &args,
            &home,
            &env,
            shell.config.initialize_timeout,
            Launch::MachineProvider,
        ))?);
        *child = Some(Supervised {
            binding: ChildBinding::from(&binding),
            session: session.clone(),
        });
        Ok(Provider {
            runner: self,
            session,
            admission,
            binding,
        })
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
        check(&self.runner.inner, shell, b, &self.admission)?;
        let mut attempts = self.session.attempts.lock().unwrap();
        if attempts
            .entry(b.attempt.clone())
            .or_insert_with(|| b.clone())
            != b
        {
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
        if subject["machine"]["id"] != b.machine || subject.get("runtime").is_some() {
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
        let mut data = json!({"instance":b.instance,"machine":b.machine,"provider":b.provider,"attempt":b.attempt,"operation":self.runner.inner.shell.upgrade().map(|s|format!("{}#{}",s.context.core_package,op.name()))});
        if let Some(e) = &enclosing {
            data["invocation"] = json!(e.invocation);
            if let Some(caller) = e.caller {
                data["caller"] = json!(caller);
            }
        }
        let sent = AtomicBool::new(false);
        let result = self
            .runner
            ._runtime
            .block_on(self.exchange(b, op, enclosing, &sent));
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
    ) -> Result<Reply> {
        let shell = self.runner.inner.shell.upgrade().ok_or(UNAVAILABLE)?;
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
        if let Some(observation) = &reply.observation {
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
    match cause {
        Some("input") => "Invalid call (IFC-055). Check the operation schema and committed IDs.",
        Some("metadata") => {
            "Invalid metadata (IFC-055). Refresh the provider object, configuration and revision."
        }
        Some("command") => {
            "Unsupported command (INST-003). Select a provider supporting commands on this Machine."
        }
        Some("package") => {
            "Unsupported package or transport (INST-003). Select a compatible provider."
        }
        Some("archive") => {
            "Unsupported packaged program (INST-003). Select a provider that accepts installed archives."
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
    if !super::provider::complete_tool_result(r)
        || r["_meta"].get(format!("{prefix}reason")).is_some()
    {
        return Err(AMBIGUOUS.into());
    }
    let output = &r["structuredContent"];
    let outcome = match (
        r["_meta"][format!("{prefix}outcome")].as_str(),
        r.get("isError"),
    ) {
        (Some("succeeded"), None | Some(Value::Bool(false))) => "succeeded",
        // IFC-009 and OPS-007. Only success requires outputs. A failure's structured
        // content (including diagnostics) supplies neither an observation nor a cause.
        (Some("failed"), Some(Value::Bool(true))) => {
            return Ok(Reply {
                outcome: "failed",
                observation: None,
                reason: Some(failure(r["_meta"][format!("{prefix}cause")].as_str())),
                stale: false,
                rejected_extension: false,
            });
        }
        (Some("unknown"), Some(Value::Bool(true))) if output.is_null() => {
            return Err(AMBIGUOUS.into());
        }
        (Some("unknown"), Some(Value::Bool(true))) if op == Operation::Stop => "unknown",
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
        let inner = &self.runner.inner;
        let shell = inner.shell.upgrade().ok_or(UNAVAILABLE)?;
        self.check(&shell, b)?;
        let observation = report.observation.as_ref().ok_or(AMBIGUOUS)?;
        if report.binding != *b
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
            .ok_or(UNAVAILABLE)?;
        let pin = self.session.pins.lock().unwrap().get(&b.instance).cloned()
            .ok_or("No gate certificate is bound to this Instance (IFC-060). Inspect the original start.")?;
        let parent = inner.directory.join("http-bridges");
        private_directory(&parent)?;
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
        self.runner._runtime.block_on(async {
            let session = Session::open(
                inner,
                &inner.guard,
                &["__http-bridge".into(), url.into()],
                &inner.directory,
                &env,
                shell.config.initialize_timeout,
                Launch::Bridge,
            )
            .await?;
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
    fn require_discovery_and_a_correlated_reply_without_reflecting_prose() {
        let mut discovery =
            json!({"result":{"supportedVersions":["2026-07-28"],"capabilities":{"extensions":{}}}});
        assert!(require_interface(&discovery, "extension").is_err());
        discovery["result"]["capabilities"]["extensions"]["extension"] = json!({"revision":"v0"});
        require_interface(&discovery, "extension").unwrap();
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

    // A live child keeps its provider revision: a change names itself, staleness stays stale.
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
            let expected = if i < 2 { CHANGED } else { STALE };
            assert_eq!(supervised_refusal(&old, &b), Some(expected));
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
