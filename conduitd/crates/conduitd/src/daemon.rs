//! Controller startup and the serving lifecycle shared by the two programs.
use crate::{MissingExecutor, Result, Shell, boundary, runner::Runner, user_config};
use crate::{
    daemon_config::{self, Configuration},
    store,
};
use serde_json::{Value, json};
use std::{
    fs,
    io::{self, Write},
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::Arc,
};

const HELP: &str = "Conduit controller. Usage: conduitd COMMAND [ARGUMENTS]

conduitd controller init [--config FILE]
  Found a new installation at the console. Requires a console-v1 signer (CNF-002).
conduitd confirmer recover [--config FILE]
  Recover at the controller console with a console-v1 signer (CNF-008).
conduitd run [--config FILE]
  Serve admitted clients on the private socket and Instances on the fixed MCP address.
  SIGTERM or Ctrl-C stops gracefully; a second signal ends the grace period immediately.
conduitd --help
  Show commands without opening a store.
conduitd --version
  Show the crate version and build commit. Uncommitted changes are omitted.

On macOS the default file is ~/Library/Application Support/Conduit/conduitd.yaml.
Elsewhere --config FILE is required. Required keys: role, machine.name, store, storeDirectory,
secretsDirectory. This build accepts role: controller, and store: file or store: sqlite;
run refuses a store of the other kind, or a folder holding both (D-36).
Optional keys: machine.type, machine.platform, machine.lease, identity, listen.local,
runner.callTimeoutSeconds (120), runner.initializeTimeoutSeconds (30),
runner.guardAskTimeoutSeconds (30),
runner.outputCapBytes (67108864), runner.outputAgeSeconds (604800),
runner.passEnvironment ([]), stop.gracePeriodSeconds (30).";

// A program built with test targets carries the test store's selector and read-back.
const CHECKS: &str = if cfg!(feature = "store-checks") {
    " (store-checks)"
} else {
    ""
};

pub fn client_version_line() -> String {
    format!(
        "conduit {} (commit {}){CHECKS}",
        env!("CARGO_PKG_VERSION"),
        env!("CLI_GIT_COMMIT")
    )
}

pub fn version_line() -> String {
    format!(
        "conduitd {} (commit {}){CHECKS}",
        env!("CARGO_PKG_VERSION"),
        env!("CLI_GIT_COMMIT")
    )
}

pub fn main_entry(arguments: &[String]) -> Result<()> {
    if arguments.is_empty() || arguments == ["--help"] {
        println!("{HELP}");
        return Ok(());
    }
    if arguments == ["--version"] {
        println!("{}", version_line());
        return Ok(());
    }
    let recovery = matches!(arguments,[command,verb,..] if command=="confirmer" && verb=="recover");
    let (initialize, rest) = match arguments {
        [_, _, rest @ ..] if recovery => (false, rest),
        [command, verb, rest @ ..] if command == "controller" && verb == "init" => (true, rest),
        [command, rest @ ..] if command == "controller" => {
            if rest == ["--help"] {
                println!("{HELP}");
                return Ok(());
            }
            return Err("controller needs a verb; this build has init; run conduitd --help (D-32); nothing changed".into());
        }
        [command, rest @ ..] if command == "run" => (false, rest),
        [command, ..] => {
            return Err(format!(
                "unknown command {command:?}; run conduitd --help for commands"
            ));
        }
        [] => unreachable!(),
    };
    if rest == ["--help"] {
        println!("{HELP}");
        return Ok(());
    }
    let mut file = None;
    let mut options = rest.iter();
    while let Some(option) = options.next() {
        if option != "--config" {
            return Err(format!(
                "unknown argument {option:?}; accepted arguments: --config FILE; nothing changed"
            ));
        }
        if file.is_some() {
            return Err("--config was given more than once; expected one configuration file; nothing changed".into());
        }
        file = Some(PathBuf::from(
            options
                .next()
                .ok_or("--config needs FILE; nothing changed")?,
        ));
    }
    let file = file.map(Ok).unwrap_or_else(daemon_config::default_file)?;
    let config = Configuration::read(&file)?;
    if recovery {
        recover(config, &file)
    } else if initialize {
        init(config)
    } else {
        run(config, &file)
    }
}

