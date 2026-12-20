//! Controller-owned processes and MCP sessions. Only completions reenter the durable shell.
pub mod machine_provider;
use crate::machine::lease::{Check, Lease, Role};
use crate::machine::{Instance, Instances, ProviderRun, Start, egress};
use crate::{Execution, Executor, Result, RunIdentity, Shell, store::private_directory};
use conduit_controller::{
    ProviderEndCause, ProviderRunEnd,
    archives::{InstalledPackage, Member},
};
use rmcp::{
    RoleClient, ServiceExt,
    model::{ClientRequest, GetExtensions, JsonRpcMessage, RequestId},
    service::{Peer, PeerRequestOptions, RunningService, RxJsonRpcMessage, TxJsonRpcMessage},
    transport::Transport,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs,
    io::{Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::{fs::PermissionsExt, net::UnixStream, process::CommandExt},
    },
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, ChildStdout},
    runtime::{Handle, Runtime},
    sync::{Mutex as AsyncMutex, OnceCell},
};
use uuid::Uuid;

type Attempt = (String, u64);
const PLACEMENT_LOST: &str = "CON-036: the Machine grant changed before launch";
#[derive(Clone)]
enum Launch {
    Placement(Value),
    MachineProvider,
    Bridge,
    Store,
    #[cfg(test)]
    ScriptedPeer,
}
#[derive(Clone)]
enum Claim {
    Dispatch(Arc<DispatchGate>),
    Start {
        setup: String,
        operation: String,
        placement: Value,
        veto: Arc<AtomicBool>,
    },
}
impl Claim {
    fn denied(self, owner: &Inner) -> bool {
        match self {
            Self::Dispatch(gate) => {
                #[cfg(test)]
                let shell = owner.shell.upgrade();
                #[cfg(test)]
                let stopped = shell
                    .as_ref()
                    .is_some_and(|s| s.stop_at("stop-before-claim"));
                let acquired = gate.claim();
                #[cfg(test)]
                if let Some(shell) = shell
                    && (stopped || shell.stop_at("stop-after-claim"))
                {
                    // A stop can publish the reply before this writer returns.
                    // Let the test observe the decision at the wire itself.
                    *shell.dispatch_fault.lock().unwrap() =
                        Some(if acquired { "acquired" } else { "denied" });
                }
                !acquired
            }
            Self::Start {
                setup,
                operation,
                placement,
                veto,
            } => {
                // Wire owns the send queue now. The ready transition checks
                // currency and commits the made record under the same writer.
                let reply = owner.shell.upgrade().and_then(|shell| {
                    shell
                        .setup_report(
                            &setup,
                            json!({"kind":"provider-call-ready","operation":operation,"placement":placement}),
                            &crate::MissingExecutor,
                        )
                        .ok()?
                        .try_reply()
                        .ok()
                        .flatten()
                });
                let Some(reply) = reply else { return true };
                veto.store(reply["placementLost"] == true, Ordering::SeqCst);
                reply["accepted"] != true
            }
        }
    }
}
type Responses = Arc<Mutex<HashMap<RequestId, Value>>>;
type ProviderDispatch = (Value, std::sync::mpsc::Receiver<()>);

// The guard alone writes this status, before returning an error from
// preparation or exec. Exit codes, negated signals and i32::MIN (no
// wait result) are all distinct. Silence cannot establish a non-start.
const PROGRAM_NOT_STARTED: i32 = i32::MIN + 1;

const DEADLINE_CANCEL_TIMEOUT: Duration = Duration::from_secs(5);

mod store_call;
pub(crate) use store_call::private::Action as PrivateAction;
#[cfg(test)]
pub(crate) use store_call::private::plain_answer;
pub use store_call::private::{Answer as PrivateAnswer, Committed as PrivateCall};

enum SpawnMode {
    FileStore,
    Standard,
    Private,
    Probe,
}

/// The lifetime pipe is held by the controller only. The guard kills its whole process group
/// on EOF, including when the controller is killed without running destructors.
pub(crate) struct ProcessGroup {
    pid: i32,
    stopped: AtomicBool,
    lifetime: Mutex<Option<UnixStream>>,
    reported: std::sync::OnceLock<i32>,
}
impl ProcessGroup {
    fn request_stop(&self) {
        if let Some(lifetime) = self.lifetime.lock().unwrap().as_mut() {
            let _ = lifetime.write_all(b"S");
        }
    }
    fn is_absent(&self) -> bool {
        #[cfg(test)]
        if self.pid == 0 {
            return true;
        } // in-memory transport
        // Only ESRCH proves absence; EPERM can mean an unreaped zombie remains.
        (unsafe { libc::kill(-self.pid, 0) }) == -1
            && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
    }
    // A signal alone does not confirm termination. Never wait under the
    // spawn or ownership locks, or occupy a worker needed to reap the guard.
    fn confirm_absence(&self) -> bool {
        let wait = || {
            let until = Instant::now() + Duration::from_secs(3);
            while !self.is_absent() && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(10));
            }
            self.is_absent()
        };
        if Handle::try_current()
            .is_ok_and(|h| h.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread)
        {
            tokio::task::block_in_place(wait)
        } else {
            wait()
        }
    }
    fn exit_detail(&self) -> String {
        match self.reported.get().copied() {
            Some(i32::MIN | PROGRAM_NOT_STARTED) | None => String::new(),
            Some(n) if n < 0 => format!(" signal {}", -n),
            Some(n) => format!(" exitCode {n}"),
        }
    }
    pub(crate) fn stop(&self) {
        if !self.stopped.swap(true, Ordering::SeqCst) {
            #[cfg(test)]
            if self.pid == 0 {
                return;
            } // in-memory transport
            // SAFETY: a negative PID addresses only the group created for this child.
            unsafe {
                libc::kill(-self.pid, libc::SIGKILL);
            }
            if let Some(mut pipe) = self.lifetime.lock().unwrap().take() {
                let mut bytes = [0; 4];
                if pipe.set_nonblocking(true).is_ok() && pipe.read_exact(&mut bytes).is_ok() {
                    let _ = self.reported.set(i32::from_be_bytes(bytes));
                }
            }
        }
    }
}
impl Drop for ProcessGroup {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Start {
    fn program_absent(&self) -> bool {
        self.initializing
            .get()
            .and_then(|group| group.reported.get())
            == Some(&PROGRAM_NOT_STARTED)
    }

    fn native_may_have_started(&self) -> bool {
        self.native_spawned.load(Ordering::SeqCst) && !self.program_absent()
    }
}

// Keep every fallible operation before program creation inside this function.
// After spawn succeeds even a failure during initialization can have effects.
fn spawn_guarded_program() -> Result<std::process::Child> {
    let mut args = std::env::args_os().skip(2);
    let mode = args.next().ok_or("guard needs launch mode")?;
    let program = args.next().ok_or("guard needs program")?;
    let mut command = Command::new(program);
    command.env_clear();
    if mode == "--file-store" {
        // The guard owns FD 3. Replace it only in the authorized child.
        // SAFETY: dup2 and close are async-signal-safe, and FD 4 was
        // supplied explicitly by the machine role for this one program.
        unsafe {
            command.pre_exec(|| {
                if libc::dup2(4, 3) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                libc::close(4);
                Ok(())
            });
        }
    } else if mode == "--private-launch" {
        // The guard's own argv and environment carry no bound values. Only its
        // child receives this launch data, and FD 4 closes before that child starts.
        let pipe = unsafe { fs::File::from_raw_fd(4) };
        let launch: PrivateLaunch =
            serde_json::from_reader(pipe).map_err(|_| "invalid private run launch")?;
        command.args(launch.arguments).envs(launch.environment);
    } else {
        let names: Vec<String> = serde_json::from_str(&mode.to_string_lossy())
            .map_err(|_| "invalid guard environment names")?;
        let environment = names
            .into_iter()
            .filter_map(|name| std::env::var_os(&name).map(|value| (name, value)));
        command.args(args).envs(environment);
    }
    // SAFETY: restore the normal termination disposition in the child only.
    unsafe {
        command.pre_exec(|| {
            libc::signal(libc::SIGTERM, libc::SIG_DFL);
            Ok(())
        });
    }
    let child = command.spawn().map_err(|_| "run spawn failed")?;
    drop(command);
    if mode == "--file-store" {
        // SAFETY: this guard inherited the directory at FD 4 exclusively.
        unsafe {
            libc::close(4);
        }
    }
    Ok(child)
}

/// Internal entry point used by conduit before opening any store or Tokio runtime.
/// FD 3 is the lifetime channel; no credential is passed through it.
pub fn guard_main() -> Result<()> {
    // SAFETY: the runner explicitly installs its inherited lifetime descriptor at FD 3.
    let mut lifetime = unsafe { fs::File::from_raw_fd(3) };
    // The run must not keep the controller's lifetime channel open across exec.
    unsafe {
        libc::fcntl(3, libc::F_SETFD, libc::FD_CLOEXEC);
        libc::signal(libc::SIGTERM, libc::SIG_IGN);
    }
    let mut status_pipe = lifetime
        .try_clone()
        .map_err(|_| "guard status pipe failed")?;
    let mut child = spawn_guarded_program().inspect_err(|_| {
        // Report before closing stdio so the runner sees the proof at EOF.
        let _ = status_pipe.write_all(&PROGRAM_NOT_STARTED.to_be_bytes());
    })?;
    // Only the run retains the stdio pipes. Its exit must close the MCP session promptly.
    unsafe {
        libc::close(0);
        libc::close(1);
        libc::close(2);
    }
    // Reap the direct child while waiting for the controller's lifetime pipe to close.
    let exited = Arc::new(AtomicBool::new(false));
    let child_exited = exited.clone();
    std::thread::spawn(move || {
        use std::os::unix::process::ExitStatusExt;
        let code = child
            .wait()
            .ok()
            .and_then(|s| s.code().or_else(|| s.signal().map(|n| -n)))
            .unwrap_or(i32::MIN);
        child_exited.store(true, Ordering::SeqCst);
        let _ = status_pipe.write_all(&code.to_be_bytes());
    });
    let mut byte = [0];
    let mut stopping = false;
    loop {
        if stopping {
            if exited.load(Ordering::SeqCst) {
                break;
            }
            let mut pfd = libc::pollfd {
                fd: lifetime.as_raw_fd(),
                events: libc::POLLIN | libc::POLLHUP,
                revents: 0,
            };
            // SAFETY: pfd points to one initialized descriptor for the lifetime pipe.
            let ready = unsafe { libc::poll(&mut pfd, 1, 10) };
            if ready == 0 {
                continue;
            }
            if ready < 0 {
                if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                break;
            }
        }
        match lifetime.read(&mut byte) {
            Ok(1) if byte[0] == b'S' => {
                // SAFETY: the guard ignores TERM; its program has the default disposition.
                unsafe { libc::kill(0, libc::SIGTERM) };
                stopping = true;
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            _ => break,
        }
    }
    // SAFETY: the guard is the leader of a fresh group and the run inherits that group.
    unsafe {
        libc::kill(0, libc::SIGKILL);
    }
    Err("guard could not terminate its process group".into())
}

#[derive(Serialize, Deserialize)]
struct PrivateLaunch {
    arguments: Vec<String>,
    environment: BTreeMap<String, String>,
}

struct RunEntries {
    paths: Mutex<Vec<(String, crate::store::CleanupEntry)>>,
    root: Arc<crate::store::CleanupDirectory>,
    errors: Arc<Mutex<Vec<String>>>,
    spawned: AtomicBool,
}
impl RunEntries {
    fn new(
        errors: Arc<Mutex<Vec<String>>>,
        root: Arc<crate::store::CleanupDirectory>,
    ) -> Arc<Self> {
        Arc::new(Self {
            paths: Mutex::new(Vec::new()),
            root,
            errors,
            spawned: AtomicBool::new(false),
        })
    }
    fn add(&self, path: PathBuf) {
        let category = path
            .parent()
            .and_then(Path::file_name)
            .and_then(|name| name.to_str())
            .unwrap();
        match self.root.entry(category, path.file_name().unwrap()) {
            Ok(Some(entry)) => self.keep(category, entry),
            Ok(None) => {}
            Err(error) => self
                .errors
                .lock()
                .unwrap()
                .push(format!("cleanup {category}: {error}")),
        }
    }
    fn keep(&self, category: &str, entry: crate::store::CleanupEntry) {
        self.paths.lock().unwrap().push((category.into(), entry));
    }
    fn remove(&self) {
        for (category, entry) in std::mem::take(&mut *self.paths.lock().unwrap()) {
            if let Err(error) = entry.remove() {
                self.errors
                    .lock()
                    .unwrap()
                    .push(format!("cleanup {category}: {error}"));
            }
        }
    }
}
impl Drop for RunEntries {
    fn drop(&mut self) {
        // Before spawn, errors and cancellation can remove immediately. Once a
        // group exists only its reaper or an absence observation may remove.
        // Runtime cancellation leaves its entries for the next open.
        if !self.spawned.load(Ordering::SeqCst) {
            self.remove();
        }
    }
}

pub(crate) struct Run {
    pub(crate) instance: Instance,
    service: RunningService<RoleClient, ()>,
    entries: Arc<RunEntries>,
    pub(crate) group: Arc<ProcessGroup>,
    responses: Responses,
    discovery: OnceCell<Value>,
    setup: String,
    secret_resources: BTreeSet<String>,
    provider: Option<ProviderLaunch>,
    url: Option<String>,
}

struct ProviderLaunch {
    subject: String,
    end: Mutex<Option<ProviderEndCause>>,
}

impl Run {
    fn transport_closed(&self) -> bool {
        self.service.is_closed() || self.service.peer().is_transport_closed()
    }

    fn ending_at_shutdown(&self) -> Option<ProviderRunEnd> {
        // INST-007: reserve a shutdown cause before sending any shutdown signal,
        // while preserving exits and transport failures already observed.
        let provider = self.provider.as_ref()?;
        let cause = *provider.end.lock().unwrap().get_or_insert_with(|| {
            if self.transport_closed() || self.group.stopped.load(Ordering::SeqCst) {
                ProviderEndCause::TransportFailure
            } else {
                ProviderEndCause::RunnerShutdown
            }
        });
        Some(ProviderRunEnd {
            launch: self.setup.clone(),
            cause,
        })
    }
}
// Keep the production predicate independent of the build host so fixtures can
// exercise both decisions, including on the controller's own Mac.
fn native_host_supported(os: &str, address: &str) -> bool {
    os == "macos" && crate::local_controller_url(address).is_ok()
}

pub(crate) struct Inner {
    machine_child: Mutex<Option<machine_provider::Supervised>>,
    owner: Weak<Inner>,
    role: Mutex<Role>,
    uncertain: Mutex<BTreeMap<String, (Instance, Arc<ProcessGroup>)>>,
    fence: Mutex<crate::machine::Fence>,
    stopping: AtomicBool,
    pub(crate) shell: Weak<Shell>,
    #[cfg(test)]
    pub(crate) controlled: Mutex<Option<Instance>>,
    guard: PathBuf,
    #[cfg(test)]
    interrupt_private_transfer: AtomicBool,
    directory: PathBuf,
    cleanup: Arc<crate::store::CleanupDirectory>,
    handle: Handle,
    runs: Mutex<Instances>,
    discovered_dispatches: Mutex<BTreeMap<Attempt, Arc<Run>>>,
    pending_groups: Mutex<BTreeMap<String, Vec<Arc<ProcessGroup>>>>,
    cancelled_setups: Mutex<BTreeSet<String>>,
    provider_stops: Mutex<Vec<ProviderDispatch>>,
    requests: Mutex<BTreeMap<Attempt, (Peer<RoleClient>, RequestId)>>,
    cancelled_attempts: Mutex<BTreeSet<Attempt>>,
    secrets: Option<fs::File>,
    stores: Mutex<BTreeMap<Attempt, store_call::Pipe>>,
    program_lock: Mutex<()>,
    errors: Arc<Mutex<Vec<String>>>,
    completion_executor: Mutex<Option<Weak<dyn Executor>>>,
}

/// Own this alongside the shell. Dropping either owner ends every run; reopening starts
/// with an empty run table. Workers retain only a Weak<Shell> while waiting on I/O.
pub struct Runner {
    pub(crate) inner: Arc<Inner>,
    pub(crate) git: Mutex<Option<tokio::sync::mpsc::Sender<egress::Delivery>>>,
    shutdown_diagnostics: Mutex<Vec<String>>,
    _runtime: Runtime,
}
impl Runner {
    #[cfg(test)]
    pub(crate) fn interrupt_private_transfer(&self) {
        self.inner
            .interrupt_private_transfer
            .store(true, Ordering::SeqCst);
    }

    #[cfg(test)]
    pub(crate) fn test_epoch(&self, kind: &str, epoch: u64) -> Result<()> {
        self.inner.accept_epoch(kind, epoch, true)
    }

    pub(crate) fn preflight(stored: &crate::store::Stored, config: &Path) -> Result<()> {
        if let Some(status) = stored.state.core_status() {
            let domain = status["trustDomain"]
                .as_str()
                .ok_or("missing trust domain (FST-007). Restore a consistent store.")?;
            crate::machine::Fence::new(config, domain)?.preflight(stored.epoch)?;
        }
        Ok(())
    }

    #[cfg(any(test, feature = "store-checks"))]
    pub fn for_test(shell: &Arc<Shell>, guard_program: PathBuf) -> Result<Self> {
        let parent = shell.directory.parent().unwrap();
        let dir = parent.join("store-secrets");
        Self::with_secrets(
            shell,
            &parent.join("role-config"),
            guard_program,
            dir.exists()
                .then(|| crate::daemon::secrets(&dir, false))
                .transpose()?,
        )
    }

    pub fn new(shell: &Arc<Shell>, config: &Path, guard_program: PathBuf) -> Result<Self> {
        Self::with_secrets(shell, config, guard_program, None)
    }

    pub(crate) fn with_secrets(
        shell: &Arc<Shell>,
        config: &Path,
        guard_program: PathBuf,
        secrets: Option<fs::File>,
    ) -> Result<Self> {
        let mut fence = crate::machine::Fence::new(config, shell.authority.trust_domain())?;
        let epoch = shell.epoch()?;
        fence.preflight(epoch)?;
        let computer = crate::machine::Computer::stored(shell.state()?.as_ref(), &shell.context)?;
        let (directory, cleanup) = {
            let writer = shell.writer.lock().map_err(|_| "writer lock poisoned")?;
            (writer.store.directory.clone(), writer.store.cleanup.clone())
        };
        for name in ["work", "programs", "run-groups"] {
            private_directory(&directory.join(name))?;
        }
        // No run in this runner is live yet. Keep published digest copies and leave
        // older UUID copies to order 313; only our unpublished/quarantined trees go.
        cleanup_program_copies(&directory.join("programs"))?;
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .map_err(|e| e.to_string())?;
        let role = Role::attach(Arc::downgrade(shell), &mut fence)?;
        let renew_after = role.current().renew_after();
        let inner = Arc::new_cyclic(|owner| Inner {
            owner: owner.clone(),
            role: Mutex::new(role),
            uncertain: Mutex::default(),
            fence: Mutex::new(fence),
            stopping: AtomicBool::new(false),
            machine_child: Mutex::new(None),
            shell: Arc::downgrade(shell),
            #[cfg(test)]
            controlled: Mutex::default(),
            guard: guard_program,
            #[cfg(test)]
            interrupt_private_transfer: AtomicBool::new(false),
            directory,
            cleanup,
            handle: runtime.handle().clone(),
            runs: Mutex::new(Instances::new(computer)),
            discovered_dispatches: Mutex::new(BTreeMap::new()),
            pending_groups: Mutex::new(BTreeMap::new()),
            cancelled_setups: Mutex::new(BTreeSet::new()),
            provider_stops: Mutex::new(Vec::new()),
            requests: Mutex::new(BTreeMap::new()),
            cancelled_attempts: Mutex::new(BTreeSet::new()),
            secrets,
            stores: Mutex::new(BTreeMap::new()),
            program_lock: Mutex::new(()),
            errors: Arc::new(Mutex::new(Vec::new())),
            completion_executor: Mutex::new(None),
        });
        let weak = Arc::downgrade(&inner);
        runtime.spawn(async move {
            loop {
                tokio::time::sleep(renew_after).await;
                let Some(inner) = weak.upgrade() else { break };
                if inner.stopping.load(Ordering::SeqCst) {
                    break;
                }
                inner.check(true);
            }
        });
        let (git, deliveries) = tokio::sync::mpsc::channel(16);
        runtime.spawn(egress::serve(Arc::downgrade(&inner), deliveries));
        Ok(Self {
            inner,
            git: Mutex::new(Some(git)),
            shutdown_diagnostics: Mutex::new(Vec::new()),
            _runtime: runtime,
        })
    }
    /// Decorate deferred transitions without prolonging the runner's lifetime.
    pub fn set_completion_executor(&self, executor: Weak<dyn Executor>) {
        *self.inner.completion_executor.lock().unwrap() = Some(executor);
    }
    pub fn executor(&self) -> Arc<dyn Executor> {
        Arc::new(self.inner.clone())
    }
    /// Fixed diagnostics only: never child stderr, environment values, arguments or identity.
    pub fn diagnostics(&self) -> Vec<String> {
        let mut errors = self.inner.errors.lock().unwrap().clone();
        errors.extend(self.shutdown_diagnostics.lock().unwrap().iter().cloned());
        errors
    }
    #[cfg(feature = "store-checks")]
    pub fn test_renewal(&self, wall: u64, elapsed: u64, renew: bool) -> bool {
        self.inner.role.lock().unwrap().inject(wall, elapsed, renew);
        self.inner.check(true).is_some()
    }

    #[cfg(feature = "store-checks")]
    pub fn test_busy_writer_on_wake(&self) -> bool {
        let shell = self.inner.shell.upgrade().unwrap();
        let writer = shell.writer.lock().unwrap();
        let (entered, sampled) = std::sync::mpsc::channel();
        self.inner.role.lock().unwrap().wake_past_deadlines(entered);
        std::thread::scope(|scope| {
            let wake = scope.spawn(|| self.inner.check(false));
            sampled.recv_timeout(Duration::from_secs(5)).unwrap();
            let admission = scope.spawn(|| self.inner.check(false));
            // Hold the same lock as a slow commit beyond the injected issuer's wait.
            std::thread::sleep(Duration::from_millis(500));
            let blocked = !wake.is_finished() && !admission.is_finished();
            drop(writer);
            let renewed = wake.join().unwrap();
            let admitted = admission.join().unwrap();
            blocked && renewed.is_some() && admitted == renewed
        })
    }

    #[cfg(feature = "store-checks")]
    pub fn test_instance(&self, subject: &str) -> Option<Uuid> {
        let runs = self.inner.runs.lock().unwrap();
        runs.get(subject)
            .map(|r| r.instance.id)
            .or_else(|| runs.providers.get(subject).map(|p| p.instance.id))
    }

    #[cfg(feature = "store-checks")]
    pub fn test_transport_closed(&self, subject: &str) -> bool {
        let runs = self.inner.runs.lock().unwrap();
        runs.get(subject)
            .expect("missing test run")
            .transport_closed()
    }

    pub fn running_count(&self) -> usize {
        self.inner
            .runs
            .lock()
            .unwrap()
            .values()
            .filter(|r| {
                !r.service.is_closed()
                    && !r.service.peer().is_transport_closed()
                    && !r.group.stopped.load(Ordering::SeqCst)
            })
            .count()
    }
    /// Ask every owned run to end, then record only process groups seen absent.
    /// All runs share one grace period and one three-second confirmation period.
    pub fn shutdown(&self) {
        // OPS-037/LIF-043: a cut retirement still sends its provider stop. Wait only
        // for deferred dispatch, never for the provider's result, before ending runs.
        let pending = std::mem::take(&mut *self.inner.provider_stops.lock().unwrap());
        if self.inner.shell.upgrade().is_some() {
            // DL16: all deferred stops share this short dispatch allowance.
            let deadline = Instant::now() + Duration::from_secs(3);
            for (intent, sent) in pending {
                if self.inner.cut_retirement_stop(&intent)
                    && sent
                        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                        .is_err()
                {
                    self.shutdown_diagnostics.lock().unwrap().push(
                            "provider stop dispatch did not finish within the three-second shutdown allowance".into(),
                        );
                }
            }
        }
        // Serialize shutdown with the spawn-and-register section, so a deferred start
        // cannot register a fresh group just after shutdown's group scan.
        let mut runs = {
            let _spawns = self.inner.cancelled_setups.lock().unwrap();
            if self.inner.stopping.swap(true, Ordering::SeqCst) {
                return;
            }
            self.git.lock().unwrap().take();
            if let Some(shell) = self.inner.shell.upgrade() {
                shell.git.withdraw_all(false);
            }
            let runs = self.inner.runs.lock().unwrap().drain();
            let pending = std::mem::take(&mut *self.inner.pending_groups.lock().unwrap());
            for group in pending.values().flatten() {
                if !runs.values().any(|run| Arc::ptr_eq(&run.group, group)) {
                    group.stop();
                }
            }
            runs
        };
        let Some(shell) = self.inner.shell.upgrade() else {
            return;
        };
        let deadline = Instant::now() + shell.config.stop_grace;
        for run in runs.values() {
            run.ending_at_shutdown();
            run.group.request_stop();
        }
        self.await_stops(&shell, &mut runs, deadline);
        if !runs.is_empty() {
            for run in runs.values() {
                run.group.stop();
            }
            self.await_stops(&shell, &mut runs, Instant::now() + Duration::from_secs(3));
        }
        for subject in runs.keys() {
            self.shutdown_diagnostics.lock().unwrap().push(format!(
                "the run of object {subject} was not seen to end within 3 seconds of KILL, so its stop was not recorded"
            ));
        }
    }
    fn await_stops(&self, shell: &Shell, runs: &mut BTreeMap<String, Arc<Run>>, deadline: Instant) {
        loop {
            runs.retain(|subject, run| {
                if !run.group.is_absent() {
                    return true;
                }
                run.entries.remove();
                if run.url.is_none() && shell
                    .submit(
                        json!({"kind":"builtin-run-stopped","object":subject,
                            "provider":run.ending_at_shutdown()}),
                        &crate::MissingExecutor,
                    )
                    .is_err()
                {
                    self.shutdown_diagnostics.lock().unwrap().push(
                        "stopped run observation could not be persisted; inspect and set up the object again to refresh its status".into(),
                    );
                }
                false
            });
            if runs.is_empty() || Instant::now() >= deadline {
                return;
            }
            std::thread::sleep(
                Duration::from_millis(10).min(deadline.saturating_duration_since(Instant::now())),
            );
        }
    }
}
impl Drop for Runner {
    fn drop(&mut self) {
        let previous = self.shutdown_diagnostics.lock().unwrap().len();
        self.shutdown();
        for line in self
            .shutdown_diagnostics
            .lock()
            .unwrap()
            .iter()
            .skip(previous)
        {
            eprintln!("runner: {line}");
        }
    }
}
/// An opaque capability. Only a Runner belonging to this shell can
/// take a queued permit and defer the decision to DispatchGate::claim.
pub struct MachineDispatch<'a>(&'a Arc<Inner>);

impl MachineDispatch<'_> {
    pub(super) fn start(
        &self,
        shell: &Shell,
        intent: &Value,
        permit: &mut Option<crate::Permit>,
    ) -> Result<Execution> {
        if !std::ptr::eq(self.0.shell.as_ptr(), shell) {
            return Err("OPS-037: the dispatch belongs to another controller".into());
        }
        self.0.dispatch_later(intent, false, permit)
    }
}