pub(crate) fn new_store(directory: &Path) -> Result<()> {
    let refusal = |why: &str| format!("{} {why}; nothing changed", directory.display());
    if store::exists(directory) {
        return Err(refusal(
            "already holds a store; controller init makes a new store only, generating its trust domain (D-33); serve it with conduitd run or name another storeDirectory",
        ));
    }
    match fs::symlink_metadata(directory) {
        Ok(metadata) if metadata.is_dir() => {
            let mut entries = fs::read_dir(directory)
                .map_err(|e| {
                    refusal(&format!(
                        "cannot be inspected: {e} (D-36); make it readable or name another folder"
                    ))
                })?
                .map(|entry| entry.map(|entry| entry.file_name().to_string_lossy().into_owned()))
                .collect::<std::io::Result<Vec<_>>>()
                .map_err(|e| {
                    refusal(&format!(
                        "cannot be inspected: {e} (D-36); make it readable or name another folder"
                    ))
                })?;
            entries.sort();
            entries.truncate(5);
            if !entries.is_empty() {
                return Err(refusal(&format!(
                    "is not empty and holds no store (found: {}) (D-33); move it aside or name an empty folder",
                    entries.join(", ")
                )));
            }
            if metadata.permissions().mode() & 0o777 != 0o700 {
                let found = metadata.permissions().mode() & 0o7777;
                return Err(refusal(&format!(
                    "has mode {found:04o}; a store directory must have mode 0700 (D-36); run chmod 700 on it or name another folder",
                )));
            }
        }
        Ok(_) => {
            return Err(refusal(
                "is not a real directory; controller init needs a missing or empty directory (D-36); name another storeDirectory",
            ));
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(e) => {
            return Err(refusal(&format!(
                "cannot be inspected: {e} (D-36); make it readable or name another folder"
            )));
        }
    }
    if directory.parent().is_none_or(|parent| !parent.is_dir()) {
        return Err(refusal(
            "has no existing parent directory; create the parent before controller init (D-36)",
        ));
    }
    #[cfg(target_os = "macos")]
    crate::client_api::platform(directory)?;
    Ok(())
}

// Check the open object. Refuse extended ACLs, including inherited defaults.
#[cfg(target_os = "linux")]
fn private_acl(file: &std::fs::File) -> bool {
    use std::os::fd::AsRawFd;
    [c"system.posix_acl_access", c"system.posix_acl_default"]
        .iter()
        .all(|name| {
            // SAFETY: a zero-size query writes no bytes.
            (unsafe { libc::fgetxattr(file.as_raw_fd(), name.as_ptr(), std::ptr::null_mut(), 0) })
                == -1
                && matches!(
                    std::io::Error::last_os_error().raw_os_error(),
                    Some(libc::ENODATA | libc::ENOTSUP)
                )
        })
}

#[cfg(target_os = "macos")]
fn private_acl(file: &std::fs::File) -> bool {
    use std::{ffi::c_void, os::fd::AsRawFd};
    unsafe extern "C" {
        fn acl_get_fd_np(fd: i32, kind: i32) -> *mut c_void;
        fn acl_get_entry(acl: *mut c_void, index: i32, entry: *mut *mut c_void) -> i32;
        fn acl_free(acl: *mut c_void) -> i32;
    }
    // SAFETY: the descriptor stays open. Release the returned ACL exactly once.
    unsafe {
        let acl = acl_get_fd_np(file.as_raw_fd(), 0x100); // ACL_TYPE_EXTENDED
        if acl.is_null() {
            return std::io::Error::last_os_error().raw_os_error() == Some(libc::ENOENT);
        }
        let mut entry = std::ptr::null_mut();
        let empty = acl_get_entry(acl, 0, &mut entry) == -1
            && std::io::Error::last_os_error().raw_os_error() == Some(libc::EINVAL);
        acl_free(acl);
        empty
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn private_acl(_: &std::fs::File) -> bool {
    false
}

pub(crate) fn secrets(directory: &Path, create: bool) -> Result<fs::File> {
    open_secrets(directory, create)?.ok_or_else(|| format!(
        "secretsDirectory {} is missing (D-36). Please create it as a private directory with mode 0700. Startup stopped and nothing changed",
        directory.display()
    ))
}

// Init can inspect an uncreated directory without making it. Walk every
// existing component with NOFOLLOW even when the final entry is absent.
fn open_secrets(directory: &Path, create: bool) -> Result<Option<fs::File>> {
    use rustix::fs::{Mode, OFlags, open, openat};
    let failure = |cause: &str| {
        format!(
            "secretsDirectory {}: {cause}. Expected a real directory with mode 0700 owned by the running user and no extended ACL (D-36). Remove links and create it privately. Startup stopped and nothing changed",
            directory.display()
        )
    };
    let flags =
        OFlags::RDONLY | OFlags::CLOEXEC | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::NONBLOCK;
    let mut dir = fs::File::from(
        open("/", flags, Mode::empty()).map_err(|_| failure("cannot open filesystem root"))?,
    );
    if !directory.is_absolute() {
        return Err(failure("expected an absolute path"));
    }
    for component in directory.components().skip(1) {
        let std::path::Component::Normal(name) = component else {
            return Err(failure("invalid directory component"));
        };
        let mut opened = openat(&dir, name, flags, Mode::empty());
        if matches!(opened, Err(rustix::io::Errno::NOENT)) {
            if !create {
                return Ok(None);
            }
            // A new component is exactly 0700 before the walk goes on, even under a setgid parent.
            let entry = std::ffi::CString::new(name.as_encoded_bytes())
                .map_err(|_| failure("invalid directory component"))?;
            opened = match crate::store::exact_directory_at(&dir, &entry, 0o700) {
                Ok(Some(created)) => Ok(created.into()),
                Ok(None) => openat(&dir, name, flags, Mode::empty()),
                Err(e) => {
                    return Err(failure(&format!(
                        "cannot create a directory with mode 0700 ({e})"
                    )));
                }
            };
        }
        dir = fs::File::from(opened.map_err(|_| {
            let kind = match rustix::fs::statat(&dir, name, rustix::fs::AtFlags::SYMLINK_NOFOLLOW) {
                Ok(m)
                    if rustix::fs::FileType::from_raw_mode(m.st_mode)
                        == rustix::fs::FileType::Symlink =>
                {
                    "found a symbolic link"
                }
                Ok(_) => "found a file or inaccessible directory",
                _ => "cannot open a directory",
            };
            failure(kind)
        })?);
    }
    let m = dir
        .metadata()
        .map_err(|_| failure("cannot inspect a directory"))?;
    if !m.is_dir()
        || m.mode() & 0o7777 != 0o700
        || m.uid() != rustix::process::geteuid().as_raw()
        || !private_acl(&dir)
    {
        return Err(failure(&format!(
            "found a directory with mode {:04o}, owner {} or an unsafe ACL",
            m.mode() & 0o7777,
            m.uid()
        )));
    }
    Ok(Some(dir))
}

// CNF-002 and CNF-008 require console-v1 from the installed signer.
// Test ceremonies drive the writer with verified possession and synthetic
// signatures. There is no unsigned production fallback or token bootstrap.
fn init(config: Configuration) -> Result<()> {
    if config.identity.is_some() {
        return Err("the trust domain is generated at first start (D-33); remove `identity:` before controller init; nothing changed".into());
    }
    let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    config.machine_report(&boundary::context(&repository)?)?;
    new_store(&config.store_directory)?;
    open_secrets(&config.secrets_directory, false)?;
    Err("CNF-002: the installed confirmer does not yet support console-v1 founding. No store, admission or recovery codes were created.".into())
}

fn recover(config: Configuration, file: &Path) -> Result<()> {
    store::refuse_other_kind(&config.store_directory, config.store, file)?;
    if !store::exists(&config.store_directory) {
        return Err("CNF-008: recovery requires an initialized store. No code was spent.".into());
    }
    Err("CNF-008: the installed confirmer does not yet support console-v1 recovery. No code was spent.".into())
}

/// Both programs must check the same private evidence before opening a writer.
pub fn preflight_role(store: &Path) -> Result<PathBuf> {
    check_role(&store::read_committed(store)?)
}

fn check_role(stored: &store::Stored) -> Result<PathBuf> {
    let config = user_config::directory().map_err(|error| {
        let domain = stored
            .state
            .core_status()
            .and_then(|status| status["trustDomain"].as_str());
        crate::machine::Fence::location_error(domain, &error)
    })?;
    Runner::preflight(stored, &config)?;
    Ok(config)
}

fn run(config: Configuration, file: &Path) -> Result<()> {
    let directory = &config.store_directory;
    if !store::exists(directory) {
        return Err(format!(
            "{} holds no store; conduitd run never makes one, controller init does (D-33); {}; nothing changed",
            directory.display(),
            crate::initialization_advice(directory)
        ));
    }
    store::refuse_other_kind(directory, config.store, file)?;
    crate::client_api::platform(directory)?;
    run_controller(config)
}

fn run_controller(mut config: Configuration) -> Result<()> {
    let directory = &config.store_directory;
    let secrets = secrets(&config.secrets_directory, false)?;
    let identity_path = directory.join("controller-id");
    let pin = config.identity.as_deref().unwrap_or("no pin");
    let identity = fs::read_to_string(&identity_path).map_err(|e| format!("identity: {} is missing or unreadable ({e}); expected the store's controller identity, configured pin {pin} (D-33); restore controller-id from this store's backup or make a new store with conduitd controller init; nothing changed", identity_path.display()))?;
    if !daemon_config::valid_identity(&identity) {
        return Err(format!(
            "identity: {} holds an invalid identity {identity:?} (FST-007); restore controller-id from this store's backup or make a new store with conduitd controller init; nothing changed",
            identity_path.display()
        ));
    }
    if config.identity.as_ref().is_some_and(|pin| pin != &identity) {
        return Err(format!(
            "identity: configured {pin}, {} holds {identity}; the pin must match the store's controller identity (D-33); set identity: to {identity} or remove it; nothing changed",
            identity_path.display()
        ));
    }
    let address_path = directory.join("controller-url.json");
    let fixed: String = serde_json::from_slice(&store::private_read(&address_path).map_err(|e| format!("listen.local: cannot read {}: {e}; expected the store's fixed token audience (D-33); make a new store with conduitd controller init; nothing changed", address_path.display()))?)
        .map_err(|e| format!("listen.local: invalid {}: {e}; expected the store's fixed token audience (D-33); make a new store with conduitd controller init; nothing changed", address_path.display()))?;
    if let Some(local) = &config.listen
        && local != &fixed
    {
        return Err(format!(
            "listen.local {local:?} differs from {} ({fixed:?}); the store's fixed token audience cannot change (D-33); remove listen.local or set it to {fixed}; nothing changed",
            address_path.display()
        ));
    }
    config.runtime.controller_url = fixed;
    let stored = store::read_committed(directory)?;
    stored.state.trust.active().map_err(|_|"CNF-002: this store has no complete signed founding. Use the controller console. Nothing was changed.")?;
    config.check_stored_machine(&stored.state.objects)?;
    let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let config_dir = check_role(&stored)?;
    let controller = Arc::new(Shell::open_with_role(
        directory,
        boundary::context(&repository)?,
        config.runtime,
        Some(&config_dir),
    )?);
    serve(controller, directory, &config_dir, secrets)
}

fn serve(shell: Arc<Shell>, store: &Path, config_dir: &Path, secrets: fs::File) -> Result<()> {
    crate::server::preflight(&shell)?;
    shell.boot()?;
    // The checked declaration stays in the store. Observe the computer running
    // this controller before startup can dispatch any setup.
    let machine = crate::local_machine(Default::default())?;
    shell.submit(
        json!({"kind":"first-start","machine":machine}),
        &MissingExecutor,
    )?;
    let directory = store
        .canonicalize()
        .map_err(|error| format!("cannot resolve store path: {error}"))?;
    let current = user_config::ClientEndpoint {
        socket: directory.join("client.sock"),
        controller: shell.state()?.trust.active()?.controller.clone(),
        version: client_version_line(),
    };
    let ready = json!({"ready":{"socket":current.socket,"controller":current.controller}});
    let runner = Runner::with_secrets(
        &shell,
        config_dir,
        std::env::current_exe().map_err(|e| e.to_string())?,
        Some(secrets),
    )?;
    let executor = Arc::new(crate::server::ServingExecutor::new(runner.executor()));
    let completion_executor: Arc<dyn crate::Executor> = executor.clone();
    runner.set_completion_executor(Arc::downgrade(&completion_executor));
    let runtime = tokio::runtime::Runtime::new().map_err(|e| e.to_string())?;
    let shutdown = tokio_util::sync::CancellationToken::new();
    // Register both signals before startup can dispatch a setup.
    let (mut terminate, mut interrupt) = {
        let _entered = runtime.enter();
        use tokio::signal::unix::{SignalKind, signal};
        (
            signal(SignalKind::terminate()).map_err(|e| e.to_string())?,
            signal(SignalKind::interrupt()).map_err(|e| e.to_string())?,
        )
    };
    let force = tokio_util::sync::CancellationToken::new();
    let second = force.clone();
    let signal = shutdown.clone();
    let (means_tx, means_rx) = tokio::sync::oneshot::channel();
    let signals = runtime.spawn(async move {
        let means = tokio::select! {
            _ = terminate.recv() => "SIGTERM", _ = interrupt.recv() => "SIGINT"
        };
        signal.cancel();
        let _ = means_tx.send(means);
        tokio::select! { _ = terminate.recv() => {}, _ = interrupt.recv() => {} }
        second.cancel();
    });
    let stop_shell = shell.clone();
    let stop_executor = executor.clone();
    let mut stopping = runtime.spawn(async move {
        let means = means_rx.await.map_err(|_| "signal task ended")?;
        crate::server::stop(stop_shell, stop_executor, means, force).await
    });
    let setup_shell = shell.clone();
    let setup_executor = executor.clone();
    let setup_shutdown = shutdown.clone();
    let result = runtime.block_on(async {
            let setup_succeeded = tokio::task::spawn_blocking(move || {
                set_up_objects(
                    &setup_shell,
                    setup_executor.as_ref(),
                    None,
                    Some(&setup_shutdown),
                )
            })
            .await
            .map_err(|_| "startup setup failed")??;
            if !shutdown.is_cancelled() {
                crate::server::serve_with_ready(shell.clone(), executor.clone(), tokio_util::sync::CancellationToken::new(), || {
                    if let Err(error) = current.record() {
                        eprintln!("conduitd run: {error}");
                    }
                    let mut stdout = io::stdout().lock();
                    if let Err(error) = writeln!(stdout, "{ready}").and_then(|()| stdout.flush()) {
                        let _ = writeln!(io::stderr().lock(), "conduitd run: cannot write ready line: {error}");
                    }
                }).await?;
            }
            if shutdown.is_cancelled() {
                (&mut stopping).await.map_err(|_| "stop task failed")??;
                if !setup_succeeded {
                    eprintln!("conduitd run: one or more startup setups failed; see setup diagnostics (the controller continued serving for repair)");
                }
                return Ok(());
            }
            if setup_succeeded { Ok(()) } else { Err("run: one or more startup setups failed; see setup diagnostics (the controller continued serving for repair)".into()) }
        });
    signals.abort();
    stopping.abort();
    // Normal shutdown has already ended every invocation under OPS-037.
    shell.submit(json!({"kind":"recover"}), executor.as_ref())?;
    // Runner owns a runtime: drop it on this synchronous thread.
    drop(completion_executor);
    runner.shutdown();
    for diagnostic in runner.diagnostics() {
        eprintln!("runner: {diagnostic}");
    }
    drop(runner);
    result
}

pub fn set_up_objects(
    shell: &Shell,
    executor: &dyn crate::Executor,
    registered: Option<&[Value]>,
    shutdown: Option<&tokio_util::sync::CancellationToken>,
) -> Result<bool> {
    let mut success = true;

    let state = shell.state()?;
    let root = object_id(&state, "root")?;
    let restart = registered.is_none() && state.trust.active().is_ok();
    let eligible = conduit_controller::instances::pending(&state);
    for kind in ["Pool", "Fleet", "Resource", "Agent", "Interface"] {
        for object in state.objects.iter().filter(|v| {
            let runnable = v["resolved_implementations"]
                .as_object()
                .is_some_and(|items| {
                    items.values().any(|item| {
                        item["source"] != "controller"
                            && (item["item"].get("command").is_some()
                                || item["item"].get("package").is_some())
                    })
                });
            v["kind"] == kind
                && v.get("spec").is_none()
                && (if let Some(items) = registered {
                    !runnable
                        && v["state"] == "registered"
                        && items.iter().any(|new| new["id"] == v["id"])
                } else if runnable {
                    eligible.iter().any(|id| v["id"] == *id)
                } else {
                    v["state"] == "registered"
                })
        }) {
            if shutdown.is_some_and(|s| s.is_cancelled()) {
                return Ok(success);
            }
            // A founded installation can restart from launch evidence, never
            // initiate fresh setup on behalf of a client during startup.
            if restart && !eligible.iter().any(|id| object["id"] == *id) {
                continue;
            }
            let ticket = if eligible.iter().any(|id| object["id"] == *id) {
                shell.begin(
                    json!({"kind":"restart-resource","object":object["id"]}),
                    executor,
                )?
            } else {
                // ACC-033 rows 4/4A: member setup uses its owning container.
                let tool = if kind == "Resource" || kind == "Agent" {
                    let route = conduit_controller::grants::implicit_route(
                        &state.objects,
                        &json!(root),
                        reference_id(&object["owner"]),
                        &format!("{}#set-up.v1", shell.context.core_package),
                    );
                    route
                        .and_then(local_name)
                        .map(|name| format!("{name}.set-up.v1"))
                        .unwrap_or_else(|| "management.set-up.v1".into())
                } else {
                    "management.set-up.v1".into()
                };
                let arguments = json!({"object":{"kind":kind,"name":object["name"]}});
                let identity = json!({"kind":"object","id":root});
                #[cfg(feature = "store-checks")]
                let identity = if registered.is_some()
                    && crate::client_api::fixture::enabled(&shell.directory)
                {
                    crate::client_api::fixture::setup(shell, &tool, &arguments)?
                } else {
                    identity
                };
                shell.begin(json!({"kind":"invoke","request":{"identity":identity,"tool":tool,"arguments":arguments}}), executor)?
            };
            let reply = if let Some(shutdown) = shutdown {
                loop {
                    // OPS-037 can cut an internal restart without a reply.
                    // Let serve join the stop driver that drains or cuts it.
                    if shutdown.is_cancelled() {
                        return Ok(success);
                    }
                    if let Some(reply) = ticket.try_reply()? {
                        break reply;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
            } else {
                ticket.wait()?
            };
            if registered.is_some() {
                println!("{reply}");
            }
            if !crate::author::succeeded(&reply) {
                let message = format!("setup of {} failed: {reply}", object["name"]);
                if registered.is_some() {
                    return Err(message);
                }
                success = false;
                eprintln!("conduit: {message}");
            }
        }
    }
    Ok(success)
}
pub fn reference_id(value: &Value) -> &Value {
    value.get("id").unwrap_or(value)
}
pub fn local_name(value: &Value) -> Option<&str> {
    value["local_name"]
        .as_str()
        .or_else(|| value["nested"]["name"].as_str())
        .or_else(|| value["name"].as_str())
}
pub fn object_id(state: &conduit_controller::State, name: &str) -> Result<String> {
    state
        .objects
        .iter()
        .find(|v| v["name"] == name && v.get("spec").is_none())
        .and_then(|v| v["id"].as_str())
        .map(str::to_owned)
        .ok_or_else(|| format!("missing first-start object {name}"))
}