impl Executor for Runner {
    fn machine_dispatch(&self) -> Option<MachineDispatch<'_>> {
        Some(MachineDispatch(&self.inner))
    }

    fn private_holders(&self, resource: &str) -> Vec<String> {
        self.inner.private_holders(resource)
    }

    fn private_dispatch(
        &self,
        intent: crate::runner::PrivateCall<'_>,
    ) -> crate::runner::PrivateAnswer {
        self.inner.private_dispatch(intent)
    }
    fn provider_call(&self, intent: &Value, identity: Option<&RunIdentity>) -> Result<Execution> {
        self.inner.provider_call(intent, identity)
    }
    fn builtin_runner(&self, intent: &Value, identity: Option<&RunIdentity>) -> Result<Execution> {
        self.inner.builtin_runner(intent, identity)
    }
    fn dispatch(&self, intent: &Value) -> Result<Execution> {
        self.inner.dispatch(intent)
    }
    fn refresh_tools_and_call(&self, intent: &Value) -> Result<Execution> {
        self.inner.refresh_tools_and_call(intent)
    }
    fn cancel(&self, intent: &Value) -> Result<Execution> {
        self.inner.cancel(intent)
    }
    fn cancel_setup_parts(&self, intent: &Value) -> Result<Execution> {
        self.inner.cancel_setup_parts(intent)
    }
}
// Arc permits deferred work to use the same executor for any intents its completion emits.
impl Executor for Arc<Inner> {
    fn machine_dispatch(&self) -> Option<MachineDispatch<'_>> {
        Some(MachineDispatch(self))
    }

    fn private_holders(&self, resource: &str) -> Vec<String> {
        self.runs
            .lock()
            .unwrap()
            .values()
            .filter(|run| run.secret_resources.contains(resource))
            .map(|run| run.instance.id.to_string())
            .collect()
    }

    fn private_dispatch(
        &self,
        intent: crate::runner::PrivateCall<'_>,
    ) -> crate::runner::PrivateAnswer {
        // Called from the service's blocking worker, outside the writer lock.
        self.handle.block_on(self.consume(intent))
    }

    fn provider_call(&self, intent: &Value, identity: Option<&RunIdentity>) -> Result<Execution> {
        if !self.admit(intent)? {
            return Ok(Execution::SetupReport(json!({"kind":"epoch-refused"})));
        }
        let generation = self.check(false);
        if !string(intent, "operation")?.ends_with("#stop.v1") && generation.is_none() {
            return Ok(Execution::SetupReport(json!({"kind":"lease-expired"})));
        }
        self.provider_later(intent, identity, generation.unwrap_or_default())
    }
    fn builtin_runner(&self, intent: &Value, identity: Option<&RunIdentity>) -> Result<Execution> {
        if !self.admit(intent)? {
            return Ok(Execution::SetupReport(json!({"kind":"epoch-refused"})));
        }
        let subject = string(intent, "subject")?.to_owned();
        let operation = string(intent, "operation")?;
        if operation.ends_with("#inspect-run.v1") {
            let current = self.runs.lock().unwrap().get(&subject).cloned();
            if let Some(r) = &current
                && r.group.stopped.load(Ordering::SeqCst)
            {
                r.group.confirm_absence();
            }
            let runs = self.runs.lock().unwrap();
            let state = match runs.get(&subject) {
                Some(r) if !r.transport_closed() && !r.group.stopped.load(Ordering::SeqCst) => {
                    "running"
                }
                Some(r) if !r.group.is_absent() => "unknown",
                _ if self.stop_pending(&subject) => "unknown",
                _ => "stopped",
            };
            return Ok(Execution::SetupReport(
                json!({"kind":"inspect-run","state":state}),
            ));
        }
        if operation.ends_with("#stop.v1") {
            let (run, uncertain) = {
                // A spawn either publishes its group under this lock or observes
                // the invalidated reservation before creating the child.
                let _spawns = self.cancelled_setups.lock().unwrap();
                let mut runs = self.runs.lock().unwrap();
                let start = runs.invalidate(&subject);
                let run = runs.remove(&subject);
                let pending = start
                    .as_ref()
                    .and_then(|s| Some((&s.candidate, s.initializing.get()?)));
                let mut stops = self.uncertain.lock().unwrap();
                for (instance, group) in pending
                    .into_iter()
                    .chain(run.as_ref().map(|r| (&r.instance, &r.group)))
                {
                    group.stop();
                    if !group.is_absent() {
                        stops.insert(subject.clone(), (instance.clone(), group.clone()));
                    }
                }
                (run, stops.get(&subject).map(|(_, g)| g.clone()))
            };
            if let Some(run) = run {
                self.note_provider_end(&run, ProviderEndCause::Stopped);
            }
            let uncertain = uncertain.is_some_and(|group| !group.confirm_absence());
            return Ok(Execution::SetupReport(
                json!({"kind":"stop","outcome":if uncertain{"unknown"}else{"succeeded"}}),
            ));
        }
        if !operation.ends_with("#run.v1") {
            return Ok(Execution::Missing);
        }
        let Some(generation) = self.check(false) else {
            return Ok(Execution::SetupReport(
                json!({"kind":"lease-expired","notStarted":true}),
            ));
        };
        let identity = identity.ok_or("runner needs materialized identity")?;
        let reserved = {
            let mut runs = self.runs.lock().unwrap();
            if self.stop_pending(&subject)
                || runs.get(&subject).is_some_and(|r| !r.group.is_absent())
            {
                return Ok(Execution::SetupReport(
                    json!({"kind":"run","outcome":"unknown"}),
                ));
            }
            runs.reserve(&subject, generation)
        };
        let start = match reserved {
            Ok(start) => start,
            Err(error) => {
                self.errors.lock().unwrap().push(error);
                return Ok(Execution::SetupReport(
                    json!({"kind":"run","outcome":"unknown"}),
                ));
            }
        };
        let entries = RunEntries::new(self.errors.clone(), self.cleanup.clone());
        if let Some(directory) = identity.take_directory() {
            entries.keep("runs", directory);
        }
        let identity = identity.environment.clone();
        let intent = intent.clone();
        let this = self.clone();
        self.handle.spawn(async move {
            let invocation = intent["invocation"].as_str().unwrap().to_owned();
            let placement = intent["placement"].clone();
            let (outcome, native_run) = match this
                .start_owned(
                    intent,
                    identity,
                    entries,
                    &start,
                    Launch::Placement(placement.clone()),
                )
                .await
            {
                Ok(run) => ("succeeded", Some(run)),
                Err(error) => {
                    let spawned = start.native_may_have_started();
                    if !spawned && error == PLACEMENT_LOST {
                        ("placement-lost", None)
                    } else {
                        let message = if start.program_absent() {
                            "The program did not start. The guard could not prepare or execute it. Check the command, its permissions and launch inputs, then request setup again."
                        } else {
                            &error
                        };
                        this.errors
                            .lock()
                            .unwrap()
                            .push(format!("{}: {message}", start.candidate.label()));
                        // Stopping the group cannot undo effects before initialization (OPS-004).
                        (if spawned { "unknown" } else { "failed" }, None)
                    }
                }
            };
            let executor = this
                .completion_executor
                .lock()
                .unwrap()
                .as_ref()
                .and_then(Weak::upgrade);
            let Some(shell) = this.shell.upgrade() else {
                return;
            };
            if let Err(e) = this.report_start(
                &shell,
                start,
                &invocation,
                if outcome == "placement-lost" {
                    json!({"kind":outcome,"placement":placement})
                } else {
                    json!({"kind":"run","outcome":outcome})
                },
                None,
                executor.as_deref().unwrap_or(&this),
            ) {
                this.errors.lock().unwrap().push(e);
                return;
            }
            drop(shell);
            if let Some(run) = native_run {
                this.observe_exit(&run).await;
            }
        });
        Ok(Execution::Deferred)
    }
    fn dispatch(&self, intent: &Value) -> Result<Execution> {
        self.dispatch_later(intent, false, &mut None)
    }
    fn refresh_tools_and_call(&self, intent: &Value) -> Result<Execution> {
        self.dispatch_later(intent, true, &mut None)
    }
    fn cancel(&self, intent: &Value) -> Result<Execution> {
        self.instruction(intent)?;
        let key = attempt(intent)?;
        self.cancelled_attempts.lock().unwrap().insert(key.clone());
        let request = self.requests.lock().unwrap().get(&key).cloned();
        if let Some((peer, id)) = request {
            self.handle.spawn(async move {
                let _ = notify_cancel(&peer, id, None).await;
            });
        }
        Ok(Execution::Done)
    }
    fn cancel_setup_parts(&self, intent: &Value) -> Result<Execution> {
        self.instruction(intent)?;
        let setup = string(intent, "invocation")?;
        self.cancelled_setups.lock().unwrap().insert(setup.into());
        for run in self
            .runs
            .lock()
            .unwrap()
            .values()
            .filter(|r| r.setup == setup)
        {
            run.group.stop();
        }
        if let Some(groups) = self.pending_groups.lock().unwrap().get(setup) {
            for group in groups {
                group.stop();
            }
        }
        Ok(Execution::Done)
    }
}
impl Inner {
    fn stop_pending(&self, subject: &str) -> bool {
        let mut stops = self.uncertain.lock().unwrap();
        stops.retain(|_, (_, group)| !group.is_absent());
        stops.contains_key(subject)
    }

    // The only timer and admission path. Never wait for process termination
    // here: the executor can be called on the runtime that must reap it.
    fn check(&self, timer: bool) -> Option<u64> {
        self.check_role(&mut self.role.lock().unwrap(), timer)
    }

    // Acquire the live view and renew before the writer. Never hold the writer
    // while waiting for a lease issuer. Keep the role fenced through first use.
    pub(crate) fn git_use<T>(
        &self,
        instance: &Instance,
        generation: u64,
        epoch: u64,
        use_route: impl FnOnce(
            &conduit_controller::State,
            &Role,
        ) -> std::result::Result<T, egress::Error>,
    ) -> std::result::Result<T, egress::Error> {
        use egress::Error;
        let runs = self.runs.lock().map_err(|_| Error::Unknown)?;
        let mut role = self.role.lock().map_err(|_| Error::Unknown)?;
        let shell = self.shell.upgrade().ok_or(Error::Unknown)?;
        let writer = loop {
            let current = self.check_role(&mut role, false).ok_or(Error::Expired)?;
            if current != generation || role.current().epoch != epoch {
                return Err(Error::Stale);
            }
            match shell.writer.try_lock() {
                Ok(w) => break w,
                Err(std::sync::TryLockError::Poisoned(_)) => return Err(Error::Unknown),
                // Contention can cross either lease deadline. Wait without
                // owning the writer, then renew before rechecking the grant.
                Err(std::sync::TryLockError::WouldBlock) => {
                    drop(shell.writer.lock().map_err(|_| Error::Unknown)?)
                }
            }
        };
        if shell.outcome_unknown.is_cancelled() {
            return Err(Error::Unknown);
        }
        let state = shell.committed_state(&writer).map_err(|_| Error::Unknown)?;
        if state.stop.is_some() {
            return Err(Error::Stopping);
        }
        if self.stopping.load(Ordering::SeqCst) {
            return Err(Error::Stopping);
        }
        let live = runs
            .get(&instance.object)
            .is_some_and(|r| r.instance.same_start(instance) && r.live());
        #[cfg(test)]
        let live = live
            || self
                .controlled
                .lock()
                .unwrap()
                .as_ref()
                .is_some_and(|r| r.same_start(instance));
        if !live {
            return Err(Error::Stale);
        }
        let result = use_route(&state, &role);
        drop(writer);
        if matches!(result, Err(Error::Expired)) {
            // The prepared request has been discarded and the receiver unlocked.
            // A successful renewal can serve only a subsequent request.
            self.check_role(&mut role, false);
        }
        result
    }

    fn check_role(&self, role: &mut Role, timer: bool) -> Option<u64> {
        let epoch = role.current().epoch;
        // An epoch refusal ends this generation under the same lock. During
        // cleanup and on later ticks keep fencing, without another record.
        let current = self.accept_epoch("lease", epoch, role.is_live());
        match role.check(current.is_ok(), timer) {
            Check::Live(generation) => Some(generation),
            Check::Blocked => None,
            Check::Lapse(lease, bound) => {
                if let Some(shell) = self.shell.upgrade() {
                    shell.git.withdraw_all(true);
                }
                if let Err(reason) = current {
                    self.errors.lock().unwrap().push(reason);
                }
                self.errors.lock().unwrap().push(format!(
                    "ACC-001: The machine role's lease expired (MCH-033, {bound}, elapsed deadline {:?}). {}",
                    lease.deadline,
                    lease.message()
                ));
                if let Some(owner) = self.owner.upgrade() {
                    self.handle.spawn(async move {
                        owner.end_lease(lease).await;
                    });
                }
                None
            }
        }
    }

    async fn end_lease(self: Arc<Self>, lease: Lease) {
        self.machine_child.lock().unwrap().take();
        let (bridges, initializing) = {
            // Serialize with spawn and publication. No later lease is usable
            // until this pass has removed the old sessions and reported ends.
            let _spawns = self.cancelled_setups.lock().unwrap();
            let mut runs = self.runs.lock().unwrap();
            let initializing = runs.invalidate_all();
            let bridges = std::mem::take(&mut runs.providers);
            for group in self.pending_groups.lock().unwrap().values().flatten() {
                if !runs.values().any(|r| Arc::ptr_eq(&r.group, group)) {
                    group.stop();
                }
            }
            for run in runs.values() {
                if let Some(provider) = &run.provider {
                    provider
                        .end
                        .lock()
                        .unwrap()
                        .get_or_insert(ProviderEndCause::LeaseEnded);
                }
                if !bridges.values().any(|p| p.provider == run.instance.id) {
                    run.group.stop();
                }
            }
            (bridges, initializing)
        };
        // An authorized stop is cleanup, never a new grant. Use only the
        // original provider session, without the run's identity or arguments.
        let mut stops = tokio::task::JoinSet::new();
        for stop in bridges.into_values() {
            let owner = self.clone();
            stops.spawn(async move { owner.stop_owned(stop).await });
        }
        while stops.join_next().await.is_some() {}
        let runs = self.runs.lock().unwrap().drain();
        for run in runs.values() {
            run.group.stop();
        }
        let until = tokio::time::Instant::now() + Duration::from_secs(3);
        for start in initializing {
            let group = start.initializing.get().unwrap();
            if !self.confirm_stop(&start.candidate, group, until).await {
                continue;
            }
            // A setup which never published has no running observation to
            // reverse. Its waiting caller receives the lease refusal.
            if start.stop.get().is_none() {
                self.keep_end(&start.candidate, group, lease);
            } else if start.prior.is_none() {
                self.errors.lock().unwrap().push(format!("{} lost its initializing bridge on lease expiry (MCH-033). Inspect the provider for its end.",start.candidate.label()));
            }
        }
        for (object, run) in runs {
            let label = run.instance.label();
            if !self.confirm_stop(&run.instance, &run.group, until).await {
                continue;
            }
            run.entries.remove();
            if run.url.is_some() {
                self.errors.lock().unwrap().push(format!("{label} lost its bridge on lease expiry (MCH-033). Inspect the provider for its end."));
                continue;
            }
            let input = if let Some(provider) = &run.provider {
                if *provider.end.lock().unwrap() != Some(ProviderEndCause::LeaseEnded) {
                    continue;
                }
                json!({"kind":"builtin-secret-provider-exited","object":object,
                    "launch":run.setup,"cause":"lease-ended"})
            } else {
                json!({"kind":"builtin-run-stopped","object":object,
                    "endCause":"lease-ended","endMessage":lease.message()})
            };
            self.keep_end(&run.instance, &run.group, lease);
            if !self
                .shell
                .upgrade()
                .is_some_and(|s| s.submit(input, &crate::MissingExecutor).is_ok())
            {
                self.errors.lock().unwrap().push(format!(
                    "{label} ended but its lease-ended report could not be committed (MCH-033)."
                ));
            }
        }
        self.role.lock().unwrap().applied();
    }

    async fn confirm_stop(
        &self,
        instance: &Instance,
        group: &Arc<ProcessGroup>,
        until: tokio::time::Instant,
    ) -> bool {
        while !group.is_absent() && tokio::time::Instant::now() < until {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        if group.is_absent() {
            return true;
        }
        self.errors.lock().unwrap().push(format!(
            "{} was not seen to end after lease expiry (MCH-033). Its stop is uncertain.",
            instance.label()
        ));
        self.uncertain
            .lock()
            .unwrap()
            .insert(instance.object.clone(), (instance.clone(), group.clone()));
        false
    }

    fn keep_end(&self, instance: &Instance, group: &ProcessGroup, lease: Lease) {
        self.errors.lock().unwrap().push(format!(
            "{} ended (lease-ended). {}{}",
            instance.label(),
            lease.message(),
            group.exit_detail()
        ));
    }

    fn accept_epoch(&self, kind: &str, received: u64, report: bool) -> Result<()> {
        let mut fence = self.fence.lock().unwrap();
        let highest = fence.observe(received)?;
        if received >= highest {
            return Ok(());
        }
        let reason = format!(
            "Machine role refused {kind} epoch {received} below highest epoch {highest}. {} Use the current store.",
            fence.description()
        );
        drop(fence);
        if !report {
            return Err(reason);
        }
        let input = json!({"kind":"role-refused-epoch","instructionKind":kind,"received":received,"highest":highest});
        if !self
            .shell
            .upgrade()
            .is_some_and(|s| s.submit(input, &crate::MissingExecutor).is_ok())
        {
            self.errors
                .lock()
                .unwrap()
                .push(format!("{reason} The refusal could not be committed."));
        }
        Err(reason)
    }

    fn admit(&self, intent: &Value) -> Result<bool> {
        match self.instruction(intent) {
            Err(e) if intent.get("invocation").is_none() || !intent["epoch"].is_u64() => Err(e),
            outcome => Ok(outcome.is_ok()),
        }
    }

    fn instruction(&self, intent: &Value) -> Result<()> {
        self.accept_epoch(
            "instruction",
            intent["epoch"]
                .as_u64()
                .ok_or("Missing instruction epoch (MCH-036). Restore a consistent store.")?,
            true,
        )
    }

    // Commit against the reserved subject. Release it before driving the
    // follow-up intents, which may synchronously refer to the same object.
    fn report_start(
        &self,
        shell: &Shell,
        start: Arc<Start>,
        setup: &str,
        report: Value,
        provider: Option<&Value>,
        executor: &dyn Executor,
    ) -> Result<()> {
        let live = report["kind"] == "stop" || self.check(false) == Some(start.generation);
        let committed = {
            let runs = self.runs.lock().unwrap();
            let report = if !live {
                let not_started = provider.is_none() && !start.native_may_have_started();
                let mut expired = json!({"kind":"lease-expired","notStarted":not_started,"provider":provider.map(|call| &call["outcome"])});
                if provider.is_some_and(|call| call["extensionRejected"] == true) {
                    expired["extensionRejected"] = json!(true);
                }
                expired
            } else if !runs.reserved(&start) {
                json!({"kind":"run","outcome":"unknown"})
            } else if start
                .stop
                .get()
                .is_none_or(|(id, _)| runs.values().any(|r| r.instance.id == *id))
            {
                report
            } else {
                json!({"kind":"run","outcome":"unknown"})
            };
            let committed = shell.commit_input(
                json!({"kind":"setup-report","invocation":setup,"report":report}),
                true,
            )?;
            drop(start);
            committed
        };
        shell.drive_committed(
            committed.intents,
            committed.notifications,
            committed.guard_asks,
            committed.fault_endings.is_some(),
            executor,
        )
    }

    fn spawn(
        &self,
        program: &Path,
        args: &[String],
        cwd: &Path,
        env: &BTreeMap<String, String>,
        reservation: (&str, Option<&Arc<Start>>, Launch),
        mode: SpawnMode,
    ) -> Result<(Child, Arc<ProcessGroup>, bool)> {
        let (setup, start, launch) = reservation;
        let private = matches!(mode, SpawnMode::Private);
        let shell = self.shell.upgrade().ok_or("shell stopped")?;
        let cancelled = self.cancelled_setups.lock().unwrap();
        if self.stopping.load(Ordering::SeqCst) || cancelled.contains(setup) {
            return Err("setup cancelled".into());
        }
        let (controller_end, guard_end) = UnixStream::pair().map_err(|_| "lifetime pipe failed")?;
        // Keep the source away from stdio and FD 3, which Command sets up before pre_exec.
        let fd = unsafe { libc::fcntl(guard_end.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 10) };
        if fd < 0 {
            return Err("lifetime descriptor failed".into());
        }
        let fd = unsafe { OwnedFd::from_raw_fd(fd) };
        let (launch_writer, launch_fd) = if private {
            let (writer, reader) = UnixStream::pair().map_err(|_| "private launch pipe failed")?;
            let fd = unsafe { libc::fcntl(reader.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 10) };
            if fd < 0 {
                return Err("private launch descriptor failed".into());
            }
            (Some(writer), Some(unsafe { OwnedFd::from_raw_fd(fd) }))
        } else {
            (None, None)
        };
        let mut command = Command::new(&self.guard);
        command.arg("__run-guard").env_clear();
        let file_store = matches!(mode, SpawnMode::FileStore);
        if file_store {
            let directory = self
                .secrets
                .as_ref()
                .ok_or("SEC-006: missing secretsDirectory")?;
            let source = unsafe { libc::fcntl(directory.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 10) };
            if source < 0 {
                return Err("SEC-006: cannot duplicate secretsDirectory".into());
            }
            // SAFETY: this fresh descriptor cannot collide with the lifetime FD
            // or the private launch pipe. All parent handles remain close-on-exec.
            let source = unsafe { OwnedFd::from_raw_fd(source) };
            command.arg("--file-store").arg(program);
            unsafe {
                command.pre_exec(move || {
                    if libc::dup2(source.as_raw_fd(), 4) < 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
        } else if private {
            command.arg("--private-launch").arg(program);
        } else {
            command
                .arg(
                    serde_json::to_string(&env.keys().collect::<Vec<_>>())
                        .map_err(|_| "guard environment encoding failed")?,
                )
                .arg(program)
                .args(args)
                .envs(env);
        }
        command
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .process_group(0);
        unsafe {
            command.pre_exec(move || {
                if libc::dup2(fd.as_raw_fd(), 3) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                if let Some(launch_fd) = &launch_fd
                    && libc::dup2(launch_fd.as_raw_fd(), 4) < 0
                {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let mut command = tokio::process::Command::from(command);
        let generation = self.check(false);
        if generation.is_none() || start.is_some_and(|s| generation != Some(s.generation)) {
            return Err("ACC-001: machine role lease expired before spawn".into());
        }
        if start.is_some_and(|s| !self.runs.lock().unwrap().reserved(s)) {
            return Err("Setup lost its Instance reservation before spawn (INST-004).".into());
        }
        // The guard process is the last unsent own-runner handoff. A
        // bridge connects to an existing program. SEC-005 store calls have no Instance.
        let native = if let Launch::Placement(placement) = launch {
            let start = start.ok_or("Native launch needs an Instance reservation (INST-004).")?;
            let writer = shell.writer.lock().map_err(|_| "writer lock poisoned")?;
            if !conduit_controller::placement::current(
                shell.committed_state(&writer)?.as_ref(),
                &json!(setup),
                &json!(start.candidate.object),
                &placement,
            ) {
                return Err(PLACEMENT_LOST.into());
            }
            Some((writer, start))
        } else {
            None
        };
        let child = command
            .kill_on_drop(true)
            .spawn()
            .map_err(|_| "guard spawn failed")?;
        if let Some((writer, start)) = native {
            // Both launch modes cross the same boundary, before any fallible
            // bookkeeping, private argument transfer or MCP initialization.
            start.native_spawned.store(true, Ordering::SeqCst);
            drop(writer);
        }
        drop(command);
        let group = Arc::new(ProcessGroup {
            pid: child.id().ok_or("guard has no PID")? as i32,
            stopped: AtomicBool::new(false),
            lifetime: Mutex::new(Some(controller_end)),
            reported: Default::default(),
        });
        let mut groups = shell.run_groups.lock().unwrap();
        groups.retain(|g| !g.stopped.load(Ordering::SeqCst));
        groups.push(group.clone());
        drop(groups);
        let mut pending = self.pending_groups.lock().unwrap();
        pending.retain(|_, groups| {
            groups.retain(|g| !g.stopped.load(Ordering::SeqCst));
            !groups.is_empty()
        });
        pending.entry(setup.into()).or_default().push(group.clone());
        // A probe is cancellable, but only the following bridge can initialize.
        if let Some(start) = start
            && !matches!(mode, SpawnMode::Probe)
        {
            let _ = start.initializing.set(group.clone());
        }
        drop(pending);
        drop(cancelled);
        // Interrupt while the writer is still open. An EOF here could let
        // the guard prove a decode failure, masking the uncertain handoff.
        #[cfg(test)]
        if launch_writer.is_some()
            && self
                .interrupt_private_transfer
                .swap(false, Ordering::SeqCst)
        {
            group.stop();
            return Ok((child, group, true));
        }
        let private_launch_failed = launch_writer.is_some_and(|writer| {
            serde_json::to_writer(
                writer,
                &PrivateLaunch {
                    arguments: args.to_vec(),
                    environment: env.clone(),
                },
            )
            .is_err()
        });
        // Only a private launch can fail after spawn. Its caller owns stopping
        // and asynchronously reaping this child before removing any run entries.
        Ok((child, group, private_launch_failed))
    }

    #[cfg(test)]
    async fn start(&self, intent: Value, identity: BTreeMap<String, String>) -> Result<Arc<Run>> {
        let generation = self.check(false).unwrap();
        let start = self
            .runs
            .lock()
            .unwrap()
            .reserve(string(&intent, "subject")?, generation)?;
        self.start_owned(
            intent,
            identity,
            RunEntries::new(self.errors.clone(), self.cleanup.clone()),
            &start,
            // These subprocess fixtures exercise the transport without a controller setup.
            Launch::ScriptedPeer,
        )
        .await
    }

    async fn start_owned(
        &self,
        mut intent: Value,
        identity: BTreeMap<String, String>,
        entries: Arc<RunEntries>,
        start: &Arc<Start>,
        launch: Launch,
    ) -> Result<Arc<Run>> {
        let subject = string(&intent, "subject")?.to_owned();
        let setup = string(&intent, "invocation")?.to_owned();
        let shell = self.shell.upgrade().ok_or("shell stopped")?;
        let (config, state) = { (shell.config.clone(), shell.state()?) };
        // DL13, IFC-057. The current role has no remote native transport. A fixture host
        // may emulate the controller computer on the Linux build machine.
        let host_os = if cfg!(any(test, feature = "store-checks")) {
            "macos"
        } else {
            std::env::consts::OS
        };
        if !native_host_supported(host_os, &config.controller_url)
            || state
                .objects
                .iter()
                .find(|o| o["id"] == subject)
                .and_then(|o| o.get("machine"))
                .is_some_and(|machine| {
                    !state.objects.iter().any(|m| {
                        m["kind"] == "Machine"
                            && m["first_start"] == true
                            && m["id"] == machine["id"]
                    })
                })
        {
            return Err("Native launch requires the controller computer and loopback (DL13, IFC-057). Check placement.".into());
        }
        let mut secret_resources = BTreeSet::new();
        if let Some(bindings) = intent.get("secretBindings") {
            for map in bindings
                .as_object()
                .ok_or("SEC-010: invalid launch bindings")?
                .values()
            {
                for read in map
                    .as_object()
                    .ok_or("SEC-010: invalid launch bindings")?
                    .values()
                {
                    let id = state
                        .invocations
                        .iter()
                        .find(|v| v["id"] == *read && v["state"] == "succeeded")
                        .and_then(|v| v["target"].as_str())
                        .ok_or("SEC-010: missing committed launch read")?;
                    secret_resources.insert(id.to_owned());
                }
            }
        }
        let names = ["HOME", "LOGNAME", "PATH", "SHELL", "TERM", "USER"]
            .into_iter()
            .map(str::to_owned)
            .chain(config.pass_environment.iter().cloned())
            .collect::<BTreeSet<_>>();
        let inherited = names
            .into_iter()
            .filter_map(|name| std::env::var(&name).ok().map(|value| (name, value)));
        let RunEnvironments { object: env, .. } = prepare_run_environments(
            &shell,
            &subject,
            &mut intent["inputs"],
            inherited,
            &config.pass_environment,
            identity,
            &start.candidate.isolation,
        )?;
        drop(shell);
        let inputs = &intent["inputs"];
        let work = self.directory.join("work").join(Uuid::new_v4().to_string());
        let created = private_directory(&work);
        entries.add(work.clone());
        created?;
        let item = inputs["item"].clone();
        let bound_args = package_arguments(&item, inputs)?;
        let mode = if inputs.get("secrets").is_some() {
            SpawnMode::Private
        } else {
            SpawnMode::Standard
        };
        let observe = intent["observeProviderExit"] == true;
        drop(intent);
        if let Some(package) = item.get("package") {
            return Err(format!(
                "unsupported registryType: {}; nothing in v0 comes from a registry (D-51)",
                package["registryType"]
            ));
        }
        let (program, mut args) = self.command(&item, &subject, &state)?;
        args.extend(bound_args);
        let (mut child, group, private_launch_failed) = self.spawn(
            &program,
            &args,
            &work,
            &env,
            (&setup, Some(start), launch),
            mode,
        )?;
        entries.spawned.store(true, Ordering::SeqCst);
        if private_launch_failed {
            group.stop();
            let _ = child.wait().await;
            entries.remove();
            return Err("private run launch failed".into());
        }
        drop((args, env));
        // Diagnostics only. Never use persisted PIDs to inspect or kill a
        // process after reopening: the OS may have reused them for another process.
        let diagnostic = self
            .directory
            .join("run-groups")
            .join(Uuid::new_v4().to_string());
        let written = crate::store::atomic_write(
            &self.directory.join("run-groups"),
            diagnostic.file_name().unwrap().to_str().unwrap(),
            &serde_json::to_vec(&json!({"controller":std::process::id(),"group":group.pid}))
                .map_err(|_| "process group diagnostic encoding failed")?,
        );
        entries.add(diagnostic);
        if let Err(error) = written {
            group.stop();
            let _ = child.wait().await;
            entries.remove();
            return Err(error);
        }
        let responses = Arc::new(Mutex::new(HashMap::new()));
        let Some(stdout) = child.stdout.take() else {
            group.stop();
            let _ = child.wait().await;
            entries.remove();
            return Err("missing stdout".into());
        };
        let transport = Wire {
            reader: BufReader::new(stdout).lines(),
            writer: Arc::new(AsyncMutex::new(child.stdin.take())),
            responses: responses.clone(),
        };
        let initialized =
            tokio::time::timeout(config.initialize_timeout, ().serve(transport)).await;
        let service = match initialized {
            Ok(Ok(service)) => service,
            _ => {
                group.stop();
                let _ = child.wait().await;
                entries.remove();
                return Err("MCP initialize failed or deadline passed".into());
            }
        };
        responses.lock().unwrap().clear();
        let run = {
            let cancelled = self.cancelled_setups.lock().unwrap();
            if self.stopping.load(Ordering::SeqCst)
                || cancelled.contains(&setup)
                || self.check(false) != Some(start.generation)
            {
                None
            } else {
                let run = Arc::new(Run {
                    instance: start.candidate.clone(),
                    service,
                    entries: entries.clone(),
                    group: group.clone(),
                    responses,
                    discovery: OnceCell::new(),
                    setup,
                    secret_resources,
                    provider: observe.then(|| ProviderLaunch {
                        subject: subject.clone(),
                        end: Mutex::new(None),
                    }),
                    url: None,
                });
                self.runs
                    .lock()
                    .unwrap()
                    .publish(start, run.clone())
                    .then_some(run)
            }
        };
        let Some(run) = run else {
            group.stop();
            let _ = child.wait().await;
            entries.remove();
            return Err("setup cancelled".into());
        };
        // Reap the guard after lifetime termination; keep it owned while the session runs.
        let group = run.group.clone();
        self.handle.spawn(async move {
            let _ = child.wait().await;
            group.stop();
            entries.remove();
        });
        Ok(run)
    }

    async fn observe_exit(&self, run: &Run) {
        let socket = run
            .group
            .lifetime
            .lock()
            .unwrap()
            .as_ref()
            .and_then(|fd| fd.try_clone().ok());
        let Some(socket) = socket else {
            self.note_provider_end(run, ProviderEndCause::Exited);
            return;
        };
        if socket.set_nonblocking(true).is_err() {
            return;
        }
        let Ok(mut socket) = tokio::net::UnixStream::from_std(socket) else {
            return;
        };
        // An exit status or EOF means the child or its guard ended. The first
        // cause claimed for the launch governs, including during shutdown.
        let mut bytes = [0; 4];
        let ended = socket.read_exact(&mut bytes).await;
        if ended.is_ok() {
            let _ = run.group.reported.set(i32::from_be_bytes(bytes));
        }
        if ended.is_ok()
            || ended.is_err_and(|error| {
                matches!(
                    error.kind(),
                    std::io::ErrorKind::UnexpectedEof | std::io::ErrorKind::ConnectionReset
                )
            })
        {
            self.note_provider_end(run, ProviderEndCause::Exited);
            // An exit report, unlike transport closure, lets us reap the guard.
            run.group.stop();
        }
    }

    fn note_provider_end(&self, run: &Run, cause: ProviderEndCause) {
        let Some(provider) = &run.provider else {
            return;
        };
        {
            let mut end = provider.end.lock().unwrap();
            if end.is_some() {
                return;
            }
            *end = Some(cause);
        }
        let runs = self.runs.lock().unwrap();
        if cause != ProviderEndCause::Stopped && !runs.owns(run) {
            return;
        }
        if let Some(shell) = self.shell.upgrade()
            && let Err(error) = shell.submit(
                json!({"kind":"builtin-secret-provider-exited","object":provider.subject,
                    "launch":run.setup,"cause":cause}),
                &crate::MissingExecutor,
            )
        {
            self.errors.lock().unwrap().push(error);
        }
    }
    fn command(
        &self,
        item: &Value,
        subject: &str,
        state: &conduit_controller::State,
    ) -> Result<(PathBuf, Vec<String>)> {
        let command = item["command"]
            .as_array()
            .ok_or("item has no command or package")?;
        let raw = command
            .first()
            .and_then(Value::as_str)
            .ok_or("empty command")?;
        // The resolver expands relative programs. Recover their original path from the
        // selected installed snapshot; never execute an expanded path outside the store.
        let object = state
            .objects
            .iter()
            .find(|o| o["id"] == subject)
            .ok_or("run subject missing")?;
        let selected = object["resolved_implementations"]
            .as_object()
            .and_then(|m| m.values().find(|v| &v["item"] == item));
        let installed = selected.and_then(|v| state.selected_package_item(object, v));
        let was_relative =
            selected.is_some_and(|v| conduit_controller::selected_relative_program(object, v));
        let program = if let Some((package, original)) = installed.filter(|(_, original)| {
            original["command"][0]
                .as_str()
                .is_some_and(|program| program.contains('/') && !Path::new(program).is_absolute())
        }) {
            let command = original["command"][0].as_str().unwrap();
            let item_name = selected
                .and_then(|s| s["selection"].as_str())
                .and_then(|s| s.rsplit_once('#'))
                .map_or("implementation", |(_, n)| n);
            let local = state.objects.iter().find(|o| {
                o["kind"] == "Machine" && o["first_start"] == true && o.get("spec").is_none()
            });
            let pair = local.and_then(|o| o["platform"].as_str().map(str::to_owned));
            let path = package
                .programs
                .get(item_name)
                .map(|form| form.path(item_name, "local", pair.as_deref()))
                .transpose()?
                .unwrap_or_else(|| command.into());
            let root = self.materialize_package(package)?;
            program_path(&root, &path)?
        } else if was_relative {
            return Err("relative program has no installed package files".into());
        } else if Path::new(raw).is_absolute() || !raw.contains('/') {
            PathBuf::from(raw)
        } else {
            return Err("relative program has no installed package files".into());
        };
        let args = command[1..]
            .iter()
            .map(|v| {
                v.as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| "non-string command argument".into())
            })
            .collect::<Result<_>>()?;
        Ok((program, args))
    }
    fn materialize_package(&self, package: &InstalledPackage) -> Result<PathBuf> {
        let materialize = || -> Result<PathBuf> {
            let _lock = self
                .program_lock
                .lock()
                .map_err(|_| "program lock poisoned")?;
            let hex = package
                .package
                .digest
                .strip_prefix("sha256:")
                .filter(|hex| {
                    hex.len() == 64
                        && hex
                            .bytes()
                            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                })
                .ok_or("invalid program-copy digest")?;
            let programs = self.directory.join("programs");
            let root = programs.join(hex);
            let members = program_members(&package.files)?;
            match fs::symlink_metadata(&root) {
                Ok(_) => {
                    if check_program_copy(&root, &members).is_ok() {
                        return Ok(root);
                    }
                    // A live process may still hold this tree. Never remove it here.
                    fs::rename(&root, programs.join(format!(".stale-{}", Uuid::new_v4())))
                        .map_err(|e| format!("cannot set aside program copy: {e}"))?;
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(format!("cannot inspect program copy: {e}")),
            }
            let temporary = programs.join(format!(".building-{}", Uuid::new_v4()));
            private_directory(&temporary)?;
            build_program_copy(&temporary, &members)?;
            fs::rename(&temporary, &root)
                .map_err(|e| format!("cannot publish program copy: {e}"))?;
            Ok(root)
        };
        materialize().map_err(|error| {
            format!(
                "package {} {} ({}): {error}",
                package.package.address, package.package.version, package.package.digest
            )
        })
    }
}

fn string<'a>(v: &'a Value, key: &str) -> Result<&'a str> {
    v[key].as_str().ok_or_else(|| format!("runner needs {key}"))
}
fn attempt(intent: &Value) -> Result<Attempt> {
    Ok((
        string(intent, "invocation")?.into(),
        intent["attempt"].as_u64().ok_or("runner needs attempt")?,
    ))
}
// None denotes the root or an implicit parent directory, as materialization has
// always supplied for installed snapshots. Admitted archives include their parents.
type ProgramMembers<'a> = BTreeMap<PathBuf, Option<&'a Member>>;

fn program_members(files: &BTreeMap<String, Member>) -> Result<ProgramMembers<'_>> {
    let mut members = BTreeMap::from([(PathBuf::new(), None)]);
    for (name, member) in files {
        let path = safe_join(Path::new(""), name)?;
        if path.as_os_str().is_empty() {
            return Err("empty program member path".into());
        }
        members.insert(path.clone(), Some(member));
        for parent in path.ancestors().skip(1) {
            members.entry(parent.into()).or_insert(None);
        }
    }
    for path in members.keys() {
        for parent in path.ancestors().skip(1) {
            if !matches!(members.get(parent), Some(None | Some(Member::Directory))) {
                return Err("program member parent is not a directory".into());
            }
        }
    }
    Ok(members)
}

fn program_link_target(name: &Path, target: &str) -> Result<PathBuf> {
    if Path::new(target).is_absolute() {
        return Err("absolute package link target".into());
    }
    let mut relative = PathBuf::new();
    for _ in name.parent().unwrap_or(Path::new("")).components() {
        relative.push("..");
    }
    // Preserve traversal through links before `..`, exactly as the archive reader
    // does. Relative links work in the temporary, published and quarantined trees.
    relative.push(target);
    Ok(relative)
}

fn build_program_copy(root: &Path, members: &ProgramMembers<'_>) -> Result<()> {
    for (name, member) in members {
        let path = root.join(name);
        match member {
            None | Some(Member::Directory) => {
                fs::create_dir_all(&path).map_err(|e| format!("program directory: {e}"))?;
            }
            Some(Member::File { bytes, mode }) => {
                fs::write(&path, bytes).map_err(|e| format!("program write: {e}"))?;
                fs::set_permissions(&path, fs::Permissions::from_mode(mode & 0o555))
                    .map_err(|e| format!("program mode: {e}"))?;
            }
            Some(Member::Link { target }) => {
                std::os::unix::fs::symlink(program_link_target(name, target)?, &path)
                    .map_err(|e| format!("program link: {e}"))?;
            }
        }
    }
    // Children precede parents when sealing the tree, including its root.
    for (name, member) in members.iter().rev() {
        if matches!(member, None | Some(Member::Directory)) {
            fs::set_permissions(root.join(name), fs::Permissions::from_mode(0o555))
                .map_err(|e| format!("program directory mode: {e}"))?;
        }
    }
    Ok(())
}

fn check_program_copy(root: &Path, members: &ProgramMembers<'_>) -> Result<()> {
    fn visit(
        root: &Path,
        name: &Path,
        members: &ProgramMembers<'_>,
        seen: &mut usize,
    ) -> Result<()> {
        let expected = members.get(name).ok_or("extra program member")?;
        let path = root.join(name);
        let metadata = fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
        let mode = metadata.permissions().mode() & 0o7777;
        match expected {
            None | Some(Member::Directory) => {
                if !metadata.is_dir() || mode != 0o555 {
                    return Err("program directory differs".into());
                }
                for entry in fs::read_dir(&path).map_err(|e| e.to_string())? {
                    let entry = entry.map_err(|e| e.to_string())?;
                    visit(root, &name.join(entry.file_name()), members, seen)?;
                }
            }
            Some(Member::File {
                bytes,
                mode: expected_mode,
            }) => {
                if !metadata.is_file() || mode != expected_mode & 0o555 {
                    return Err("program file kind or mode differs".into());
                }
                use std::os::unix::fs::OpenOptionsExt;
                let mut file = fs::OpenOptions::new()
                    .read(true)
                    .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                    .open(&path)
                    .map_err(|e| e.to_string())?;
                let mut actual = Vec::new();
                file.read_to_end(&mut actual).map_err(|e| e.to_string())?;
                if actual.as_slice() != bytes.as_slice() {
                    return Err("program file bytes differ".into());
                }
            }
            Some(Member::Link { target }) => {
                if !metadata.is_symlink()
                    || fs::read_link(&path).map_err(|e| e.to_string())?.as_os_str()
                        != program_link_target(name, target)?.as_os_str()
                {
                    return Err("program link differs".into());
                }
            }
        }
        *seen += 1;
        Ok(())
    }
    let mut seen = 0;
    visit(root, Path::new(""), members, &mut seen)?;
    if seen != members.len() {
        return Err("program member missing".into());
    }
    Ok(())
}

pub(crate) fn cleanup_program_copies(programs: &Path) -> Result<()> {
    let diagnostic = |path: &Path, error: &str| {
        crate::user_config::escape_line_breaks(&format!(
            "cannot remove the leftover program copy {}: {error}; the committed state is unchanged by program cleanup; make {} writable or remove it, and start again",
            path.display(),
            path.display()
        ))
    };
    let entries = fs::read_dir(programs).map_err(|e| diagnostic(programs, &e.to_string()))?;
    for entry in entries {
        let entry = entry.map_err(|e| diagnostic(programs, &e.to_string()))?;
        if entry
            .file_name()
            .to_str()
            .is_some_and(|name| name.starts_with(".stale-") || name.starts_with(".building-"))
        {
            remove_program_copy(&entry.path()).map_err(|e| diagnostic(&entry.path(), &e))?;
        }
    }
    Ok(())
}

fn remove_program_copy(path: &Path) -> Result<()> {
    let at_path = |error: std::io::Error| format!("{}: {error}", path.display());
    let metadata = fs::symlink_metadata(path).map_err(at_path)?;
    if metadata.is_dir() {
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).map_err(at_path)?;
        for entry in fs::read_dir(path).map_err(at_path)? {
            remove_program_copy(&entry.map_err(at_path)?.path())?;
        }
        fs::remove_dir(path).map_err(at_path)
    } else {
        if metadata.is_file() {
            fs::set_permissions(path, fs::Permissions::from_mode(0o600)).map_err(at_path)?;
        }
        // In particular, remove links themselves without inspecting their targets.
        fs::remove_file(path).map_err(at_path)
    }
}

fn safe_join(root: &Path, name: &str) -> Result<PathBuf> {
    let path = Path::new(name);
    if path.is_absolute()
        || path
            .components()
            .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
    {
        return Err("unsafe package file path".into());
    }
    Ok(root.join(path))
}

fn program_path(root: &Path, name: &str) -> Result<PathBuf> {
    if Path::new(name).is_absolute() {
        return Err("package program must be relative".into());
    }
    let path = root.join(name);
    // Preserve filesystem traversal through symlinks and parent components, while
    // requiring the final program to come from the installed package's own files.
    let resolved = path.canonicalize().map_err(|_| "package program missing")?;
    let root = root
        .canonicalize()
        .map_err(|_| "package directory missing")?;
    if !resolved.starts_with(root) || !resolved.is_file() {
        return Err("package program is outside installed files".into());
    }
    Ok(path)
}

struct RunEnvironments {
    object: BTreeMap<String, String>,
    #[cfg(test)]
    helper: BTreeMap<String, String>,
}

fn prepare_run_environments(
    shell: &Shell,
    subject: &str,
    inputs: &mut Value,
    inherited: impl Iterator<Item = (String, String)>,
    pass: &[String],
    mut identity: BTreeMap<String, String>,
    host_isolation: &str,
) -> Result<RunEnvironments> {
    if let Some(directories) = inputs
        .get_mut("loginDirectories")
        .and_then(Value::as_object_mut)
    {
        for directory in directories.values_mut() {
            let id = directory
                .as_str()
                .ok_or("login directory needs a Resource ID")?;
            *directory = json!(shell.state_directory(id)?.to_string_lossy());
        }
    }
    let isolation = &conduit_controller::run_variables()["isolationVariable"];
    identity.retain(|n, _| !n.eq_ignore_ascii_case(isolation));
    identity.insert(isolation.clone(), host_isolation.into());
    let mut helper = run_environment(inherited, pass, &Value::Null, &json!({}), &BTreeMap::new())?;
    for name in identity.keys() {
        helper.remove(name);
    }
    // INST-006/029: the helper receives neither directory, including inherited values.
    let state_variable = &conduit_controller::run_variables()["homeDirVariable"];
    helper.retain(|name, _| {
        !name.eq_ignore_ascii_case(isolation)
            && !name.eq_ignore_ascii_case(state_variable)
            && !inputs["loginDirectories"]
                .as_object()
                .is_some_and(|directories| {
                    directories
                        .keys()
                        .any(|bound| name.eq_ignore_ascii_case(bound))
                })
    });
    identity.insert(
        state_variable.clone(),
        shell.state_directory(subject)?.to_string_lossy().into(),
    );
    let object = run_environment(
        helper.clone().into_iter(),
        pass,
        &inputs["item"],
        inputs,
        &identity,
    )?;
    Ok(RunEnvironments {
        object,
        #[cfg(test)]
        helper,
    })
}

fn run_environment(
    inherited: impl Iterator<Item = (String, String)>,
    pass: &[String],
    item: &Value,
    inputs: &Value,
    identity: &BTreeMap<String, String>,
) -> Result<BTreeMap<String, String>> {
    let mut env = inherited
        .filter(|(k, v)| {
            (["HOME", "LOGNAME", "PATH", "SHELL", "TERM", "USER"].contains(&k.as_str())
                || pass.contains(k))
                && !v.starts_with("()")
        })
        .collect::<BTreeMap<_, _>>();
    for declaration in item["package"]["environmentVariables"]
        .as_array()
        .into_iter()
        .flatten()
    {
        let name = string(declaration, "name")?;
        if identity.keys().any(|key| name.eq_ignore_ascii_case(key)) {
            continue;
        }
        let supplied = inputs["secrets"]["environment"]
            .get(name)
            .or_else(|| inputs["loginDirectories"].get(name))
            .or_else(|| inputs["environment"].get(name));
        if let Some(value) = package_input(declaration, supplied)? {
            env.insert(name.into(), value);
        }
    }
    for values in [
        &inputs["environment"],
        &inputs["loginDirectories"],
        &inputs["secrets"]["environment"],
    ] {
        for (name, value) in values.as_object().into_iter().flatten() {
            env.insert(
                name.clone(),
                value
                    .as_str()
                    .ok_or("run environment must be strings")?
                    .into(),
            );
        }
    }
    env.retain(|n, _| {
        !n.eq_ignore_ascii_case(&conduit_controller::run_variables()["isolationVariable"])
    });
    env.extend(identity.clone());
    Ok(env)
}

// server.json InputWithVariables: substitute declared identifiers once, leaving
// unresolved braces intact. Supplied bindings are whole values, not variable bindings.
fn package_input(input: &Value, supplied: Option<&Value>) -> Result<Option<String>> {
    let value = supplied
        .or_else(|| input.get("value"))
        .or_else(|| input.get("default"));
    let Some(value) = value else {
        if input["isRequired"] == true {
            return Err("required package input missing".into());
        }
        return Ok(None);
    };
    let value = value.as_str().ok_or("package input must be string")?;
    if supplied.is_some() {
        return Ok(Some(value.into()));
    }
    let mut resolved = String::new();
    for part in value.split_inclusive('}') {
        if let Some(body) = part.strip_suffix('}')
            && let Some((prefix, name)) = body.rsplit_once('{')
            && let Some(variable) = input["variables"].get(name)
            && let Some(replacement) = package_input(variable, None)?
        {
            resolved.push_str(prefix);
            resolved.push_str(&replacement);
        } else {
            resolved.push_str(part);
        }
    }
    Ok(Some(resolved))
}

fn package_arguments(item: &Value, inputs: &Value) -> Result<Vec<String>> {
    let mut bound = inputs["packageArguments"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    bound.extend(
        inputs["secrets"]["packageArguments"]
            .as_object()
            .cloned()
            .unwrap_or_default(),
    );
    let mut args = Vec::new();
    for argument in item["package"]["packageArguments"]
        .as_array()
        .into_iter()
        .flatten()
    {
        let positional = argument["type"] == "positional";
        let key = if positional {
            argument["valueHint"].as_str()
        } else {
            Some(string(argument, "name")?)
        };
        if let Some(value) = package_input(argument, key.and_then(|key| bound.get(key)))? {
            if !positional {
                args.push(key.unwrap().into());
            }
            args.push(value);
        }
    }
    Ok(args)
}

// rmcp adds progress/client metadata to requests. An extension restores the core's exact
// supplied method/params at the byte boundary; SDK bookkeeping must never reach plain MCP.
#[derive(Clone)]
struct ExactCall(
    crate::client_api::Guarded,
    Weak<Inner>,
    Uuid,
    Weak<ProcessGroup>,
    bool,
    Option<Claim>,
);
struct Wire<R = ChildStdout, W = ChildStdin> {
    reader: tokio::io::Lines<BufReader<R>>,
    writer: Arc<AsyncMutex<Option<W>>>,
    responses: Responses,
}
impl<R, W> Transport<RoleClient> for Wire<R, W>
where
    R: tokio::io::AsyncRead + Unpin + Send + 'static,
    W: tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    type Error = std::io::Error;
    fn send(
        &mut self,
        item: TxJsonRpcMessage<RoleClient>,
    ) -> impl Future<Output = std::io::Result<()>> + Send + 'static {
        let writer = self.writer.clone();
        let mut check = None;
        let mut value = serde_json::to_value(&item).expect("MCP serialization");
        if let JsonRpcMessage::Request(request) = &item
            && let Some(original) = request.request.extensions().get::<ExactCall>()
        {
            check = Some((
                original.1.clone(),
                original.2,
                original.3.clone(),
                original.4,
                original.5.clone(),
            ));
            self.responses
                .lock()
                .unwrap()
                .insert(request.id.clone(), Value::Null);
            value["method"] = original.0["method"].clone();
            if let Some(params) = original.0.get("params") {
                value["params"] = params.clone();
            } else {
                value.as_object_mut().unwrap().remove("params");
            }
        }
        let value = crate::client_api::Guarded(value);
        async move {
            let mut bytes =
                p256::elliptic_curve::zeroize::Zeroizing::new(serde_json::to_vec(&*value)?);
            bytes.push(b'\n');
            #[cfg(test)]
            let owner = check.as_ref().and_then(|v| v.0.upgrade());
            #[cfg(test)]
            let fault = |site: &str| -> std::io::Result<()> {
                if owner.as_ref().is_some_and(|owner| owner.trip(site)) {
                    Err(std::io::ErrorKind::BrokenPipe.into())
                } else {
                    Ok(())
                }
            };
            #[cfg(test)]
            fault("wire-lock")?;
            let mut writer = writer.lock().await;
            #[cfg(test)]
            fault("wire-check")?;
            #[cfg(test)]
            if owner
                .as_ref()
                .is_some_and(|owner| owner.trip("writer-timeout"))
            {
                // Release the delayed writer only after the timeout fenced
                // it, independent of how long either task took to run.
                let Some((_, _, _, _, Some(Claim::Dispatch(gate)))) = &check else {
                    panic!("expected worker gate");
                };
                while gate.outcome.lock().unwrap().is_none() {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            }
            let writer = writer.as_mut().ok_or(std::io::ErrorKind::BrokenPipe)?;
            if let Some((weak, id, group, cleanup, claim)) = check
                && (!weak.upgrade().is_some_and(|owner| {
                    (cleanup || owner.check(false).is_some())
                        && owner.runs.lock().unwrap().values().any(|run| {
                            run.instance.id == id
                                && group.ptr_eq(&Arc::downgrade(&run.group))
                                && !run.group.stopped.load(Ordering::SeqCst)
                        })
                        && !claim.is_some_and(|check| check.denied(&owner))
                }))
            {
                return Err(std::io::ErrorKind::PermissionDenied.into());
            }
            #[cfg(test)]
            if fault("partial").is_err() {
                writer.write_all(&bytes[..1]).await?;
                return Err(std::io::ErrorKind::BrokenPipe.into());
            }
            writer.write_all(&bytes).await?;
            #[cfg(test)]
            fault("flush")?;
            writer.flush().await
        }
    }
    async fn receive(&mut self) -> Option<RxJsonRpcMessage<RoleClient>> {
        loop {
            let line = self.reader.next_line().await.ok()??;
            let Ok(value) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            let Ok(message) = serde_json::from_value(value.clone()) else {
                continue;
            };
            // Keep the original fields of the first reply rmcp can route. A later
            // duplicate must not replace the reply that completes the request.
            let id = match &message {
                JsonRpcMessage::Response(reply) => Some(&reply.id),
                JsonRpcMessage::Error(error) => error.id.as_ref(),
                _ => None,
            };
            if let Some(id) = id
                && let Some(slot) = self.responses.lock().unwrap().get_mut(id)
                && slot.is_null()
            {
                *slot = value;
            }
            return Some(message);
        }
    }
    async fn close(&mut self) -> std::io::Result<()> {
        self.writer.lock().await.take();
        Ok(())
    }
}

async fn notify_cancel(peer: &Peer<RoleClient>, id: RequestId, reason: Option<&str>) -> Result<()> {
    let mut params = json!({"requestId":id});
    if let Some(reason) = reason {
        params["reason"] = json!(reason);
    }
    let notification =
        serde_json::from_value(json!({"method":"notifications/cancelled","params":params}))
            .map_err(|_| "cancellation encoding failed")?;
    peer.send_notification(notification)
        .await
        .map_err(|_| "cancellation send failed".into())
}
// Fence delayed writes on future cancellation as well as ordinary return.
// Discovery and the following worker call share a key. Disarm the discovery
// owner before driving its successor so it cannot undo the new owner.
struct DispatchGate {
    // None until claimed or revoked. A timeout cannot observe a claim
    // halfway through the writer's durable decision.
    outcome: Mutex<Option<bool>>,
    key: Attempt,
    shell: Option<Weak<Shell>>,
}

impl DispatchGate {
    fn claim(&self) -> bool {
        let mut outcome = self.outcome.lock().unwrap();
        if outcome.is_some() {
            return false;
        }
        // This is the last check under the wire lock. From here write_all
        // may leave a prefix even on error. Stop and delivery share a writer.
        let sent = self.shell.as_ref().is_none_or(|s| {
            s.upgrade()
                .is_some_and(|shell| shell.confirm_sent(&self.key).unwrap_or(false))
        });
        *outcome = Some(sent);
        sent
    }

    fn close(&self) -> bool {
        *self.outcome.lock().unwrap().get_or_insert(false)
    }
}

struct PendingDispatch {
    gate: Option<Arc<DispatchGate>>,
    permit: Option<crate::Permit>,
}

impl PendingDispatch {
    fn new(
        shell: &Arc<Shell>,
        key: &Attempt,
        permit: &mut Option<crate::Permit>,
    ) -> Result<Option<Self>> {
        #[cfg(test)]
        shell.stop_at("stop-before-acquire");
        let mut writer = shell.writer.lock().map_err(|_| "writer lock poisoned")?;
        if permit.as_ref().is_some_and(|p| !p.active()) {
            // The controller won between dequeue and acquisition. Its
            // recorded answer is authoritative, including OPS-037.
            return Ok(None);
        }
        let reserved = writer.reservations.contains_key(key);
        if reserved {
            // The wire claim still competes with stop under this writer.
            writer
                .reservations
                .bind_runner(shell, key, permit.as_mut())?;
        } else {
            // Ordinary dispatches have no later assignment claim. Acquire
            // only a live call. A completed invocation is not a stop.
            let state = shell.committed_state(&writer)?;
            let Some(v) = state
                .invocations
                .iter()
                .find(|v| v["id"] == key.0 && v["attempt"] == key.1 && v["state"] == "in-progress")
            else {
                return Err(if state.stop.is_some() {
                    "OPS-037: dispatch ended before the machine role acquired the call"
                } else {
                    "OPS-013: no live attempt for this dispatch. An ended attempt cannot be sent again."
                }.into());
            };
            if v.get("assignmentRevision").is_some() || v.get("guard_wait").is_some() {
                return Err(
                    "CON-041: a held or already acquired call has no dispatch permit".into(),
                );
            }
        }
        Ok(Some(Self {
            permit: permit.take(),
            gate: Some(Arc::new(DispatchGate {
                key: key.clone(),
                outcome: Mutex::default(),
                shell: reserved.then(|| Arc::downgrade(shell)),
            })),
        }))
    }

    fn gate(&self) -> &Arc<DispatchGate> {
        self.gate.as_ref().unwrap()
    }

    fn delivered(mut self) {
        self.gate.take();
    }
}

impl Drop for PendingDispatch {
    fn drop(&mut self) {
        if let Some(gate) = self.gate.take() {
            if gate.close() {
                return;
            }
            if let Some(shell) = gate.shell.as_ref().and_then(Weak::upgrade)
                && let Err(error) = shell.abandon(&gate.key)
            {
                eprintln!("REC-007: failed to settle an abandoned dispatch: {error}");
            }
        }
    }
}

// Winning the writer claim permits a partial write. Only losing it proves
// no send, including after a timeout or replacement of the selected run.
fn dispatch_completion(valid: bool, sent: bool, current: bool, result: Value) -> Value {
    if !valid {
        json!({"kind":"lease-expired","sent":sent})
    } else if !sent {
        json!({"kind":"not-sent"})
    } else if current {
        result
    } else {
        json!({"kind":"missing"})
    }
}

#[test]
fn assignment_writer_claim_fences_unsent_calls() {
    let gate = || DispatchGate {
        key: ("attempt".into(), 1),
        shell: None,
        outcome: Mutex::default(),
    };
    let timed_out = gate();
    assert!(!timed_out.close());
    assert!(!timed_out.claim(), "late write after proof of no send");
    let claimed = gate();
    assert!(claimed.claim());
    assert!(!claimed.claim(), "duplicate write");
    assert!(claimed.close());
    assert!(claimed.close(), "the claim survives duplicate completion");
    for current in [true, false] {
        let missing = json!({"kind":"missing"});
        assert_eq!(
            dispatch_completion(true, false, current, missing.clone())["kind"],
            "not-sent"
        );
        assert_eq!(
            dispatch_completion(true, true, current, missing.clone()),
            missing
        );
        for sent in [true, false] {
            assert_eq!(
                dispatch_completion(false, sent, current, missing.clone()),
                json!({"kind":"lease-expired","sent":sent})
            );
        }
    }
}

impl Inner {
    #[cfg(test)]
    fn trip(&self, site: &str) -> bool {
        self.shell.upgrade().is_some_and(|s| s.trip(site))
    }

    async fn cancel_deadline(
        &self,
        peer: &Peer<RoleClient>,
        id: RequestId,
        reason: &str,
    ) -> Result<()> {
        #[cfg(test)]
        if self.trip("deadline-cancel") {
            return Err("injected cancellation failure".into());
        }
        notify_cancel(peer, id, Some(reason)).await
    }

    fn dispatch_later(
        self: &Arc<Self>,
        intent: &Value,
        refresh: bool,
        permit: &mut Option<crate::Permit>,
    ) -> Result<Execution> {
        // Until PendingDispatch takes the permit the queue owns every
        // preparation failure, including an error before a task exists.
        #[cfg(test)]
        if self.trip("prepare") {
            return Err("injected machine preparation failure".into());
        }
        #[cfg(test)]
        if self.trip("epoch") {
            return Ok(Execution::Complete(json!({"kind":"epoch-refused"})));
        }
        #[cfg(test)]
        if self.trip("lease") {
            return Ok(Execution::Complete(json!({"kind":"lease-expired"})));
        }
        if !self.admit(intent)? {
            return Ok(Execution::Complete(json!({"kind":"epoch-refused"})));
        }
        let Some(generation) = self.check(false) else {
            return Ok(Execution::Complete(json!({"kind":"lease-expired"})));
        };
        let key = attempt(intent)?;
        let target = string(intent, "target")?;
        let shell = self.shell.upgrade().ok_or("shell stopped")?;
        #[cfg(test)]
        shell.checkpoint("state")?;
        let state = shell.state()?;
        if state.objects.iter().any(|o| {
            o["id"] == target
                && o["resolved_implementations"]
                    .get(format!("{}#get-secret.v1", shell.context.core_package))
                    .is_some()
        }) {
            if refresh
                || !conduit_controller::requests::store_instruction(&state, intent, &shell.context)
            {
                return Ok(Execution::Missing);
            }
            return self.store_later(key, intent.clone(), generation);
        }
        drop(state);
        #[cfg(test)]
        shell.checkpoint("provider")?;
        if let Some(execution) =
            machine_provider::dispatch(self, intent, generation, &key, refresh)?
        {
            return Ok(execution);
        }
        if intent["call"]["method"] == "server/discover" {
            return self.discover_later(
                key,
                target.to_owned(),
                intent["call"].clone(),
                generation,
                permit,
            );
        }
        let pinned = self.discovered_dispatches.lock().unwrap().remove(&key);
        let run = pinned.or_else(|| self.runs.lock().unwrap().get(target).cloned());
        let Some(run) = run else {
            return Ok(Execution::Complete(json!({"kind":"not-sent"})));
        };
        let shell = self.shell.upgrade().ok_or("shell stopped")?;
        let timeout = shell.config.call_timeout;
        let extension = format!("{}implementation-interface", shell.context.meta_prefix);
        let mut guarded = crate::client_api::Guarded(intent["call"].clone());
        let this = self.clone();
        let Some(pending) = PendingDispatch::new(&shell, &key, permit)? else {
            return Ok(Execution::Deferred);
        };
        self.handle.spawn(async move {
            // OPS-012. The writer and the end of the attempt compete for this
            // claim. Once the writer wins, a partial write cannot exclude effects.
            #[cfg(test)]
            if this.trip("drop-task") { return; }
            let claim = pending.gate();
            let completion = tokio::time::timeout(timeout, async {
                #[cfg(test)]
                if this.trip("generation"){ return Ok(json!({"kind":"lease-expired"})); }
                #[cfg(test)]
                if this.trip("capability"){return Err("injected discovery mismatch".into());}
                if this.check(false) != Some(generation) {
                    return Ok(json!({"kind":"lease-expired"}));
                }
                let call = &mut guarded.0;
                const CAPABILITIES: &str = "io.modelcontextprotocol/clientCapabilities";
                let keyed = call["params"]["_meta"][CAPABILITIES]["extensions"][&extension]
                    ["revision"] == "v0";
                if keyed
                    && !run.discovery.get().is_some_and(|answer| {
                        answer["result"]["capabilities"]["extensions"][&extension]["revision"]
                            == "v0"
                    })
                {
                    // A new run may have replaced the session whose result the core read.
                    return Err("run has no matching discovery result".into());
                }
                #[cfg(test)]
                let refresh = refresh || this.trip("refresh");
                if refresh {
                    let refreshed = this
                        .call(&run, &key, json!({"method":"tools/list","params":{}}))
                        .await?;
                    if refreshed["kind"] != "result" {
                        return Err("tool refresh failed".into());
                    }
                }
                this.call_notifying_dispatch(
                    &run,
                    &key,
                    call.take(),
                    None,
                    false,
                    Some(Claim::Dispatch(claim.clone())),
                )
                .await
            })
            .await;
            let sent = claim.close();
            let request = this.requests.lock().unwrap().remove(&key);
            if let Some((peer, id)) = request {
                run.responses.lock().unwrap().remove(&id);
                if completion.is_err() {
                    let unsent = match tokio::time::timeout(
                        DEADLINE_CANCEL_TIMEOUT,
                        this.cancel_deadline(&peer, id, "call deadline exceeded"),
                    )
                    .await
                    {
                        Ok(Ok(())) => None,
                        Ok(Err(_)) => Some(format!(
                            "the call of invocation {} passed its deadline and its cancellation could not be sent",
                            key.0
                        )),
                        Err(_) => Some(format!(
                            "the call of invocation {} passed its deadline and its cancellation was not seen sent within 5 seconds",
                            key.0
                        )),
                    };
                    if let Some(line) = unsent {
                        this.errors.lock().unwrap().push(line);
                    }
                }
            }
            let completion = completion
                .ok()
                .and_then(std::result::Result::ok)
                .unwrap_or_else(|| json!({"kind":"missing"}));
            let executor = this
                .completion_executor
                .lock()
                .unwrap()
                .as_ref()
                .and_then(Weak::upgrade);
            let Some(shell) = this.shell.upgrade() else {
                return;
            };
            let valid = this.check(false) == Some(generation);
            #[cfg(test)]
            let valid=valid && !this.trip("late-lease");
            let committed = {
                let runs = this.runs.lock().unwrap();
                let current=runs.owns(&run);
                #[cfg(test)]
                let current=current && !this.trip("late-replacement");
                let completion = dispatch_completion(valid, sent, current, completion);
                shell.commit_if_live(
                    json!({"kind":"complete","invocation":key.0,
                            "attempt":key.1,"completion":completion}),
                    true,
                    if sent { None } else { pending.permit.as_ref() },
                )
            };
            if let Err(e) = committed.and_then(|next| {
                pending.delivered();
                let Some(next) = next else { return Ok(()) };
                shell.drive_committed(
                    next.intents,
                    next.notifications,
                    next.guard_asks,
                    next.fault_endings.is_some(),
                    executor.as_deref().unwrap_or(&this),
                )
            }) {
                this.errors.lock().unwrap().push(e);
            }
        });
        Ok(Execution::Deferred)
    }
    async fn read_discovery(&self, run: &Run, key: &Attempt, call: &Value) -> Result<Value> {
        run.discovery
            .get_or_try_init(|| async {
                #[cfg(test)]
                if self.trip("discovery-init") {
                    return Err("injected discovery failure".into());
                }
                let answer = self.call(run, key, call.clone()).await?;
                if answer["kind"] != "result" {
                    return Err("implementation discovery did not return a result".into());
                }
                Ok(answer)
            })
            .await
            .cloned()
    }

    fn discover_later(
        self: &Arc<Self>,
        key: Attempt,
        target: String,
        call: Value,
        generation: u64,
        permit: &mut Option<crate::Permit>,
    ) -> Result<Execution> {
        let shell = self.shell.upgrade().ok_or("shell stopped")?;
        let timeout = shell.config.call_timeout;
        let Some(pending) = PendingDispatch::new(&shell, &key, permit)? else {
            return Ok(Execution::Deferred);
        };
        let this = self.clone();
        self.handle.spawn(async move {
            let deadline = tokio::time::Instant::now() + timeout;
            let executor = this
                .completion_executor
                .lock()
                .unwrap()
                .as_ref()
                .and_then(Weak::upgrade);
            #[cfg(test)]
            if this.trip("drop-discovery") {
                return;
            }
            let result = async {
                loop {
                    let run = if this.check(false) == Some(generation) {
                        this.runs.lock().unwrap().get(&target).cloned()
                    } else {
                        None
                    };
                    let mut completion = json!({"kind":"missing"});
                    if let Some(run) = &run {
                        let reply = tokio::time::timeout_at(
                            deadline,
                            this.read_discovery(run, &key, &call),
                        )
                        .await;
                        let request = this.requests.lock().unwrap().remove(&key);
                        if let Some((peer, id)) = request {
                            run.responses.lock().unwrap().remove(&id);
                            if reply.is_err() {
                                let _ = tokio::time::timeout(
                                    DEADLINE_CANCEL_TIMEOUT,
                                    this.cancel_deadline(&peer, id, "discovery deadline exceeded"),
                                )
                                .await;
                            }
                        }
                        if let Ok(Ok(answer)) = reply {
                            completion = answer;
                        }
                    }
                    let shell = this.shell.upgrade().ok_or("shell stopped")?;
                    let valid = this.check(false) == Some(generation);
                    let committed = {
                        // Prevent replacement between checking the session and recording dispatch.
                        // Drive the committed intents after unlocking, with the chosen session pinned.
                        let runs = this.runs.lock().unwrap();
                        let current = runs.get(&target);
                        let same = match (run.as_ref(), current) {
                            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                            (None, None) => true,
                            _ => false,
                        };
                        #[cfg(test)]
                        if this.trip("discovery-retry") {
                            continue;
                        }
                        #[cfg(test)]
                        let valid = valid && !this.trip("discovery-lease");
                        #[cfg(test)]
                        let same = same && !this.trip("discovery-replaced");
                        if valid && !same && tokio::time::Instant::now() < deadline {
                            continue;
                        }
                        if !valid {
                            completion = json!({"kind":"lease-expired"});
                        } else if !same {
                            completion = json!({"kind":"missing"});
                        }
                        let Some(committed) = shell.commit_if_live(
                            json!({"kind":"complete","invocation":key.0,
                            "attempt":key.1,"completion":completion}),
                            false,
                            pending.permit.as_ref(),
                        )?
                        else {
                            pending.delivered();
                            return Ok(());
                        };
                        if let Some(run) = run
                            && committed.intents.iter().any(|intent| {
                                intent.descriptor["kind"] == "dispatch"
                                    && intent.descriptor["call"]["method"] == "tools/call"
                                    && intent.descriptor["invocation"] == key.0
                                    && intent.descriptor["attempt"] == key.1
                            })
                        {
                            this.discovered_dispatches
                                .lock()
                                .unwrap()
                                .insert(key.clone(), run);
                        }
                        committed
                    };
                    pending.delivered();
                    let result = shell.drive_committed(
                        committed.intents,
                        committed.notifications,
                        committed.guard_asks,
                        committed.fault_endings.is_some(),
                        executor.as_deref().unwrap_or(&this),
                    );
                    this.discovered_dispatches.lock().unwrap().remove(&key);
                    return result;
                }
            }
            .await;
            if let Err(error) = result {
                this.errors.lock().unwrap().push(error);
            }
        });
        Ok(Execution::Deferred)
    }
    async fn call(&self, run: &Run, key: &Attempt, call: Value) -> Result<Value> {
        self.call_notifying_dispatch(run, key, call, None, false, None)
            .await
    }
    async fn call_notifying_dispatch(
        &self,
        run: &Run,
        key: &Attempt,
        call: Value,
        sent: Option<std::sync::mpsc::Sender<()>>,
        cleanup: bool,
        claim: Option<Claim>,
    ) -> Result<Value> {
        let mut call = crate::client_api::Guarded(call);
        let leased = cleanup || self.check(false).is_some();
        #[cfg(test)]
        let leased = leased && !self.trip("call-lease");
        if !leased {
            return Err("ACC-001: machine role lease expired".into());
        }
        let current = self.runs.lock().unwrap().owns(run);
        #[cfg(test)]
        let current = current && !self.trip("replacement");
        if !current {
            return Err(format!(
                "{} no longer owns the session (INST-012)",
                run.instance.label()
            ));
        }
        let closed = run.group.stopped.load(Ordering::SeqCst) || run.transport_closed();
        #[cfg(test)]
        let closed = closed || self.trip("transport");
        if closed {
            self.note_provider_end(run, ProviderEndCause::TransportFailure);
            return Err("run stopped".into());
        }
        let cancelled = self.cancelled_attempts.lock().unwrap().contains(key);
        #[cfg(test)]
        let cancelled = cancelled || self.trip("cancelled");
        if cancelled {
            return Err("attempt cancelled".into());
        }
        // Replacing the guarded call drops the original through its wipe.
        #[cfg(test)]
        if self.trip("encoding") {
            call = crate::client_api::Guarded(Value::Null);
        }
        // Only ExactCall needs the actual argument. Keep the SDK's bookkeeping
        // copy free of it, including on cancellation or serialization failure.
        let value = call
            .0
            .pointer_mut("/params/arguments/value")
            .map(Value::take);
        let envelope = call.0.clone();
        if let Some(value) = value {
            call.0["params"]["arguments"]["value"] = value;
        }
        let mut request: ClientRequest =
            serde_json::from_value(envelope).map_err(|_| "invalid intent call")?;
        let veto = match &claim {
            Some(Claim::Start { veto, .. }) => Some(veto.clone()),
            _ => None,
        };
        let withheld = || {
            veto.as_ref()
                .is_some_and(|flag| flag.load(Ordering::SeqCst))
        };
        #[cfg(test)]
        let cancel_at_writer = match &claim {
            Some(Claim::Dispatch(gate)) if self.trip("cancel-notice") => Some(gate.clone()),
            _ => None,
        };
        request.extensions_mut().insert(ExactCall(
            call,
            self.owner.clone(),
            run.instance.id,
            Arc::downgrade(&run.group),
            cleanup,
            claim,
        ));
        let peer = run.service.peer().clone();
        #[cfg(test)]
        if self.trip("enqueue") {
            return Err("injected request queue failure".into());
        }
        let handle = peer
            .send_cancellable_request(request, PeerRequestOptions::no_options())
            .await
            .map_err(|error| {
                if !withheld() {
                    self.cleanup_transport_failure(run, &error);
                }
                "run missing"
            })?;
        if let Some(sent) = sent {
            let _ = sent.send(());
        }
        let id = handle.id.clone();
        self.requests
            .lock()
            .unwrap()
            .insert(key.clone(), (peer.clone(), id.clone()));
        if self.cancelled_attempts.lock().unwrap().contains(key) {
            notify_cancel(&peer, id.clone(), None).await?;
        }
        #[cfg(test)]
        if let Some(gate) = cancel_at_writer {
            // An enqueued request may still be behind the send lock.
            while gate.outcome.lock().unwrap().is_none() {
                tokio::task::yield_now().await;
            }
            notify_cancel(&peer, id.clone(), None).await?;
            return Err("cancelled at writer".into());
        }
        let response = handle.await_response().await;
        self.requests.lock().unwrap().remove(key);
        let raw = run.responses.lock().unwrap().remove(&id);
        match (response, raw) {
            (Ok(_), Some(raw)) if raw.get("result").is_some() => {
                return Ok(json!({"kind":"result","result":raw["result"]}));
            }
            (Err(rmcp::service::ServiceError::McpError(_)), Some(raw))
                if raw.get("error").is_some() =>
            {
                let mut completion = json!({"kind":"protocol-error","code":raw["error"]["code"]});
                if let Some(data) = raw["error"].get("data") {
                    completion["data"] = data.clone();
                }
                return Ok(completion);
            }
            (Err(error), _) if !withheld() => self.cleanup_transport_failure(run, &error),
            _ => {}
        }
        Err("run missing or malformed reply".into())
    }

    fn cleanup_transport_failure(&self, run: &Run, error: &rmcp::service::ServiceError) {
        if matches!(
            error,
            rmcp::service::ServiceError::TransportClosed
                | rmcp::service::ServiceError::TransportSend(_)
        ) {
            self.note_provider_end(run, ProviderEndCause::TransportFailure);
            run.group.stop();
        }
    }
}

#[cfg(test)]
pub(crate) use provider::test_run_outcome;

mod provider {
    //! Provider operations share discovery, metadata, timeout and result interpretation.
    use super::*;

    use crate::identity::Pin;

    const PROOF_FAILURE: &str = "certificate did not prove the Instance (IFC-060, IFC-017)";
    const UNREACHABLE: &str =
        "the gate at the reported address could not be reached over TLS (IFC-017)";
    const NO_URL: &str = "running provider run has no URL to prove the Instance (IFC-060)";
    const NO_BINDING: &str = "no gate certificate is bound to the running Instance (IFC-060)";

    // Only fixed diagnostics may cross from bridge setup to the provider log.
    type BridgeResult = std::result::Result<BridgeStart, &'static str>;

    // Initialization can be cancelled by runtime shutdown as well as return normally.
    pub(super) struct BridgeDirectory(pub(super) PathBuf);
    impl BridgeDirectory {
        fn proof(&self) -> Option<Pin> {
            let bytes =
                crate::store::private_read(&self.0.join(crate::http_bridge::PROOF_MARKER)).ok()?;
            Pin::parse(std::str::from_utf8(&bytes).ok()?)
        }
    }
    impl Drop for BridgeDirectory {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    struct BridgeProcess {
        url: String,
        directory: BridgeDirectory,
        child: Child,
        group: Arc<ProcessGroup>,
        timeout: std::time::Duration,
    }

    impl BridgeProcess {
        async fn proof(&mut self, probe: bool) -> Option<Pin> {
            let ready = tokio::time::timeout(self.timeout, async {
                if probe {
                    bridge_exit_status(&self.group).await == Some(0)
                } else if let Some(stdout) = &mut self.child.stdout {
                    matches!(stdout.read_u8().await, Ok(b'\n'))
                } else {
                    false
                }
            })
            .await
            .ok()?;
            if ready { self.directory.proof() } else { None }
        }
    }

    impl Instances {
        // A child waiting for initialize cannot send HTTP. Check its selection
        // and invalidate a replaced route in one critical section.
        fn select_gate(
            &mut self,
            start: &Arc<Start>,
            known: &Instance,
            candidate: Option<&Pin>,
            selected: Pin,
            url: &str,
        ) -> Option<(Instance, bool)> {
            if !self.current_start(start) {
                return None;
            }
            let owned = self.providers.get_mut(&start.candidate.object)?;
            if owned.provider != start.stop.get()?.0
                || owned.instance.id != known.id
                || owned.instance.pin != known.pin
            {
                return None;
            }
            if candidate == Some(&selected) {
                owned.instance = start.candidate.clone();
                owned.instance.pin = Some(selected);
            } else if known.pin.as_ref() != Some(&selected) {
                return None;
            }
            owned.url = Some(url.into());
            let reuse = start
                .prior
                .as_ref()
                .is_some_and(|run| run.serves(&owned.instance, url));
            if !reuse && let Some(old) = &start.prior {
                old.group.stop();
            }
            Some((owned.instance.clone(), reuse))
        }
    }

    #[derive(Debug, PartialEq)]
    enum ProviderReply {
        PlacementLost,
        NotSent,
        DiscoveryUnavailable,
        Nothing { extension: bool },
        Succeeded(Value),
        Failed,
        Unknown,
        NoResult,
    }

    impl ProviderReply {
        // A valid -32021 is proof the operation performed nothing (IFC-008, OPS-007).
        // Use the same classification for lease loss, setup, retirement and cleanup.
        fn outcome(&self) -> &'static str {
            match self {
                Self::Succeeded(_) => "succeeded",
                Self::Failed | Self::Nothing { .. } => "failed",
                _ => "unknown",
            }
        }

        fn call(&self) -> Value {
            let mut call = json!({"outcome":self.outcome()});
            if matches!(self, Self::Nothing { extension: true }) {
                call["extensionRejected"] = json!(true);
            }
            call
        }
    }

    #[cfg(test)]
    pub(crate) fn test_run_outcome(completion: Value) -> &'static str {
        provider_result(completion, "test/", &json!({}), || {}).outcome()
    }

    #[derive(PartialEq, Eq)]
    enum BridgeStart {
        Reached,
        Unproved,
        Uninitialized,
    }
    impl BridgeStart {
        fn unavailable(self, operation: &str) -> Option<Value> {
            let kind = match self {
                Self::Reached => return None,
                Self::Unproved => "provider-run-unproved",
                Self::Uninitialized => "provider-bridge-uninitialized",
            };
            Some(json!({"kind":kind,"operation":operation}))
        }
    }

    async fn bridge_exit_status(group: &ProcessGroup) -> Option<i32> {
        use tokio::io::AsyncReadExt;
        // A proof-only bridge reports readiness through this same one-shot pipe.
        if let Some(code) = group.reported.get() {
            return Some(*code);
        }
        let socket = group.lifetime.lock().unwrap().as_ref()?.try_clone().ok()?;
        socket.set_nonblocking(true).ok()?;
        let code = tokio::net::UnixStream::from_std(socket)
            .ok()?
            .read_i32()
            .await
            .ok()?;
        let _ = group.reported.set(code);
        Some(code)
    }

    async fn bridge_refused(group: &ProcessGroup) -> bool {
        matches!(
            tokio::time::timeout(Duration::from_secs(1), bridge_exit_status(group)).await,
            Ok(Some(crate::http_bridge::PROOF_REFUSED))
        )
    }
    pub(super) fn capability_performed_nothing(data: &Value) -> bool {
        let Some(caps) = data["requiredCapabilities"].as_object() else {
            return false;
        };
        if caps.is_empty() || !caps.values().all(Value::is_object) {
            return false;
        }
        if let Some(extensions) = caps.get("extensions").and_then(Value::as_object)
            && (!extensions.values().all(Value::is_object)
                || extensions.is_empty() && caps.len() == 1)
        {
            return false;
        }
        true
    }
    fn provider_output_schema(
        operation: &Value,
        publish: impl FnOnce(&Value) -> Option<Value>,
    ) -> Value {
        match operation["spec"].get("outputSchema") {
            Some(schema) => publish(schema).unwrap_or(Value::Bool(false)),
            // stop.v1 declares no outputs (IFC-033). provider_result normalizes an
            // absent structuredContent to the empty object. Accept only that shape.
            None if operation["metadata"]["name"] == "stop.v1" && operation["spec"].is_object() => {
                json!({"type":"object","maxProperties":0})
            }
            None => Value::Bool(false),
        }
    }

    // Use the MCP union for every block. Serde also reads a tagged block or a struct from a
    // positional array, null as an absent optional member and a one-key object as an enum
    // value, so check those wire shapes directly. tests/provider_calls/blocks.rs generates
    // the malformed shapes from the MCP schema's members, for both readers.
    fn valid_block(block: &Value) -> bool {
        if !block.is_object() {
            return false;
        }
        let Ok(content) = rmcp::model::ContentBlock::deserialize(block) else {
            return false;
        };
        if !block.get("_meta").is_none_or(Value::is_object)
            || !block.get("annotations").is_none_or(|a| {
                a.is_object()
                    && a.get("audience").is_none_or(|roles| {
                        roles
                            .as_array()
                            .is_some_and(|roles| roles.iter().all(Value::is_string))
                    })
                    && a.get("lastModified").is_none_or(Value::is_string)
                    && a.get("priority")
                        .is_none_or(|p| p.as_f64().is_some_and(|p| (0.0..=1.0).contains(&p)))
            })
        {
            return false;
        }
        match content {
            rmcp::model::ContentBlock::Resource(_) => {
                let resource = &block["resource"];
                resource.is_object()
                    && resource.get("_meta").is_none_or(Value::is_object)
                    && resource.get("mimeType").is_none_or(Value::is_string)
                    && resource.get("text").is_none_or(Value::is_string)
                    && resource.get("blob").is_none_or(Value::is_string)
            }
            rmcp::model::ContentBlock::ResourceLink(_) => {
                ["title", "description", "mimeType", "size", "icons"]
                    .iter()
                    .all(|field| !block.get(field).is_some_and(Value::is_null))
                    && block["icons"].as_array().is_none_or(|icons| {
                        icons.iter().all(|icon| {
                            icon.is_object()
                                && ["mimeType", "sizes"]
                                    .iter()
                                    .all(|field| !icon.get(field).is_some_and(Value::is_null))
                                && icon.get("theme").is_none_or(Value::is_string)
                        })
                    })
            }
            _ => true,
        }
    }

    // Provider calls never request elicitation. Check the original envelope before
    // using either outcome, including fields the SDK might default or normalize.
    pub(super) fn complete_tool_result(result: &Value) -> bool {
        result["content"]
            .as_array()
            .is_some_and(|blocks| blocks.iter().all(valid_block))
            && result
                .get("resultType")
                .is_none_or(|kind| kind == "complete")
            && result.get("isError").is_none_or(Value::is_boolean)
            && result
                .get("structuredContent")
                .is_none_or(|v| v.is_object() || v.is_null())
    }

    fn provider_result(
        completion: Value,
        prefix: &str,
        schema: &Value,
        unsupported_reason: impl FnOnce(),
    ) -> ProviderReply {
        if completion["kind"] == "protocol-error" {
            return if completion["code"] == -32021
                && capability_performed_nothing(&completion["data"])
            {
                ProviderReply::Nothing {
                    extension: completion["data"]["requiredCapabilities"]["extensions"]
                        .get(format!("{prefix}implementation-interface"))
                        .is_some(),
                }
            } else {
                ProviderReply::NoResult
            };
        }
        if completion["kind"] != "result" {
            return ProviderReply::NoResult;
        }
        let result = &completion["result"];
        let outcome = result["_meta"].get(format!("{prefix}outcome"));
        let reason = result["_meta"].get(format!("{prefix}reason"));
        if reason.is_some() {
            if outcome.is_none() {
                unsupported_reason();
            }
            return ProviderReply::Unknown;
        }
        if !complete_tool_result(result) {
            return ProviderReply::Unknown;
        }
        match (outcome.and_then(Value::as_str), result.get("isError")) {
            (Some("succeeded"), None | Some(Value::Bool(false))) => {
                let outputs = result
                    .get("structuredContent")
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                if conduit_controller::schemas::standalone_valid(schema, &outputs).unwrap_or(false)
                {
                    ProviderReply::Succeeded(outputs)
                } else {
                    ProviderReply::Unknown
                }
            }
            (Some("failed"), Some(Value::Bool(true))) => ProviderReply::Failed,
            _ => ProviderReply::Unknown,
        }
    }
    impl Run {
        fn serves(&self, instance: &Instance, url: &str) -> bool {
            self.instance.id == instance.id
                && self.instance.pin == instance.pin
                && self.url.as_deref() == Some(url)
                && self.live()
        }

        pub(crate) fn live(&self) -> bool {
            !self.service.is_closed()
                && !self.service.peer().is_transport_closed()
                && !self.group.stopped.load(Ordering::SeqCst)
        }
    }
    impl Inner {
        fn provider_diagnostic(&self, label: &str, operation: &str, message: &str) {
            // Both parts are fixed by this module, never provider content or arguments.
            let operation = match operation.rsplit('#').next() {
                Some("run.v1") => "run.v1",
                Some("run.v2") => "run.v2",
                Some("stop.v1") => "stop.v1",
                Some("inspect-run.v1") => "inspect-run.v1",
                _ => "provider operation",
            };
            self.errors
                .lock()
                .unwrap()
                .push(format!("{label}: {operation}: {message}"));
        }
        pub(super) fn cut_retirement_stop(&self, intent: &Value) -> bool {
            let Some(shell) = self.shell.upgrade() else {
                return false;
            };
            if intent["operation"] != format!("{}#stop.v1", shell.context.core_package) {
                return false;
            }
            shell.state().is_ok_and(|state| {
                state.invocations.iter().any(|v| {
                    v["id"] == intent["invocation"]
                        && v["object"] == intent["subject"]
                        && v["retirement"]["phase"] == "ended"
                        && v["cancelled"] == true
                        && v["state"] != "in-progress"
                        && v["provider_call"]["target"] == intent["provider"]
                        && v["provider_call"]["operation"] == intent["operation"]
                        && v["cause"].as_array().is_some_and(|causes| {
                            causes.iter().any(|cause| cause["ruleId"] == "OPS-037")
                        })
                })
            })
        }
        #[cfg(test)]
        async fn provider_operation(
            &self,
            intent: &Value,
            inputs: Value,
            sent: Option<std::sync::mpsc::Sender<()>>,
        ) -> ProviderReply {
            let provider = self
                .runs
                .lock()
                .unwrap()
                .get(intent["provider"].as_str().unwrap())
                .cloned();
            self.call_provider(intent, inputs, sent, provider, "test provider")
                .await
        }

        pub(super) async fn stop_owned(&self, owned: ProviderRun) {
            let label = owned.instance.label();
            let provider = self
                .runs
                .lock()
                .unwrap()
                .get(&owned.target)
                .filter(|r| r.instance.id == owned.provider && r.live())
                .cloned();
            let (Some(provider), Some(shell)) = (provider, self.shell.upgrade()) else {
                self.provider_diagnostic(
                    &label,
                    "stop.v1",
                    "original provider unavailable, termination uncertain",
                );
                return;
            };
            let record = |mut call: Value| {
                call["kind"] = json!("role-provider-stop");
                call["subject"] = json!(owned.instance.object);
                call["target"] = json!(owned.target);
                shell.submit(call, &crate::MissingExecutor)
            };
            let Some(stop) = record(json!({})).ok().filter(|s| {
                s["operation"]
                    .as_str()
                    .is_some_and(|op| op.ends_with("#stop.v1"))
            }) else {
                self.provider_diagnostic(
                    &label,
                    "stop.v1",
                    "could not record autonomous stop (REC-001)",
                );
                return;
            };
            let reply = self
                .call_provider(&stop, stop["inputs"].clone(), None, Some(provider), &label)
                .await;
            if record(reply.call()).is_err() {
                self.provider_diagnostic(
                    &label,
                    "stop.v1",
                    "could not record stop outcome (REC-001)",
                );
            }
            if reply.outcome() != "succeeded" {
                self.provider_diagnostic(
                    &label,
                    "stop.v1",
                    "termination uncertain, inspect the original provider (IFC-055)",
                );
            }
        }

        async fn call_provider(
            &self,
            intent: &Value,
            inputs: Value,
            sent: Option<std::sync::mpsc::Sender<()>>,
            provider: Option<Arc<Run>>,
            label: &str,
        ) -> ProviderReply {
            let operation = intent["operation"].as_str().unwrap_or("");
            let Some(run) = provider.filter(|r| r.live() && r.url.is_none()) else {
                self.provider_diagnostic(
                    label,
                    operation,
                    "provider has no live own-runner session",
                );
                return ProviderReply::NotSent;
            };
            let Some(shell) = self.shell.upgrade() else {
                return ProviderReply::NotSent;
            };
            let prefix = shell.context.meta_prefix.clone();
            let schema = shell
                .context
                .core_environment
                .scopes
                .iter()
                .find_map(|(scope, held)| {
                    held.contracts
                        .values()
                        .find(|v| {
                            v["kind"] == "Operation"
                                && v["metadata"]["name"].as_str() == operation.rsplit('#').next()
                        })
                        .map(|contract| {
                            provider_output_schema(contract, |schema| {
                                shell
                                    .context
                                    .core_environment
                                    .publish_schema(scope, schema, &shell.context.core_package)
                                    .ok()
                            })
                        })
                })
                .unwrap_or(Value::Bool(false));
            // A stalled stop must not delay the other providers or retain
            // their sessions after lapse. Still run normal request cleanup.
            let timeout = if operation.ends_with("#stop.v1") && intent.get("invocation").is_none() {
                shell.config.call_timeout.min(Duration::from_secs(3))
            } else {
                shell.config.call_timeout
            };
            // Core request invocation IDs are UUIDs; this namespace can never be an attempt.
            let key = (format!("provider:{}", Uuid::new_v4()), 0);
            let called = AtomicBool::new(false);
            let veto = Arc::new(AtomicBool::new(false));
            let claim = shell
                .context
                .is_run_operation(operation)
                .then(|| Claim::Start {
                    setup: intent["invocation"].as_str().unwrap_or_default().into(),
                    operation: operation.into(),
                    placement: intent["placement"].clone(),
                    veto: veto.clone(),
                });
            let settings = serde_json::Map::from_iter([
                (
                    "io.modelcontextprotocol/protocolVersion".into(),
                    json!("2026-07-28"),
                ),
                (
                    "io.modelcontextprotocol/clientCapabilities".into(),
                    json!({
                        "extensions": {format!("{prefix}implementation-interface"):{"revision":"v0"}}
                    }),
                ),
            ]);
            let discover = json!({"method":"server/discover","params":{"_meta":settings}});
            let extension = format!("{prefix}implementation-interface");
            let invocation = intent["invocation"].as_str();
            let completion = tokio::time::timeout(timeout, async {
                {
                    let discovery = self.read_discovery(&run, &key, &discover).await;
                    let cut_stop = self.cut_retirement_stop(intent);
                    if !operation.ends_with("#stop.v1") && self.check(false).is_none() {return Ok(ProviderReply::NotSent);}
                    if !cut_stop && (self.cancelled_setups.lock().unwrap().contains(invocation.unwrap_or(""))
                        || self.stopping.load(Ordering::SeqCst))
                    {
                        return Ok(ProviderReply::NotSent);
                    }
                    let runs = self.runs.lock().unwrap();
                    if !runs.owns(&run) { return Ok(ProviderReply::NotSent); }
                            if discovery?["result"]["capabilities"]["extensions"][&extension]["revision"] != "v0" {
                                self.provider_diagnostic(label,operation, "provider discovery lacks Conduit's implementation-interface extension at v0");
                                return Ok(ProviderReply::DiscoveryUnavailable);
                            }
                            // OPS-013 leaves a cut retirement settled. Its required stop
                            // is the sole call that needs no new readiness transition.
                            // For starts the wire holds the ready transition
                            // until it owns the provider's write queue.
                            if let Some(invocation) = invocation.filter(|_| !cut_stop && claim.is_none()) {
                                let reply = shell.setup_report(invocation,
                                    json!({"kind":"provider-call-ready","operation":operation}),
                                    &crate::MissingExecutor)?.try_reply()?;
                                if !reply.is_some_and(|r| r["accepted"] == true)
                                    && !self.cut_retirement_stop(intent)
                                {
                                    return Ok(ProviderReply::NotSent);
                                }
                            }
                }
                let mut meta = settings;
                meta.insert(format!("{prefix}object"), intent["provider"].clone());
                for field in ["operation", "config", "revision", "invocation", "caller"] {
                    if let Some(value) = intent.get(field) {
                        meta.insert(format!("{prefix}{field}"), value.clone());
                    }
                }
                called.store(true, Ordering::SeqCst);
                self.call_notifying_dispatch(&run, &key, json!({"method":"tools/call","params":{"name":operation.rsplit('#').next().unwrap_or(""),"arguments":inputs,"_meta":meta}}), sent,operation.ends_with("#stop.v1"),claim)
                    .await.map(|v| provider_result(v, &prefix, &schema, || {
                        self.provider_diagnostic(label,operation, "IFC-026 reason without outcome is invalid for a IFC-055 provider call");
                    }))
            }).await;
            if let Some((_, id)) = self.requests.lock().unwrap().remove(&key) {
                run.responses.lock().unwrap().remove(&id);
            }
            if veto.load(Ordering::SeqCst) {
                return ProviderReply::PlacementLost;
            }
            if !self.runs.lock().unwrap().owns(&run) {
                return ProviderReply::NoResult;
            }
            match completion {
                Ok(Ok(reply)) => reply,
                _ if !called.load(Ordering::SeqCst) => {
                    self.provider_diagnostic(
                        label,
                        operation,
                        "provider discovery could not be read",
                    );
                    ProviderReply::NotSent
                }
                _ => {
                    self.provider_diagnostic(
                        label,
                        operation,
                        "provider returned no result before the call ended",
                    );
                    ProviderReply::NoResult
                }
            }
        }
        pub(super) fn provider_later(
            self: &Arc<Self>,
            intent: &Value,
            identity: Option<&RunIdentity>,
            generation: u64,
        ) -> Result<Execution> {
            let shell = self.shell.upgrade().ok_or("shell stopped")?;
            let operation = string(intent, "operation")?;
            let is_run = shell.context.is_run_operation(operation);
            if !is_run
                && !["stop.v1", "inspect-run.v1"]
                    .iter()
                    .any(|n| operation == format!("{}#{n}", shell.context.core_package))
            {
                return Ok(Execution::Missing);
            }
            let subject = string(intent, "subject")?;
            if is_run && self.stop_pending(subject) {
                return Ok(Execution::SetupReport(
                    json!({"kind":"run","outcome":"unknown"}),
                ));
            }
            let (start, provider, label) = {
                let mut runs = self.runs.lock().unwrap();
                let Ok(start) = runs.reserve(subject, generation) else {
                    return Ok(Execution::SetupReport(
                        json!({"kind":"provider-call-unavailable","operation":operation}),
                    ));
                };
                // After bridge loss, inspection and stop still refer to the
                // provider's Instance, never the repair reservation's candidate.
                let label = if is_run || start.prior.is_some() {
                    start.label()
                } else {
                    runs.providers.get(subject).map_or_else(
                        || format!("object {subject}"),
                        |owned| owned.instance.label(),
                    )
                };
                (start, runs.get(string(intent, "provider")?).cloned(), label)
            };
            if let Some(runtime) = &provider {
                let _ = start
                    .stop
                    .set((runtime.instance.id, runtime.instance.object.clone()));
            }
            let mut inputs = intent["inputs"].clone();
            let candidate = identity.and_then(|issued| issued.pin.clone());
            if is_run && identity.is_some() && candidate.is_none() {
                return Err("Provider start has no issued gate certificate (IFC-060).".into());
            }
            let missing_identity = is_run && identity.is_none();
            if let Some(identity) = identity {
                inputs["identity"] =
                    json!({"environment":identity.environment,"files":identity.files});
            }
            let sent = if operation.ends_with("#stop.v1") {
                let (sent, received) = std::sync::mpsc::channel();
                let mut pending = self.provider_stops.lock().unwrap();
                pending.retain(|(_, receipt)| {
                    matches!(
                        receipt.try_recv(),
                        Err(std::sync::mpsc::TryRecvError::Empty)
                    )
                });
                pending.push((intent.clone(), received));
                Some(sent)
            } else {
                None
            };
            let this = self.clone();
            let intent = intent.clone();
            self.handle.spawn(async move {
                let operation = intent["operation"].as_str().unwrap();
                let subject = intent["subject"].as_str().unwrap();
                let setup = intent["invocation"].as_str().unwrap();
                if this.cancelled_setups.lock().unwrap().contains(setup)
                    && !this.cut_retirement_stop(&intent)
                {
                    return;
                }
                if (!operation.ends_with("#stop.v1") && this.check(false) != Some(start.generation))
                    || !this.runs.lock().unwrap().reserved(&start)
                {
                    if let Some(shell) = this.shell.upgrade() {
                        let _ = shell.setup_report(setup, json!({"kind":"lease-expired"}), &this);
                    }
                    return;
                }
                if operation.ends_with("#stop.v1")
                    && let Some(run) = &start.prior
                {
                    run.group.stop();
                }
                let reply = if missing_identity {
                    this.provider_diagnostic(
                        &label,
                        operation,
                        "provider run has no https controller address",
                    );
                    ProviderReply::Failed
                } else {
                    this.call_provider(&intent, inputs, sent, provider.clone(), &label)
                        .await
                };
                // Bridge readiness is independent of the call the provider just answered.
                let mut call = reply.call();
                let report = if !this.runs.lock().unwrap().reserved(&start)
                    || provider
                        .as_ref()
                        .is_some_and(|run| !this.runs.lock().unwrap().owns(run))
                {
                    json!({"kind":"provider-call-unavailable","operation":operation})
                } else if reply == ProviderReply::PlacementLost {
                    json!({"kind":"placement-lost","placement":intent["placement"]})
                } else if reply == ProviderReply::DiscoveryUnavailable {
                    json!({"kind":"provider-discovery-unavailable","operation":operation})
                } else if reply == ProviderReply::NotSent {
                    json!({"kind":"provider-call-unavailable","operation":operation})
                } else if is_run {
                    match reply {
                        ProviderReply::Succeeded(outputs) => {
                            let url = outputs["url"].as_str().unwrap_or("");
                            this.inspect_bridge(
                                &start,
                                setup,
                                Some(url),
                                operation,
                                candidate,
                                &label,
                            )
                            .await
                            .unavailable(operation)
                            .unwrap_or_else(|| {
                                json!({
                                    "kind":"run", "operation":operation,
                                    "outcome":"succeeded", "url":url
                                })
                            })
                        }
                        _ => {
                            let mut report = call.clone();
                            report["kind"] = json!("run");
                            report["operation"] = json!(operation);
                            report
                        }
                    }
                } else if operation.ends_with("#stop.v1") {
                    let mut report = call.clone();
                    report["kind"] = json!("stop");
                    report
                } else if let ProviderReply::Succeeded(outputs) = &reply
                    && let Some(state @ ("running" | "stopped" | "unknown")) =
                        outputs["state"].as_str()
                {
                    let bridge = if state == "running" {
                        this.inspect_bridge(
                            &start,
                            setup,
                            outputs["url"].as_str(),
                            operation,
                            None,
                            &label,
                        )
                        .await
                    } else {
                        BridgeStart::Reached
                    };
                    bridge
                        .unavailable(operation)
                        .unwrap_or_else(|| json!({"kind":"inspect-run","state":state}))
                } else {
                    // An unanswered or malformed inspection supplies no run state.
                    if call["outcome"] == "succeeded" {
                        call["outcome"] = json!("unknown");
                    }
                    let mut report = call.clone();
                    report["kind"] = json!("provider-inspection-ended");
                    report
                };
                if this.cancelled_setups.lock().unwrap().contains(setup) {
                    return;
                }
                if report["state"] == "stopped"
                    || (report["kind"] == "stop" && report["outcome"] == "succeeded")
                {
                    let mut runs = this.runs.lock().unwrap();
                    if runs.reserved(&start) {
                        runs.providers.remove(subject);
                        if let Some(run) = runs.remove(subject) {
                            run.group.stop();
                        }
                    }
                }
                let executor = this
                    .completion_executor
                    .lock()
                    .unwrap()
                    .as_ref()
                    .and_then(Weak::upgrade);
                if let Some(shell) = this.shell.upgrade()
                    && this
                        .report_start(
                            &shell,
                            start,
                            setup,
                            report,
                            Some(&call),
                            executor.as_deref().unwrap_or(&this),
                        )
                        .is_err()
                {
                    this.provider_diagnostic(
                        &label,
                        operation,
                        "provider report could not be persisted",
                    );
                }
            });
            Ok(Execution::Deferred)
        }
        fn bridge_diagnostic(
            &self,
            start: &Arc<Start>,
            setup: &str,
            label: &str,
            operation: &str,
            message: &'static str,
        ) {
            let cancelled = self.cancelled_setups.lock().unwrap();
            if !cancelled.contains(setup)
                && !self.stopping.load(Ordering::SeqCst)
                && self.check(false) == Some(start.generation)
                && self.runs.lock().unwrap().current_start(start)
            {
                self.provider_diagnostic(label, operation, message);
            }
        }

        async fn inspect_bridge(
            self: &Arc<Self>,
            start: &Arc<Start>,
            setup: &str,
            reported_url: Option<&str>,
            operation: &str,
            candidate: Option<Pin>,
            label: &str,
        ) -> BridgeStart {
            let result = self
                .connect_bridge(start, setup, reported_url, operation, candidate)
                .await
                .unwrap_or_else(|message| {
                    self.bridge_diagnostic(start, setup, label, operation, message);
                    BridgeStart::Unproved
                });
            if result != BridgeStart::Reached {
                // Revoke the route, keeping the provider's evidence for stop
                // and the proved Instance for repair. Never detach a successor.
                let mut runs = self.runs.lock().unwrap();
                if runs.reserved(start)
                    && let Some(old) = &start.prior
                    && runs.owns(old)
                {
                    old.group.stop();
                    runs.remove(&old.instance.object);
                }
            }
            result
        }

        async fn connect_bridge(
            self: &Arc<Self>,
            start: &Arc<Start>,
            setup: &str,
            reported_url: Option<&str>,
            operation: &str,
            candidate: Option<Pin>,
        ) -> BridgeResult {
            let object = &start.candidate.object;
            let (provider, target) = start.stop.get().ok_or(NO_BINDING)?;
            let (known, url) = {
                let mut runs = self.runs.lock().unwrap();
                if !runs.current_start(start) {
                    return Ok(BridgeStart::Unproved);
                }
                // A successful start is an effect even without a usable
                // endpoint. Keep it for stop, but never learn a pin on inspect.
                if candidate.is_some() {
                    runs.providers
                        .entry(object.clone())
                        .or_insert_with(|| ProviderRun {
                            instance: start.candidate.clone(),
                            provider: *provider,
                            target: target.clone(),
                            url: None,
                        });
                }
                let owned = runs.providers.get(object).ok_or(NO_BINDING)?;
                if owned.provider != *provider || owned.instance.object != *object {
                    return Err(NO_BINDING);
                }
                let url = reported_url.or(owned.url.as_deref()).ok_or(NO_URL)?;
                (owned.instance.clone(), url.to_owned())
            };
            let pins = known.pin.iter().chain(&candidate).collect::<Vec<_>>();
            if pins.is_empty() {
                return Err(NO_BINDING);
            }
            // Even a cached URL needs a new handshake. If that session has
            // died in the meantime, open a new one with the same single pin.
            let mut probe =
                candidate.is_none() && start.prior.as_ref().is_some_and(|r| r.serves(&known, &url));
            loop {
                let mut process = self
                    .bridge_process(start, setup, &url, &pins, probe)
                    .map_err(|_| "TLS proof process could not be started")?;
                let pin = match process.proof(probe).await {
                    Some(pin) if pins.contains(&&pin) => pin,
                    marker => {
                        let refused = marker.is_some() || bridge_refused(&process.group).await;
                        process.group.stop();
                        let _ = process.child.wait().await;
                        return Err(if refused { PROOF_FAILURE } else { UNREACHABLE });
                    }
                };
                let selected = {
                    let cancelled = self.cancelled_setups.lock().unwrap();
                    if cancelled.contains(setup)
                        || self.stopping.load(Ordering::SeqCst)
                        || self.check(false) != Some(start.generation)
                    {
                        None
                    } else {
                        self.runs.lock().unwrap().select_gate(
                            start,
                            &known,
                            candidate.as_ref(),
                            pin,
                            &url,
                        )
                    }
                };
                if !probe && let Some((instance, false)) = selected {
                    return self
                        .start_bridge(start, setup, operation, instance, process)
                        .await;
                }
                process.group.stop();
                let _ = process.child.wait().await;
                match selected {
                    None => return Ok(BridgeStart::Unproved),
                    Some((_, true)) => return Ok(BridgeStart::Reached),
                    Some((_, false)) => probe = false,
                }
            }
        }

        fn bridge_process(
            &self,
            start: &Arc<Start>,
            setup: &str,
            url: &str,
            pins: &[&Pin],
            probe: bool,
        ) -> Result<BridgeProcess> {
            let shell = self.shell.upgrade().ok_or("shell stopped")?;
            let timeout = shell.config.initialize_timeout;
            let parent = self.directory.join("http-bridges");
            private_directory(&parent)?;
            let directory = BridgeDirectory(parent.join(Uuid::new_v4().to_string()));
            private_directory(&directory.0)?;
            for (name, value) in shell.authority.bridge_files(&start.candidate.object)? {
                crate::store::atomic_write(&directory.0, &name, value.as_bytes())?;
            }
            let data = pins.iter().map(|pin| pin.line()).collect::<String>();
            crate::store::atomic_write(&directory.0, "pin", data.as_bytes())?;
            let mut args = vec!["__http-bridge".into(), url.into()];
            if pins.len() == 2 {
                args.push("--select-start".into());
            }
            args.push(
                if probe {
                    "--prove-only"
                } else {
                    "--await-initialize"
                }
                .into(),
            );
            let (child, group, _) = self.spawn(
                &self.guard,
                &args,
                &self.directory,
                &BTreeMap::from([
                    (
                        conduit_controller::run_variables()["isolationVariable"].clone(),
                        start.candidate.isolation.clone(),
                    ),
                    (
                        "HTTP_BRIDGE_DIR".into(),
                        directory.0.to_string_lossy().into_owned(),
                    ),
                ]),
                (setup, Some(start), Launch::Bridge),
                if probe {
                    SpawnMode::Probe
                } else {
                    SpawnMode::Standard
                },
            )?;
            Ok(BridgeProcess {
                url: url.to_owned(),
                directory,
                child,
                group,
                timeout,
            })
        }

        async fn start_bridge(
            self: &Arc<Self>,
            start: &Arc<Start>,
            setup: &str,
            operation: &str,
            instance: Instance,
            process: BridgeProcess,
        ) -> BridgeResult {
            let existing = start
                .prior
                .as_ref()
                .filter(|r| r.instance.id == instance.id);
            let BridgeProcess {
                url,
                directory,
                mut child,
                group,
                timeout,
            } = process;
            let entries = RunEntries::new(self.errors.clone(), self.cleanup.clone());
            entries.spawned.store(true, Ordering::SeqCst);
            let diagnostic = self
                .directory
                .join("run-groups")
                .join(Uuid::new_v4().to_string());
            let written = crate::store::atomic_write(
                &self.directory.join("run-groups"),
                diagnostic.file_name().unwrap().to_str().unwrap(),
                &serde_json::to_vec(&json!({"controller":std::process::id(),"group":group.pid}))
                    .map_err(|_| "bridge group diagnostic encoding failed")?,
            );
            entries.add(diagnostic);
            if written.is_err() {
                group.stop();
                let _ = child.wait().await;
                entries.remove();
                return Err("bridge group diagnostic could not be written");
            }
            let responses = Arc::new(Mutex::new(HashMap::new()));
            let Some(stdout) = child.stdout.take() else {
                group.stop();
                let _ = child.wait().await;
                entries.remove();
                return Err("missing bridge stdout");
            };
            let transport = Wire {
                reader: BufReader::new(stdout).lines(),
                writer: Arc::new(AsyncMutex::new(child.stdin.take())),
                responses: responses.clone(),
            };
            let initialized = tokio::time::timeout(timeout, ().serve(transport)).await;
            let service = match initialized {
                Ok(Ok(service)) => service,
                _ => {
                    // The guard publishes the bridge's distinct proof-refusal exit status.
                    let refused = bridge_refused(&group).await;
                    group.stop();
                    let _ = child.wait().await;
                    entries.remove();
                    let marker = directory.proof();
                    if refused || (marker.is_some() && marker != instance.pin) {
                        return Err(PROOF_FAILURE);
                    }
                    if marker.is_none() {
                        return Err(UNREACHABLE);
                    }
                    self.bridge_diagnostic(
                        start,
                        setup,
                        &instance.label(),
                        operation,
                        "bridge initialization failed or deadline passed (IFC-017)",
                    );
                    return Ok(BridgeStart::Uninitialized);
                }
            };
            responses.lock().unwrap().clear();
            let run = {
                let cancelled = self.cancelled_setups.lock().unwrap();
                if self.stopping.load(Ordering::SeqCst)
                    || cancelled.contains(setup)
                    || directory.proof() != instance.pin
                    || self.check(false) != Some(start.generation)
                {
                    None
                } else {
                    let run = Arc::new(Run {
                        instance,
                        service,
                        entries: entries.clone(),
                        group: group.clone(),
                        responses,
                        discovery: OnceCell::new(),
                        setup: existing.map_or(setup, |r| &r.setup).into(),
                        // Provider runs with secret bindings are unavailable.
                        secret_resources: BTreeSet::new(),
                        url: Some(url),
                        provider: None,
                    });
                    let mut runs = self.runs.lock().unwrap();
                    if runs
                        .providers
                        .get(&run.instance.object)
                        .is_some_and(|owned| {
                            owned.instance.id == run.instance.id
                                && owned.instance.pin == run.instance.pin
                        })
                        && runs.publish(start, run.clone())
                    {
                        Some(run)
                    } else {
                        None
                    }
                }
            };
            let Some(run) = run else {
                group.stop();
                let _ = child.wait().await;
                entries.remove();
                return Ok(BridgeStart::Unproved);
            };
            let group = run.group.clone();
            let owner = Arc::downgrade(self);
            let operation = operation.to_owned();
            let label = run.instance.label();
            self.handle.spawn(async move {
                let code = bridge_exit_status(&group).await;
                if code == Some(crate::http_bridge::PROOF_REFUSED)
                    && let Some(owner) = owner.upgrade()
                {
                    owner.provider_diagnostic(&label, &operation, PROOF_FAILURE);
                }
                group.stop();
                let _ = child.wait().await;
                entries.remove();
            });
            Ok(BridgeStart::Reached)
        }
    }

    #[cfg(test)]
    mod provider_reading_tests {
        use super::*;
        mod blocks {
            include!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/provider_calls/blocks.rs"
            ));
        }

        // This reader takes every generated row. tests/provider_calls.rs runs its transport on
        // both stores for the rows the SDK alone would accept.
        #[test]
        fn every_generated_malformed_block_reads_as_unknown() {
            let schema = json!({"type":"object"});
            let read = |content: Value, outcome: &str| {
                let result = json!({"content":content,"isError":outcome == "failed",
                    "structuredContent":{},"_meta":{"test/outcome":outcome}});
                provider_result(
                    json!({"kind":"result","result":result}),
                    "test/",
                    &schema,
                    || {},
                )
            };
            // The base of every row: each block with all its members reads as definite.
            let full = Value::Array(blocks::full_blocks());
            assert_eq!(
                read(full.clone(), "succeeded"),
                ProviderReply::Succeeded(json!({}))
            );
            assert_eq!(read(full, "failed"), ProviderReply::Failed);
            for (label, block) in blocks::malformed_blocks() {
                for outcome in ["succeeded", "failed"] {
                    assert_eq!(
                        read(json!([block]), outcome),
                        ProviderReply::Unknown,
                        "{label}: {block}"
                    );
                }
            }
        }

        #[test]
        fn require_mcp_blocks_even_when_the_sdk_defaults_fields() {
            for block in [
                json!({"type":"image","data":"YQ=="}),
                json!({"type":"audio","data":null,"mimeType":"audio/wav"}),
                json!({"type":"resource","resource":{"uri":"test:a"}}),
                json!({"type":"resource","resource":[]}),
                json!({"type":"resource_link","uri":"test:a"}),
                json!({"type":"text","text":[]}),
                json!({"type":"text","text":"ok","annotations":null}),
                json!({"type":"text","text":"ok","annotations":{"priority":2}}),
                // Serde reads a tagged block from an array whose first element is the tag.
                json!(["text", "ok", null, null]),
                json!(["image", "YQ==", "image/png", null, null]),
                json!(["audio", "YQ==", "audio/wav", null, null]),
                json!([
                    "resource_link",
                    "test:a",
                    "n",
                    null,
                    null,
                    null,
                    null,
                    null,
                    null,
                    null
                ]),
                json!(["resource", {"uri":"test:a","text":"t"}, null, null]),
                // Serde reads null as an absent optional member.
                json!({"type":"resource_link","uri":"test:a","name":"n","icons":[{"src":"s","mimeType":null}]}),
                json!({"type":"resource_link","uri":"test:a","name":"n","icons":[{"src":"s","sizes":null}]}),
                json!({"type":"resource_link","uri":"test:a","name":"n","icons":[{"src":"s","theme":null}]}),
                // Serde reads a one-key object as the enum value it names.
                json!({"type":"resource_link","uri":"test:a","name":"n","icons":[{"src":"s","theme":{"dark":null}}]}),
                json!({"type":"text","text":"ok","annotations":{"audience":[{"user":null}]}}),
            ] {
                assert!(
                    !complete_tool_result(&json!({"content":[block]})),
                    "{block}"
                );
            }
        }

        #[test]
        fn only_the_declared_outputless_stop_accepts_an_empty_result_without_a_schema() {
            let read = |name: &str, output: Option<Value>| {
                let contract = json!({"metadata":{"name":name},"spec":{}});
                let schema = provider_output_schema(&contract, |_| unreachable!());
                let mut result = json!({"content":[],"_meta":{"test/outcome":"succeeded"}});
                if let Some(output) = output {
                    result["structuredContent"] = output;
                }
                provider_result(
                    json!({"kind":"result","result":result}),
                    "test/",
                    &schema,
                    || {},
                )
            };
            assert_eq!(read("stop.v1", None), ProviderReply::Succeeded(json!({})));
            assert_eq!(
                read("stop.v1", Some(json!({"state":"running"}))),
                ProviderReply::Unknown
            );
            for name in ["run.v1", "run.v2", "inspect-run.v1"] {
                assert_eq!(read(name, None), ProviderReply::Unknown);
                assert_eq!(
                    read(name, Some(json!({"state":"stopped"}))),
                    ProviderReply::Unknown
                );
            }
        }

        #[test]
        fn provider_reading_rejects_contradictions_and_bad_outputs_and_distinguishes_no_effect() {
            let prefix = "test/";
            let schema =
                json!({"type":"object","properties":{"url":{"type":"string"}},"required":["url"]});
            let read = |completion| provider_result(completion, prefix, &schema, || {});
            for outputs in [
                json!({}),
                json!({"diagnostics":[{"message":{"text":"private child text"}}]}),
            ] {
                let reply = read(
                    json!({"kind":"result","result":{"_meta":{"test/outcome":"failed"},
                    "isError":true,"content":[],"structuredContent":outputs}}),
                );
                assert_eq!(reply, ProviderReply::Failed);
                assert_eq!(reply.outcome(), "failed");
            }
            for (mut result, expected) in [
                (
                    json!({"_meta":{"test/outcome":"succeeded"},"structuredContent":{"url":"https://gate.test"}}),
                    ProviderReply::Succeeded(json!({"url":"https://gate.test"})),
                ),
                (
                    json!({"_meta":{"test/outcome":"failed"},"isError":true}),
                    ProviderReply::Failed,
                ),
                (
                    json!({"_meta":{"test/outcome":"succeeded"}}),
                    ProviderReply::Unknown,
                ),
                (
                    json!({"_meta":{"test/outcome":"succeeded"},"isError":true}),
                    ProviderReply::Unknown,
                ),
                (
                    json!({"_meta":{"test/outcome":"failed"}}),
                    ProviderReply::Unknown,
                ),
                (
                    json!({"_meta":{"test/outcome":"failed","test/reason":"invalid"},"isError":true}),
                    ProviderReply::Unknown,
                ),
                (
                    json!({"_meta":{"test/reason":"refused"},"isError":true}),
                    ProviderReply::Unknown,
                ),
                (
                    json!({"_meta":{"test/reason":"unavailable"},"isError":true}),
                    ProviderReply::Unknown,
                ),
                (
                    json!({"_meta":{"test/reason":"invalid"},"isError":true}),
                    ProviderReply::Unknown,
                ),
                (
                    json!({"_meta":{"test/reason":"conflict"},"isError":true}),
                    ProviderReply::Unknown,
                ),
            ] {
                result["content"] = json!([]);
                assert_eq!(read(json!({"kind":"result","result":result})), expected);
            }
            for required in [
                json!({"extensions":{"test/implementation-interface":{"revision":"v1"}}}),
                json!({"sampling":{}}),
            ] {
                let reply = read(
                    json!({"kind":"protocol-error","code":-32021,"data":{"requiredCapabilities":required}}),
                );
                let extension = required.get("extensions").is_some();
                assert_eq!(reply, ProviderReply::Nothing { extension });
                assert_eq!(
                    reply.call().get("extensionRejected"),
                    extension.then_some(&Value::Bool(true))
                );
                assert_eq!(reply.outcome(), "failed");
            }
            for required in [
                json!({}),
                json!({"extensions":{}}),
                json!({"sampling":true}),
                json!({"extensions":{"unknown":true}}),
            ] {
                assert_eq!(
                    read(
                        json!({"kind":"protocol-error","code":-32021,"data":{"requiredCapabilities":required}})
                    ),
                    ProviderReply::NoResult
                );
            }
        }
    }

    #[cfg(test)]
    mod generic_provider_tests {
        use super::*;
        #[test]
        #[ignore = "stdio generic provider fixture; spawned by generic provider test"]
        fn scripted_generic_provider() {
            use std::io::{BufRead, Write};
            let path = PathBuf::from(std::env::var_os("TEST_GENERIC_LOG").unwrap());
            for line in std::io::stdin().lock().lines() {
                let Ok(value) = serde_json::from_str::<Value>(&line.unwrap()) else {
                    continue;
                };
                writeln!(
                    fs::OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(&path)
                        .unwrap(),
                    "{value}"
                )
                .unwrap();
                let result = match value["method"].as_str().unwrap_or("") {
                    "initialize" if path.with_extension("exit").exists() => return,
                    "initialize" if path.with_extension("hold").exists() => continue,
                    "initialize" => {
                        json!({"protocolVersion":value["params"]["protocolVersion"],"capabilities":{},"serverInfo":{"name":"generic-provider","version":"1"}})
                    }
                    "server/discover" => {
                        wait_for("generic provider discovery release", || {
                            !path.with_extension("wait").exists()
                        });
                        let extensions = if path.with_extension("missing").exists() {
                            json!({})
                        } else {
                            json!({"io.github.shrav-k.conduit/implementation-interface":{"revision":"v0"}})
                        };
                        json!({"supportedVersions":["2026-07-28"],"serverInfo":{"name":"generic-provider","version":"1"},"capabilities":{"extensions":extensions}})
                    }
                    "tools/call" => {
                        json!({"content":[],"structuredContent":{"machines":[]},"_meta":{"io.github.shrav-k.conduit/outcome":"succeeded"}})
                    }
                    _ => continue,
                };
                println!(
                    "{}",
                    json!({"jsonrpc":"2.0","id":value["id"],"result":result})
                );
                std::io::stdout().flush().unwrap();
            }
        }
        fn wait_for(what: &str, condition: impl Fn() -> bool) {
            crate::wait_support::until(
                what,
                crate::wait_support::HANG,
                Duration::from_millis(5),
                condition,
            );
        }

        #[test]
        fn probe_leaves_initializing_for_the_full_bridge() {
            let temp = tempfile::tempdir().unwrap();
            let (_shell, runner) = crate::runner::tests::test_runner(temp.path());
            let owner = &runner.inner;
            let generation = owner.check(false).unwrap();
            let start = owner
                .runs
                .lock()
                .unwrap()
                .reserve("server", generation)
                .unwrap();
            runner._runtime.block_on(async {
                for probe in [true, false] {
                    let mut process = owner
                        .bridge_process(
                            &start,
                            "inspect",
                            "https://127.0.0.1:1/mcp",
                            &[&Pin::of(b"test")],
                            probe,
                        )
                        .unwrap();
                    process.group.stop();
                    process.child.wait().await.unwrap();
                    if probe {
                        assert!(start.initializing.get().is_none());
                    } else {
                        assert!(Arc::ptr_eq(
                            start.initializing.get().unwrap(),
                            &process.group
                        ));
                    }
                }
            });
        }

        #[test]
        fn replacement_during_gate_selection_withholds_initialize() {
            use rustls::pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject};
            crate::install_crypto_provider();
            let temp = tempfile::tempdir().unwrap();
            let shell = Arc::new(crate::tests::filtered_shell(&temp.path().join("store")));
            let current = std::env::current_exe().unwrap();
            let runner = Runner::for_test(
                &shell,
                current.parent().unwrap().parent().unwrap().join("conduit"),
            )
            .unwrap();
            let state = shell.state().unwrap();
            let object = |name| {
                state
                    .objects
                    .iter()
                    .find(|o| o["name"] == name && o.get("spec").is_none())
                    .unwrap()["id"]
                    .as_str()
                    .unwrap()
                    .to_owned()
            };
            let subject = object("shared");
            let provider = object("history");
            let schema = &shell.context.core_environment.scopes["core"].contracts["run.v1"]["spec"]
                ["inputSchema"]["properties"]["identity"]["properties"];
            let mut identity = shell
                .materialize_identity(&json!({
                    "materializeFor":subject, "environmentNames":schema["environment"]["required"],
                    "fileNames":schema["files"]["required"]
                }))
                .unwrap();
            shell
                .authority
                .add_run_certificate(&mut identity, &subject, &shell.context)
                .unwrap();
            let cert =
                CertificateDer::from_pem_slice(identity.files["tls.crt"].as_bytes()).unwrap();
            let key = PrivateKeyDer::from_pem_slice(identity.files["tls.key"].as_bytes()).unwrap();
            let tls = rustls::ServerConfig::builder()
                .with_no_client_auth()
                .with_single_cert(vec![cert], key)
                .unwrap();
            let owner = runner.inner.clone();
            let race = async {
                let command = json!([
                    current,
                    "--exact",
                    "runner::provider::generic_provider_tests::scripted_generic_provider",
                    "--ignored",
                    "--nocapture"
                ]);
                let intent = json!({"subject":provider, "invocation":"provider",
                    "inputs":{"item":{"command":command},
                    "environment":{"TEST_GENERIC_LOG":temp.path().join("wire")}}});
                let runtime = owner.start(intent, BTreeMap::new()).await.unwrap();
                let generation = owner.check(false).unwrap();
                let pending = {
                    let mut runs = owner.runs.lock().unwrap();
                    let mut incumbent = runs
                        .reserve(&subject, generation)
                        .unwrap()
                        .candidate
                        .clone();
                    incumbent.pin = Some(Pin::of(b"incumbent"));
                    runs.providers.insert(
                        subject.clone(),
                        ProviderRun {
                            instance: incumbent,
                            provider: runtime.instance.id,
                            target: provider.clone(),
                            url: None,
                        },
                    );
                    runs.reserve(&subject, generation).unwrap()
                };
                pending.stop.set((runtime.instance.id, provider)).unwrap();
                let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
                let url = format!("https://{}/mcp", listener.local_addr().unwrap());
                let task = tokio::spawn({
                    let owner = owner.clone();
                    async move {
                        owner
                            .inspect_bridge(
                                &pending,
                                "pending",
                                Some(&url),
                                "run.v1",
                                identity.pin.clone(),
                                &pending.label(),
                            )
                            .await
                    }
                });
                let (stream, _) = listener.accept().await.unwrap();
                // The child already holds the two allowed leaves. Replace the
                // reservation before completing a valid handshake for one.
                let successor = {
                    let mut runs = owner.runs.lock().unwrap();
                    assert!(runs.reserve(&subject, generation).is_err());
                    runs.invalidate(&subject).unwrap();
                    let next = runs.reserve(&subject, generation).unwrap();
                    let owned = runs.providers.get_mut(&subject).unwrap();
                    owned.instance = next.candidate.clone();
                    owned.instance.pin = Some(Pin::of(b"replacement"));
                    next
                };
                let mut stream = tokio_rustls::TlsAcceptor::from(Arc::new(tls))
                    .accept(stream)
                    .await
                    .unwrap();
                assert!(stream.read(&mut [0]).await.unwrap_or(0) == 0);
                assert!(task.await.unwrap() == BridgeStart::Unproved);
                assert!(!runner.diagnostics().iter().any(|s| s.contains("run.v1:")));
                let runs = owner.runs.lock().unwrap();
                assert!(runs.reserved(&successor) && runs.get(&subject).is_none());
                assert_eq!(runs.providers[&subject].instance.id, successor.candidate.id);
                assert!(runs.providers[&subject].instance.pin == Some(Pin::of(b"replacement")));
            };
            runner._runtime.block_on(crate::wait_support::future(
                "replacement while selecting a leaf",
                Duration::from_secs(30),
                race,
            ));
        }

        #[test]
        fn replacement_discovery_withholds_the_call_before_a_dispatch_is_recorded() {
            let temp = tempfile::tempdir().unwrap();
            let shell = Arc::new(crate::tests::filtered_shell(&temp.path().join("store")));
            let current = std::env::current_exe().unwrap();
            let runner = Runner::for_test(
                &shell,
                current.parent().unwrap().parent().unwrap().join("conduit"),
            )
            .unwrap();
            let state = shell.state().unwrap();
            let object = |name| {
                state
                    .objects
                    .iter()
                    .find(|o| o["name"] == name && o.get("spec").is_none())
                    .unwrap()["id"]
                    .as_str()
                    .unwrap()
                    .to_string()
            };
            let target = object("shared");
            let other = object("history");
            let first = temp.path().join("old-wire");
            let second = temp.path().join("replacement-wire");
            fs::write(first.with_extension("wait"), "").unwrap();
            fs::write(second.with_extension("missing"), "").unwrap();
            let start = |subject: &str, path: &Path| {
                json!({"subject":subject,"invocation":Uuid::new_v4().to_string(),
                    "inputs":{"item":{"command":[current,"--exact",
                        "runner::provider::generic_provider_tests::scripted_generic_provider",
                        "--ignored","--nocapture"]},"environment":{"TEST_GENERIC_LOG":path}}})
            };
            for (subject, path) in [(&target, &first), (&other, &second)] {
                runner
                    ._runtime
                    .block_on(runner.inner.start(start(subject, path), BTreeMap::new()))
                    .unwrap();
            }
            let ticket = shell
                .begin(crate::tests::filtered_read(&shell, "replacement"), &runner)
                .unwrap();
            let invocation = ticket.invocation().unwrap();
            let saw = |path: &Path, method: &str| {
                fs::read_to_string(path)
                    .unwrap_or_default()
                    .lines()
                    .filter_map(|l| serde_json::from_str::<Value>(l).ok())
                    .any(|message| message["method"] == method)
            };
            wait_for("first provider discovery request", || {
                saw(&first, "server/discover")
            });
            let old = {
                // Let the old session answer while holding the run-table lock.
                // Its successful discovery cannot authorize the replacement.
                let mut runs = runner.inner.runs.lock().unwrap();
                let old = runs.get(&target).unwrap().clone();
                fs::remove_file(first.with_extension("wait")).unwrap();
                wait_for("old provider discovery result", || {
                    old.discovery.get().is_some()
                });
                let replacement = runs.remove(&other).unwrap();
                runs.insert(target.clone(), replacement);
                old
            };
            wait_for("replacement discovery refusal", || {
                ticket.try_reply().unwrap().is_some()
            });
            old.group.stop();
            let reply = ticket.try_reply().unwrap().unwrap();
            let prefix = &shell.context.meta_prefix;
            assert_eq!(reply["_meta"][format!("{prefix}reason")], "unavailable");
            assert!(saw(&second, "server/discover"));
            assert!(!saw(&first, "tools/call") && !saw(&second, "tools/call"));
            let records = &shell.state().unwrap().records;
            assert!(
                !records.iter().any(|r| r["type"] == "invocation-dispatched"
                    && r["data"]["invocation"] == invocation)
            );
            assert!(records.iter().any(|r| r["type"] == "request-ended"
                && r["data"]["idempotencyKey"] == "replacement"
                && r["data"]["missingExtension"] == format!("{prefix}implementation-interface")));
        }

        #[test]
        fn generic_provider_call_lists_machines_with_provider_keys_and_discovers_each_run() {
            let temp = tempfile::tempdir().unwrap();
            let repository = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
            let shell = Arc::new(
                Shell::open(
                    &temp.path().join("store"),
                    crate::boundary::context(&repository).unwrap(),
                    crate::Config::default(),
                )
                .unwrap(),
            );
            shell.submit(json!({"kind":"first-start","machine":crate::local_machine(BTreeMap::new()).unwrap()}), &crate::MissingExecutor).unwrap();
            let state = shell.state().unwrap();
            let subject = state
                .objects
                .iter()
                .find(|o| o["kind"] == "Resource" && o.get("spec").is_none())
                .unwrap()["id"]
                .as_str()
                .unwrap();
            let current = std::env::current_exe().unwrap();
            let runner = Runner::for_test(
                &shell,
                current.parent().unwrap().parent().unwrap().join("conduit"),
            )
            .unwrap();
            let path = temp.path().join("wire");
            let start = json!({"subject":subject,"invocation":Uuid::new_v4().to_string(),"inputs":{"item":{"command":[current,"--exact","runner::provider::generic_provider_tests::scripted_generic_provider","--ignored","--nocapture"]},"environment":{"TEST_GENERIC_LOG":path}}});
            let call = json!({"provider":subject,"operation":format!("{}#list-machines.v1",shell.context.core_package),"config":{"own":true},"revision":7,"inputs":{}});
            runner._runtime.block_on(async {
                assert_eq!(
                    runner
                        .inner
                        .provider_operation(&call, json!({}), None)
                        .await,
                    ProviderReply::NotSent
                );
                for _ in 0..2 {
                    runner
                        .inner
                        .start(start.clone(), BTreeMap::new())
                        .await
                        .unwrap();
                    for _ in 0..2 {
                        assert_eq!(
                            runner
                                .inner
                                .provider_operation(&call, json!({}), None)
                                .await,
                            ProviderReply::Succeeded(json!({"machines":[]}))
                        );
                    }
                }
            });
            let messages = fs::read_to_string(path)
                .unwrap()
                .lines()
                .filter_map(|l| serde_json::from_str::<Value>(l).ok())
                .collect::<Vec<_>>();
            assert_eq!(
                messages
                    .iter()
                    .filter(|m| m["method"] == "server/discover")
                    .count(),
                2
            );
            assert_eq!(
                messages
                    .iter()
                    .filter(|m| m["method"] == "tools/call")
                    .count(),
                4
            );
            for message in messages.iter().filter(|m| m["method"] == "tools/call") {
                let meta = &message["params"]["_meta"];
                assert_eq!(meta.as_object().unwrap().len(), 6);
                assert_eq!(
                    meta["io.modelcontextprotocol/protocolVersion"],
                    "2026-07-28"
                );
                assert_eq!(
                    meta[format!("{}object", shell.context.meta_prefix)],
                    subject
                );
                assert_eq!(
                    meta[format!("{}config", shell.context.meta_prefix)],
                    json!({"own":true})
                );
                assert_eq!(meta[format!("{}revision", shell.context.meta_prefix)], 7);
                assert_eq!(message["params"]["name"], "list-machines.v1");
            }
        }
    }
}

// Drive the real MCP client, session pin, writer permit and timeout paths
// without a child process. Count only complete worker requests at the peer.
#[cfg(test)]
impl Runner {
    pub(crate) fn assignment_peer(
        &self,
        target: &str,
        fail_discovery: bool,
    ) -> Arc<std::sync::atomic::AtomicUsize> {
        let inner = &self.inner;
        let receipts = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let calls = receipts.clone();
        let shell = inner.shell.clone();
        self._runtime.block_on(async move {
            let (client,server)=tokio::io::duplex(65536);
            let (reader,writer)=tokio::io::split(client);
            tokio::spawn(async move {
                let (read,mut write)=tokio::io::split(server);
                let mut lines=BufReader::new(read).lines();
                while let Ok(Some(line))=lines.next_line().await {
                    let request:Value=serde_json::from_str(&line).unwrap();
                    let Some(id)=request.get("id") else {continue};
                    let Some(shell)=shell.upgrade() else {break};
                    let result=match request["method"].as_str().unwrap() {
                        "initialize"=>json!({"protocolVersion":request["params"]["protocolVersion"],
                            "capabilities":{},"serverInfo":{"name":"fixture","version":"1"}}),
                        "server/discover"=>{
                            if shell.trip("discovery-timeout") {
                                *shell.dispatch_fault.lock().unwrap() = Some("deadline-cancel");
                                continue;
                            }
                            if fail_discovery {json!({})} else {
                                let meta=&request["params"]["_meta"]["io.modelcontextprotocol/clientCapabilities"];
                                json!({"capabilities":{"extensions":meta["extensions"]}})
                            }
                        }
                        "tools/list"=>Value::Null,
                        "tools/call"=>{
                            calls.fetch_add(1,Ordering::SeqCst);
                            if shell.trip("timeout") {
                                *shell.dispatch_fault.lock().unwrap() = Some("deadline-cancel");
                                continue;
                            }
                            if shell.trip("malformed") {
                                Value::Null
                            } else {
                                let outcome = format!("{}outcome",shell.context.meta_prefix);
                                json!({"content":[],"isError":false,"_meta":{outcome:"succeeded"},
                                    "structuredContent":{"text":"done","clientTools":{"status":"not_reported","observations":[]}}})
                            }
                        }
                        _=>unreachable!(),
                    };
                    let reply=if result.is_null() {
                        let error=json!({"code":-32603,"message":"injected error"});
                        json!({"jsonrpc":"2.0","id":id,"error":error})
                    } else {json!({"jsonrpc":"2.0","id":id,"result":result})};
                    if write.write_all(format!("{reply}\n").as_bytes()).await.is_err(){break}
                }
            });
            let responses=Arc::new(Mutex::new(HashMap::new()));
            let transport=Wire {
                reader:BufReader::new(reader).lines(),
                writer:Arc::new(AsyncMutex::new(Some(writer))),
                responses:responses.clone(),
            };
            let service=().serve(transport).await.unwrap();
            let generation=inner.check(false).unwrap();
            let mut runs=inner.runs.lock().unwrap();
            let start=runs.reserve(target,generation).unwrap();
            let run=Arc::new(Run {
                instance:start.candidate.clone(),service,secret_resources:BTreeSet::new(),
                entries: RunEntries::new(inner.errors.clone(),inner.cleanup.clone()),
                group: Arc::new(ProcessGroup {
                    pid:0,
                    stopped:AtomicBool::new(false),
                    lifetime:Mutex::default(),
                    reported:Default::default(),
                }),
                responses,discovery:OnceCell::new(),setup:"fixture".into(),provider:None,url:None,
            });
            assert!(runs.publish(&start,run));
        });
        receipts
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn native_host_requires_macos_and_a_local_controller_before_spawn() {
        let local = "http://127.0.0.1:8888/mcp";
        assert!(native_host_supported("macos", local));
        assert!(!native_host_supported("linux", local));
        assert!(!native_host_supported(
            "macos",
            "http://controller.example:8888/mcp"
        ));
    }

    #[test]
    fn discover_call_parses_as_a_client_request() {
        assert!(
            serde_json::from_value::<ClientRequest>(
                json!({"method":"server/discover","params":{"_meta":{
                    "io.modelcontextprotocol/protocolVersion":"2026-07-28",
                    "io.modelcontextprotocol/clientCapabilities":{"extensions":{
                        "io.github.shrav-k.conduit/implementation-interface":{"revision":"v0"}
                    }}
                }}})
            )
            .is_ok()
        );
    }

    #[test]
    fn stored_computer_controls_lease_and_native_isolation() {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let context = crate::boundary::context(&repo).unwrap();
        for (value, secs) in [
            (None, 300),
            (Some("90s"), 90),
            (Some("2m"), 120),
            (Some("1h"), 3600),
        ] {
            let parent = tempfile::tempdir().unwrap();
            let store = parent.path().join("store");
            let open = || {
                Arc::new(Shell::open(&store, context.clone(), crate::Config::default()).unwrap())
            };
            let shell = open();
            let mut host = crate::local_machine(BTreeMap::new()).unwrap();
            host["name"] = json!("desk");
            if let Some(value) = value {
                host["lease"] = json!(value);
            }
            shell
                .submit(
                    json!({"kind":"first-start","machine":host}),
                    &crate::MissingExecutor,
                )
                .unwrap();
            drop(shell);

            let shell = open();
            let runner = Runner::for_test(&shell, "no-process".into()).unwrap();
            let current = || runner.inner.role.lock().unwrap().current();
            let lease = current();
            assert_eq!(lease.length, Duration::from_secs(secs));
            let due = secs / 3;
            assert_eq!(lease.renew_after(), Duration::from_secs(due));
            assert!(runner.test_renewal(due - 1, due - 1, true));
            assert_eq!(current().issued.elapsed, lease.issued.elapsed);
            assert!(runner.test_renewal(due, due, true));
            assert_eq!(
                current().issued.elapsed,
                lease.issued.elapsed + Duration::from_secs(due)
            );
            assert_eq!(current().length, lease.length);

            if value.is_none() {
                let mut state = shell.state().unwrap().as_ref().clone();
                let computer = state
                    .objects
                    .iter_mut()
                    .find(|o| o["kind"] == "Machine" && o["first_start"] == true)
                    .unwrap();
                computer.as_object_mut().unwrap().remove("lease");
                let host = crate::machine::Computer::stored(&state, &context).unwrap();
                assert_eq!(host.lease, Duration::from_secs(300));
                assert_eq!(host.isolation, "none");
                let mut bad = context.clone();
                bad.core_environment
                    .scopes
                    .get_mut("core")
                    .unwrap()
                    .contracts
                    .get_mut("computer.v1")
                    .unwrap()["spec"]["isolation"] = json!("container");
                assert!(
                    matches!(crate::machine::Computer::stored(&state, &bad), Err(reason) if reason.contains("CTR-019"))
                );
            }
        }
    }

    pub(crate) fn test_runner(parent: &Path) -> (Arc<Shell>, Runner) {
        let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let shell = Arc::new(crate::tests::package_store_tests::fixture_open(|| {
            Shell::open(
                &parent.join("store"),
                crate::boundary::context(&repo).unwrap(),
                crate::Config::default(),
            )
        }));
        let executable = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("conduit");
        let runner = Runner::for_test(&shell, executable).unwrap();
        (shell, runner)
    }

    pub(crate) fn exec_output(
        runner: &Runner,
        program: &Path,
        args: &[String],
        cwd: &Path,
        env: &BTreeMap<String, String>,
    ) -> String {
        runner._runtime.block_on(async {
            let (mut child, group, _) = runner
                .inner
                .spawn(
                    program,
                    args,
                    cwd,
                    env,
                    ("test-exec", None, Launch::ScriptedPeer),
                    SpawnMode::Standard,
                )
                .unwrap();
            child.stdin.take();
            use tokio::io::AsyncReadExt;
            let mut bytes = String::new();
            crate::wait_support::future(
                "exec child output EOF",
                crate::wait_support::HANG,
                child.stdout.take().unwrap().read_to_string(&mut bytes),
            )
            .await
            .unwrap();
            group.stop();
            crate::wait_support::async_child(
                "exec child to exit after group stop",
                crate::wait_support::HANG,
                &mut child,
            )
            .await;
            bytes
        })
    }

    pub(crate) fn installed_command_state(
        item: &Value,
        original: &str,
        files: BTreeMap<String, Member>,
    ) -> conduit_controller::State {
        use conduit_controller::packages::{Project, Snapshot, SnapshotSource};
        let mut state = conduit_controller::State::default();
        let relative = original.contains('/') && !Path::new(original).is_absolute();
        let digest = conduit_controller::packages::bytes_digest(b"installed command test");
        state.objects.push(json!({"id":"subject","resolved_implementations":{"op":{"item":item,"selection":"example.test/provider#worker","scope":"snapshot-0"}},"held":{"contexts":{"snapshot-0":{"relative_programs":if relative {vec!["worker"]} else {vec![]},"version":"1.0.0","digest":digest}}}}));
        state.installed_packages.push(InstalledPackage {
            package: Snapshot {
                source: SnapshotSource::PreinstalledSnapshot,
                address: "example.test/provider".into(),
                version: "1.0.0".into(),
                digest: digest.clone(),
                project: Project {
                    manifest: Some(json!({"implementations":{"worker":{"command":[original]}}})),
                    documents: vec![],
                    directory: None,
                },
            },
            files,
            programs: BTreeMap::new(),
        });
        state
    }

    pub(crate) fn installed_program(
        runner: &Runner,
        item: &Value,
        state: &conduit_controller::State,
    ) -> Result<(PathBuf, Vec<String>)> {
        runner.inner.command(item, "subject", state)
    }

    // Restore permissions even when an assertion unwinds, before TempDir removes the tree.
    pub(crate) struct WritablePrograms(pub PathBuf);
    impl Drop for WritablePrograms {
        fn drop(&mut self) {
            fn writable(path: &Path) {
                let Ok(metadata) = fs::symlink_metadata(path) else {
                    return;
                };
                if metadata.is_dir() {
                    let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o700));
                    if let Ok(entries) = fs::read_dir(path) {
                        for entry in entries.flatten() {
                            writable(&entry.path());
                        }
                    }
                } else if metadata.is_file() {
                    let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
                }
            }
            writable(&self.0);
        }
    }

    #[test]
    fn installed_bare_command_uses_permitted_path_not_package_files() {
        let parent = tempfile::tempdir().unwrap();
        let (_shell, runner) = test_runner(parent.path());
        let bin = parent.path().join("permitted-bin");
        fs::create_dir(&bin).unwrap();
        std::os::unix::fs::symlink("/bin/sh", bin.join("sh")).unwrap();
        let item = json!({"command":["sh","-c","printf permitted-path"]});
        let state = installed_command_state(
            &item,
            "sh",
            BTreeMap::from([(
                "sh".into(),
                Member::File {
                    bytes: b"#!/bin/sh\nprintf package-local".to_vec(),
                    mode: 0o755,
                },
            )]),
        );
        let (program, args) = runner.inner.command(&item, "subject", &state).unwrap();
        assert_eq!(program, Path::new("sh"));
        assert_eq!(
            exec_output(
                &runner,
                &program,
                &args,
                parent.path(),
                &BTreeMap::from([("PATH".into(), bin.to_str().unwrap().into()),])
            ),
            "permitted-path"
        );
        assert_eq!(
            fs::read_dir(parent.path().join("store/programs"))
                .unwrap()
                .count(),
            0
        );
    }

    #[test]
    fn installed_relative_command_executes_through_parent_symlink_target() {
        let parent = tempfile::tempdir().unwrap();
        let _writable = WritablePrograms(parent.path().join("store/programs"));
        let (_shell, runner) = test_runner(parent.path());
        let item = json!({"command":["/old-install/bin/worker"]});
        let mut state = installed_command_state(
            &item,
            "./bin/worker",
            BTreeMap::from([
                ("bin".into(), Member::Directory),
                (
                    "bin/worker".into(),
                    Member::Link {
                        target: "bin/../lib/worker".into(),
                    },
                ),
                ("lib".into(), Member::Directory),
                (
                    "lib/worker".into(),
                    Member::File {
                        bytes: b"#!/bin/sh\nprintf installed-link".to_vec(),
                        mode: 0o755,
                    },
                ),
            ]),
        );
        let (program, args) = runner.inner.command(&item, "subject", &state).unwrap();
        assert_eq!(
            exec_output(&runner, &program, &args, parent.path(), &BTreeMap::new()),
            "installed-link"
        );
        // A parent component after another link follows that link before traversal.
        state.installed_packages[0].files.insert(
            "bin/through".into(),
            Member::Link {
                target: "lib/inner".into(),
            },
        );
        state.installed_packages[0]
            .files
            .insert("lib/inner".into(), Member::Directory);
        state.installed_packages[0].files.insert(
            "bin/worker".into(),
            Member::Link {
                target: "bin/through/../worker".into(),
            },
        );
        let (program, args) = runner.inner.command(&item, "subject", &state).unwrap();
        assert_eq!(
            exec_output(&runner, &program, &args, parent.path(), &BTreeMap::new()),
            "installed-link"
        );
        // The final executable must still be inside the installed package.
        fs::write(parent.path().join("store/outside-worker"), b"outside").unwrap();
        state.installed_packages[0].files.insert(
            "bin/worker".into(),
            Member::Link {
                target: "../../outside-worker".into(),
            },
        );
        assert!(
            runner
                .inner
                .command(&item, "subject", &state)
                .unwrap_err()
                .contains("outside installed files")
        );
    }

    fn exec_package_arguments(item: &Value) -> String {
        let parent = tempfile::tempdir().unwrap();
        let (_shell, runner) = test_runner(parent.path());
        let mut args = vec![
            "-c".into(),
            "printf '%s\\n' \"$@\"".into(),
            "test-argv".into(),
        ];
        args.extend(package_arguments(item, &json!({})).unwrap());
        exec_output(
            &runner,
            Path::new("/bin/sh"),
            &args,
            parent.path(),
            &BTreeMap::new(),
        )
    }

    #[test]
    fn fixed_positional_argument_needs_no_value_hint() {
        assert_eq!(
            exec_package_arguments(&json!({"package":{"packageArguments":[
                {"type":"positional","value":"serve","isRequired":true},
                {"type":"positional","value":""}
            ]}})),
            "serve\n\n"
        );
    }

    #[test]
    fn fixed_argument_substitutes_declared_variables_once_and_preserves_unresolved() {
        assert_eq!(
            exec_package_arguments(&json!({"package":{"packageArguments":[
                {"type":"named","name":"--endpoint","value":"https://{tenant}.example.com/{unknown}/{tenant}/{region}/{unset}","variables":{
                    "tenant":{"value":"acme"},"region":{"default":"west"},"unset":{}
                }},
                {"type":"positional","valueHint":"once","value":"{a}/{b}","variables":{"a":{"value":"{b}"},"b":{"value":"literal"}}},
                {"type":"positional","valueHint":"unresolved","value":"{untouched}"}
            ]}})),
            "--endpoint\nhttps://acme.example.com/{unknown}/acme/west/{unset}\n{b}/literal\n{untouched}\n"
        );
    }

    #[test]
    fn package_environment_values_defaults_and_precedence_at_exec() {
        let parent = tempfile::tempdir().unwrap();
        let (_shell, runner) = test_runner(parent.path());
        let item = json!({"package":{"environmentVariables":[
            {"name":"LOG_LEVEL","value":"warn"},
            {"name":"MODE","default":"quiet"},
            {"name":"BOUND","default":"unbound"},
            {"name":"SECRET","default":"unbound","isRequired":true},
            {"name":"HOME","value":"/package-home"},
            {"name":"CONDUIT_URL","value":"package-url"},
            {"name":"ENDPOINT","value":"https://{tenant}.example.com/{unknown}","variables":{"tenant":{"value":"acme"}}},
            {"name":"OMITTED"}
        ]}});
        let inputs = json!({"environment":{"BOUND":"configured","SECRET":"public","CONDUIT_URL":"configured-url"},"secrets":{"environment":{"SECRET":"synthetic-secret"}}});
        let identity = BTreeMap::from([("CONDUIT_URL".into(), "identity-url".into())]);
        let env = run_environment(
            BTreeMap::from([
                ("HOME".into(), "/inherited-home".into()),
                ("GITHUB_TOKEN".into(), "synthetic-test-sentinel".into()),
            ])
            .into_iter(),
            &[],
            &item,
            &inputs,
            &identity,
        )
        .unwrap();
        let output = exec_output(&runner, Path::new("/usr/bin/env"), &[], parent.path(), &env);
        let actual = output
            .lines()
            .map(|line| {
                let (name, value) = line.split_once('=').unwrap();
                (name.to_owned(), value.to_owned())
            })
            .collect::<BTreeMap<_, _>>();
        assert_eq!(
            actual,
            BTreeMap::from([
                ("LOG_LEVEL".into(), "warn".into()),
                ("MODE".into(), "quiet".into()),
                ("BOUND".into(), "configured".into()),
                ("SECRET".into(), "synthetic-secret".into()),
                ("HOME".into(), "/package-home".into()),
                ("CONDUIT_URL".into(), "identity-url".into()),
                (
                    "ENDPOINT".into(),
                    "https://acme.example.com/{unknown}".into()
                ),
            ])
        );
    }

    #[test]
    fn login_directory_reaches_each_agent_run() {
        let temp = tempfile::tempdir().unwrap();
        let (shell, _runner) = test_runner(temp.path());
        let login_id = "00000000-0000-4000-8000-000000000001";
        let agent_ids = [
            "00000000-0000-4000-8000-000000000002",
            "00000000-0000-4000-8000-000000000003",
        ];
        let directories = {
            let writer = shell.writer.lock().unwrap();
            let mut memory = writer.store.take().unwrap();
            Arc::make_mut(&mut memory.state).objects.extend([
                json!({"id":login_id,"kind":"Resource","name":"login"}),
                json!({"id":agent_ids[0],"kind":"Agent","name":"agent-a"}),
                json!({"id":agent_ids[1],"kind":"Agent","name":"agent-b"}),
            ]);
            writer
                .store
                .write_state(&memory.state, &memory.output_times)
                .unwrap();
            writer.store.remember(memory);
            writer.store.directory.join("objects")
        };
        let state = &conduit_controller::run_variables()["homeDirVariable"];
        let isolation = &conduit_controller::run_variables()["isolationVariable"];
        let inherited = BTreeMap::from([
            (isolation.to_lowercase(), "container".to_owned()),
            (isolation.clone(), "vm".to_owned()),
            ("LOGIN_DIRECTORY".to_owned(), "inherited-login".to_owned()),
            (state.clone(), "inherited-state".to_owned()),
            ("EXPLICIT".to_owned(), "allowed".to_owned()),
        ]);
        let pass: Vec<_> = inherited.keys().cloned().collect();
        let item = json!({"package":{"environmentVariables":[{"name":"LOGIN_DIRECTORY","isRequired":true},{"name":isolation.to_lowercase(),"default":"container"}]}});
        for agent in agent_ids {
            let run = prepare_run_environments(
                &shell,
                agent,
                &mut json!({"item":item,"loginDirectories":{"LOGIN_DIRECTORY":login_id}}),
                inherited.clone().into_iter(),
                &pass,
                BTreeMap::new(),
                &crate::machine::Computer::stored(&shell.state().unwrap(), &shell.context)
                    .unwrap()
                    .isolation,
            )
            .expect("the login directory fills the required variable");
            assert_eq!(
                Path::new(&run.object["LOGIN_DIRECTORY"]),
                directories.join(login_id)
            );
            assert_eq!(run.object[isolation], "none");
            assert!(!run.object.contains_key(&isolation.to_lowercase()));
            assert_eq!(Path::new(&run.object[state]), directories.join(agent));
            assert_eq!(
                run.helper,
                BTreeMap::from([("EXPLICIT".into(), "allowed".into())])
            );
        }
    }

    #[test]
    fn state_directory_wins_at_exec_over_pass_list_and_package_defaults() {
        let parent = tempfile::tempdir().unwrap();
        let (_shell, runner) = test_runner(parent.path());
        let name = &conduit_controller::run_variables()["homeDirVariable"];
        let controller_value = parent
            .path()
            .join("object-state")
            .to_string_lossy()
            .into_owned();
        for declaration in [
            json!({"name":name,"default":"wrong-package-directory"}),
            json!({"name":name.to_lowercase(),"isRequired":true}),
        ] {
            let env = run_environment(
                BTreeMap::from([(name.clone(), "wrong-inherited-directory".into())]).into_iter(),
                std::slice::from_ref(name),
                &json!({"package":{"environmentVariables":[declaration]}}),
                &json!({}),
                &BTreeMap::from([(name.clone(), controller_value.clone())]),
            )
            .unwrap();
            let output = exec_output(&runner, Path::new("/usr/bin/env"), &[], parent.path(), &env);
            assert_eq!(output, format!("{name}={controller_value}\n"));
        }
    }

    #[test]
    fn exact_environment_precedence_and_argument_binding() {
        let inherited = BTreeMap::from([
            ("HOME".into(), "/home/test".into()),
            ("PATH".into(), "() shell function".into()),
            ("GITHUB_TOKEN".into(), "synthetic-test-sentinel".into()),
            ("EXPLICIT".into(), "allowed".into()),
            ("CONDUIT_URL".into(), "wrong".into()),
        ]);
        let identity = BTreeMap::from([
            ("CONDUIT_URL".into(), "http://127.0.0.1:3000/mcp".into()),
            ("CONDUIT_IDENTITY_DIR".into(), "/private/test".into()),
        ]);
        let env=run_environment(inherited.into_iter(), &["EXPLICIT".into(),"CONDUIT_URL".into()], &Value::Null, &json!({"environment":{"HOME":"bound-home","CONDUIT_URL":"also-wrong"},"secrets":{"environment":{"SECRET":"synthetic-secret"}}}), &identity).unwrap();
        assert_eq!(
            env,
            BTreeMap::from([
                ("HOME".into(), "bound-home".into()),
                ("EXPLICIT".into(), "allowed".into()),
                ("SECRET".into(), "synthetic-secret".into()),
                ("CONDUIT_URL".into(), "http://127.0.0.1:3000/mcp".into()),
                ("CONDUIT_IDENTITY_DIR".into(), "/private/test".into())
            ])
        );
        let item = json!({"package":{"packageArguments":[{"type":"positional","valueHint":"root","isRequired":true},{"type":"named","name":"--label","default":"default"}],"runtimeArguments":[{"type":"named","name":"--must-not-pass","value":"x"}]}});
        assert_eq!(
            package_arguments(&item, &json!({"packageArguments":{"root":"/held-root"}})).unwrap(),
            vec!["/held-root", "--label", "default"]
        );
    }
    #[test]
    fn exec_boundary_passes_exact_environment() {
        let parent = tempfile::tempdir().unwrap();
        let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let shell = Arc::new(
            Shell::open(
                &parent.path().join("store"),
                crate::boundary::context(&repo).unwrap(),
                crate::Config::default(),
            )
            .unwrap(),
        );
        let executable = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("conduit");
        let runner = Runner::for_test(&shell, executable).unwrap();
        let env = BTreeMap::from([
            ("HOME".into(), "/test-home".into()),
            ("SYNTHETIC_BOUND".into(), "test-value".into()),
        ]);
        let output = runner._runtime.block_on(async {
            let (mut child, group, _) = runner
                .inner
                .spawn(
                    Path::new("/usr/bin/env"),
                    &[],
                    parent.path(),
                    &env,
                    ("test-environment", None, Launch::ScriptedPeer),
                    SpawnMode::Standard,
                )
                .unwrap();
            child.stdin.take();
            use tokio::io::AsyncReadExt;
            let mut bytes = String::new();
            child
                .stdout
                .take()
                .unwrap()
                .read_to_string(&mut bytes)
                .await
                .unwrap();
            group.stop();
            let _ = child.wait().await;
            bytes
        });
        let actual = output
            .lines()
            .map(|s| {
                let (k, v) = s.split_once('=').unwrap();
                (k.to_owned(), v.to_owned())
            })
            .collect::<BTreeMap<_, _>>();
        assert_eq!(actual, env);
    }
    #[test]
    fn run_cleanup_keeps_outside_entries_when_the_store_ancestor_is_replaced() {
        let parent = tempfile::tempdir().unwrap();
        let (shell, runner) = test_runner(parent.path());
        let directory = runner.inner.directory.clone();
        let name = Uuid::new_v4().to_string();
        let own = directory.join("work").join(&name);
        fs::create_dir(&own).unwrap();
        fs::write(own.join("marker"), b"own").unwrap();
        let entries = RunEntries::new(runner.inner.errors.clone(), runner.inner.cleanup.clone());
        entries.add(own);
        let outside = parent.path().join("outside");
        let protected = outside.join("work").join(&name).join("marker");
        fs::create_dir_all(protected.parent().unwrap()).unwrap();
        fs::write(&protected, b"outside").unwrap();
        fs::rename(&directory, parent.path().join("held-store")).unwrap();
        std::os::unix::fs::symlink(&outside, &directory).unwrap();
        entries.remove();
        assert!(
            protected.exists(),
            "run cleanup followed the replaced store ancestor"
        );
        assert_eq!(fs::read(protected).unwrap(), b"outside");
        drop((runner, shell));
    }

    #[test]
    fn run_cleanup_keeps_another_runs_directory_at_the_old_name() {
        let parent = tempfile::tempdir().unwrap();
        let (_shell, runner) = test_runner(parent.path());
        let work = runner.inner.directory.join("work");
        let own = work.join(Uuid::new_v4().to_string());
        let live = work.join(Uuid::new_v4().to_string());
        fs::create_dir(&own).unwrap();
        fs::create_dir(&live).unwrap();
        fs::write(live.join("marker"), b"live run").unwrap();
        let entries = RunEntries::new(runner.inner.errors.clone(), runner.inner.cleanup.clone());
        entries.add(own.clone());
        fs::rename(&own, work.join("ended-run")).unwrap();
        fs::rename(&live, &own).unwrap();
        entries.remove();
        assert!(
            own.join("marker").exists(),
            "run cleanup removed another run's replacement directory"
        );
        assert_eq!(fs::read(own.join("marker")).unwrap(), b"live run");
    }

    #[test]
    fn a_failed_start_leaves_none_of_its_entries() {
        let parent = tempfile::tempdir().unwrap();
        let directory = parent.path().join("store");
        let _writable = WritablePrograms(directory.join("programs"));
        let item = json!({"command":["./bin/worker"]});
        // Kept by digest, as order 312's tests keep one: its archive in the store.
        let archive = {
            let gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
            let mut tar = tar::Builder::new(gzip);
            let script = b"#!/bin/sh\nexit 0\n";
            let mut header = tar::Header::new_ustar();
            header.set_mode(0o755);
            header.set_uid(0);
            header.set_gid(0);
            header.set_mtime(0);
            header.set_size(script.len() as u64);
            tar.append_data(&mut header, "bin/worker", script.as_slice())
                .unwrap();
            tar.into_inner().unwrap().finish().unwrap()
        };
        let digest = conduit_controller::packages::bytes_digest(&archive);
        let mut state = installed_command_state(
            &item,
            "./bin/worker",
            crate::boundary::archive_metadata::unpack(&archive).unwrap(),
        );
        state.installed_packages[0].package.digest = digest.clone();
        state.objects[0]["held"]["contexts"]["snapshot-0"]["digest"] = json!(digest);
        let subject = Uuid::new_v4().to_string();
        state.objects[0]["id"] = json!(subject);
        {
            let store = crate::store_checks::open_store(&directory).unwrap();
            store
                .write(&crate::store::Stored {
                    format: crate::store_checks::selected().1.format,
                    epoch: 1,
                    state,
                    output_times: BTreeMap::new(),
                })
                .unwrap();
        }
        let kept = directory
            .join("packages")
            .join(digest.strip_prefix("sha256:").unwrap());
        fs::create_dir_all(kept.parent().unwrap()).unwrap();
        fs::set_permissions(kept.parent().unwrap(), fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(&kept, &archive).unwrap();
        fs::set_permissions(&kept, fs::Permissions::from_mode(0o600)).unwrap();
        let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let shell = Arc::new(
            Shell::open(
                &directory,
                crate::boundary::context(&repo).unwrap(),
                crate::Config::default(),
            )
            .unwrap(),
        );
        let runner = Runner::for_test(&shell, parent.path().join("missing-guard")).unwrap();
        let result = runner.inner.handle.block_on(runner.inner.start(
            json!({"subject":subject,"invocation":"failed-start","inputs":{"item":item}}),
            BTreeMap::new(),
        ));
        assert!(matches!(result, Err(error) if error == "guard spawn failed"));
        assert_eq!(
            fs::read_dir(directory.join("work")).unwrap().count(),
            0,
            "failed start left work"
        );
        // Order 312: the digest's shared copy is no run's entry and stays.
        assert!(
            !fs::read_dir(directory.join("programs"))
                .unwrap()
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .any(|name| Uuid::parse_str(&name).is_ok_and(|id| id.to_string() == name)),
            "failed start left programs"
        );
        assert_eq!(
            fs::read(&kept).unwrap(),
            archive,
            "the kept archive must stay"
        );
    }

    #[test]
    fn relative_command_uses_installed_bytes_and_keeps_their_mode() {
        use conduit_controller::packages::{Project, Snapshot, SnapshotSource};
        let parent = tempfile::tempdir().unwrap();
        let _writable = WritablePrograms(parent.path().join("store/programs"));
        let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let shell = Arc::new(
            Shell::open(
                &parent.path().join("store"),
                crate::boundary::context(&repo).unwrap(),
                crate::Config::default(),
            )
            .unwrap(),
        );
        let runner = Runner::for_test(&shell, PathBuf::from("unused-no-process-started")).unwrap();
        let item =
            json!({"command":["/must-not-execute-from-the-old-install/bin/worker","literal"]});
        let digest = conduit_controller::packages::bytes_digest(b"installed command test");
        let mut state = conduit_controller::State::default();
        state.objects.push(json!({"id":"subject","resolved_implementations":{"op":{"item":item,"selection":"example.test/provider#worker","scope":"snapshot-0"}},"held":{"contexts":{"snapshot-0":{"relative_programs":["worker"],"version":"1.0.0","digest":digest}}}}));
        state.installed_packages.push(InstalledPackage {
            package: Snapshot { source:SnapshotSource::PreinstalledSnapshot,address:"example.test/provider".into(),version:"1.0.0".into(),digest:digest.clone(),project:Project { manifest:Some(json!({"implementations":{"worker":{"command":["./bin/worker","literal"]}}})),documents:vec![],directory:None } },
            files:BTreeMap::from([("bin".into(),Member::Directory),("bin/worker".into(),Member::File {bytes:b"installed test bytes".to_vec(),mode:0o755})]),
            programs: BTreeMap::new(),
        });
        let mut other_release = state.installed_packages[0].clone();
        other_release.package.version = "2.0.0".into();
        other_release.package.digest = conduit_controller::packages::bytes_digest(b"other release");
        other_release.files.insert(
            "bin/worker".into(),
            Member::File {
                bytes: b"wrong release".to_vec(),
                mode: 0o755,
            },
        );
        state.installed_packages.insert(0, other_release);
        let (program, args) = runner.inner.command(&item, "subject", &state).unwrap();
        assert!(program.starts_with(parent.path().join("store/programs")));
        assert_eq!(fs::read(&program).unwrap(), b"installed test bytes");
        assert_eq!(
            fs::metadata(&program).unwrap().permissions().mode() & 0o777,
            0o555
        );
        assert_eq!(args, vec!["literal"]);
        let root = program.parent().unwrap().parent().unwrap();
        assert_eq!(
            fs::read(program_path(root, "bin/../bin/worker").unwrap()).unwrap(),
            b"installed test bytes"
        );
        assert!(program_path(root, "../outside").is_err());
        state.installed_packages.clear();
        assert!(
            runner
                .inner
                .command(&item, "subject", &state)
                .unwrap_err()
                .contains("no installed package files")
        );
    }
}
