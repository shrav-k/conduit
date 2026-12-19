//! The controller's own runner reads from an explicit file secret Resource.
mod conduitd_support;
#[allow(dead_code)]
#[path = "../src/fixtures.rs"]
mod fixtures;
mod package_target;
mod wait_support;

use conduitd::{
    Config, Execution, Executor, MissingExecutor, RunIdentity, Shell, boundary,
    runner::Runner,
    server::{self, ServingExecutor},
};
use package_target::package_target_dir;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::{BufRead, Write},
    net::{TcpListener, TcpStream},
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const PACKAGE: &str = "example.org/conduit/secrets-file";
const META: &str = "io.github.shrav-k.conduit/";

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()
        .unwrap()
}

fn pack(repository: &Path) -> (String, String) {
    let package = repository.join("packages/secrets-file");
    let output = Command::new("cargo")
        .current_dir(&package)
        .envs(package_target_dir(&package).map(|dir| ("CARGO_TARGET_DIR", dir)))
        .env("CARGO_NET_OFFLINE", "true")
        .args([
            "run",
            "--offline",
            "--locked",
            "--release",
            "--bin",
            "package",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let output = String::from_utf8(output.stdout).unwrap();
    let digest = output.trim().rsplit_once("sha256:").unwrap().1.to_owned();
    (
        format!(
            "{}#{digest}",
            package.join("dist/secrets-file.tar.gz").display()
        ),
        digest,
    )
}

fn no_marker(bytes: &[u8], markers: &[&str]) {
    assert!(
        markers
            .iter()
            .all(|marker| !bytes.windows(marker.len()).any(|b| b == marker.as_bytes())),
        "a file, command, or record contained a synthetic marker"
    );
}

fn cli(store: &Path, markers: &[&str], args: &[&str], succeeded: bool) -> Output {
    let output = conduitd_support::command(store, args[0], &args[1..])
        .output()
        .unwrap();
    no_marker(&output.stdout, markers);
    no_marker(&output.stderr, markers);
    assert_eq!(
        output.status.success(),
        succeeded,
        "{args:?}: {} {}",
        String::from_utf8_lossy(&output.stderr),
        if args[0] == "call" {
            String::from_utf8_lossy(&output.stdout)
        } else {
            "".into()
        }
    );
    output
}

fn scan(dir: &Path, markers: &[&str]) {
    for entry in fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let ty = entry.file_type().unwrap();
        if ty.is_dir() {
            scan(&entry.path(), markers);
        } else if ty.is_file() {
            no_marker(&fs::read(entry.path()).unwrap(), markers);
        } else {
            use std::os::unix::fs::FileTypeExt;
            assert!(
                ty.is_socket() && entry.file_name() == "client.sock",
                "unexpected store entry type"
            );
        }
    }
}

fn until(what: &str, ready: impl FnMut() -> bool) {
    wait_support::until(what, wait_support::HANG, Duration::from_millis(20), ready);
}

fn locate(shell: &Shell, kind: &str, name: &str) -> Value {
    shell
        .state()
        .unwrap()
        .objects
        .iter()
        .find(|o| {
            o["kind"] == kind
                && o.get("spec").is_none()
                && (o["name"] == name || kind == "Conduit" && o["nested"]["name"] == name)
        })
        .unwrap()
        .clone()
}

// Test-only receiver. It retains a receipt, never the synthetic value.
#[cfg(test)]
static RECEIPTS: Mutex<Vec<String>> = Mutex::new(Vec::new());
#[cfg(test)]
fn test_receiver(value: &str) {
    RECEIPTS.lock().unwrap().push(digest(value));
}

struct Controller {
    shell: Arc<Shell>,
    runner: Runner,
    stop: CancellationToken,
    server: Option<thread::JoinHandle<conduitd::Result<()>>>,
    executor: Arc<CountingExecutor>,
}

struct CountingExecutor {
    inner: Arc<dyn Executor>,
    runs: Mutex<BTreeMap<String, usize>>,
}

impl Executor for CountingExecutor {
    fn builtin_runner(
        &self,
        intent: &Value,
        identity: Option<&RunIdentity>,
    ) -> conduitd::Result<Execution> {
        if intent["operation"]
            .as_str()
            .is_some_and(|op| op.ends_with("#start-instance.v1"))
        {
            let subject = intent["subject"].as_str().unwrap().to_owned();
            *self.runs.lock().unwrap().entry(subject).or_default() += 1;
        }
        self.inner.builtin_runner(intent, identity)
    }

    fn private_dispatch(
        &self,
        intent: conduitd::runner::PrivateCall<'_>,
    ) -> conduitd::runner::PrivateAnswer {
        self.inner.private_dispatch(intent)
    }
    fn dispatch(&self, intent: &Value) -> conduitd::Result<Execution> {
        self.inner.dispatch(intent)
    }

    fn refresh_tools_and_call(&self, intent: &Value) -> conduitd::Result<Execution> {
        self.inner.refresh_tools_and_call(intent)
    }

    fn cancel(&self, intent: &Value) -> conduitd::Result<Execution> {
        self.inner.cancel(intent)
    }

    fn cancel_setup_parts(&self, intent: &Value) -> conduitd::Result<Execution> {
        self.inner.cancel_setup_parts(intent)
    }
}

impl Controller {
    fn new(store: &Path, repository: &Path, port: u16) -> Self {
        let mut shell = Shell::open_with_role(
            store,
            boundary::context(repository).unwrap(),
            Config {
                controller_url: format!("http://127.0.0.1:{port}/mcp"),
                stop_grace: Duration::from_millis(100),
                ..Config::default()
            },
            Some(&store.parent().unwrap().join("config")),
        )
        .unwrap();
        conduitd::store_checks::own_launch_receiver(&mut shell, test_receiver);
        let shell = Arc::new(shell);
        let runner =
            Runner::for_test(&shell, PathBuf::from(env!("CARGO_BIN_EXE_conduit"))).unwrap();
        let executor = Arc::new(CountingExecutor {
            inner: runner.executor(),
            runs: Mutex::new(BTreeMap::new()),
        });
        Self {
            shell,
            runner,
            stop: CancellationToken::new(),
            server: None,
            executor,
        }
    }

    fn serve(&mut self, port: u16) {
        let root = locate(&self.shell, "Interface", "root");
        assert!(
            self.shell
                .issue_client_token(root["id"].as_str().unwrap())
                .is_err()
        );
        let shell = self.shell.clone();
        let executor = Arc::new(ServingExecutor::new(self.executor.clone()));
        let completion: Arc<dyn Executor> = executor.clone();
        self.runner
            .set_completion_executor(Arc::downgrade(&completion));
        let stop = self.stop.clone();
        self.server = Some(thread::spawn(move || {
            tokio::runtime::Runtime::new()
                .unwrap()
                .block_on(server::serve(shell, executor, stop))
        }));
        until("serve: controller port", || {
            TcpStream::connect(("127.0.0.1", port)).is_ok()
        });
    }

    fn run_intents(&self, subject: &Value) -> usize {
        self.executor
            .runs
            .lock()
            .unwrap()
            .get(subject.as_str().unwrap())
            .copied()
            .unwrap_or(0)
    }
}

impl Drop for Controller {
    fn drop(&mut self) {
        self.stop.cancel();
        if let Some(server) = self.server.take() {
            let result = server.join().unwrap();
            assert!(result.is_ok(), "test server failed");
        }
        self.runner.shutdown();
    }
}

fn setup(store: &Path, markers: &[&str], kind: &str, name: &str, succeeds: bool) -> Value {
    let tool = if kind == "Pool" {
        "management.set-up.v1"
    } else {
        "demo.set-up.v1"
    };
    let arguments = json!({"object":{"kind":kind,"name":name}}).to_string();
    serde_json::from_slice(&cli(store, markers, &["call", tool, &arguments], succeeds).stdout)
        .unwrap()
}

fn ended_read(shell: &Shell, status: &str, value: &str) -> Value {
    let record = shell
        .state()
        .unwrap()
        .records
        .iter()
        .rev()
        .find(|r| is_read_ending(r))
        .unwrap()
        .clone();
    assert_eq!(record["data"][status], value);
    record
}

fn is_read_ending(record: &Value) -> bool {
    record["type"] == "request-ended"
        && record["data"]["operation"]
            .as_str()
            .is_some_and(|op| op.ends_with("#get-secret.v1"))
}

fn one_read_for_setup(shell: &Shell, since: usize, setup: &Value) -> Value {
    let id = &setup["_meta"][format!("{META}invocation")];
    assert!(id.is_string());
    let state = shell.state().unwrap();
    let mut reads = state.records[since..]
        .iter()
        .filter(|record| is_read_ending(record));
    let record = reads.next().expect("setup has no new read ending");
    assert!(
        reads.next().is_none(),
        "setup has multiple new read endings"
    );
    assert_eq!(record["data"]["serving"], *id);
    record.clone()
}

fn test_endpoint(store: &Path, markers: &[&str]) -> u16 {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let url = format!("http://127.0.0.1:{port}/mcp");
    cli(store, markers, &["init", "--url", &url], true);
    port
}

fn project(repository: &Path) -> conduit_controller::packages::Project {
    let spec = conduit_loader::Specification::read(&repository.join("spec")).unwrap();
    boundary::project(
        &fixtures::cases().join("conventions/secret-reads/project"),
        &spec,
    )
    .unwrap()
}

fn script_command(name: &str) -> Value {
    json!([
        std::env::current_exe().unwrap(),
        "--exact",
        name,
        "--ignored",
        "--nocapture"
    ])
}

fn register(
    shell: &Shell,
    project: conduit_controller::packages::Project,
    markers: &[&str],
) -> Value {
    let root = locate(shell, "Interface", "root");
    let management = shell
        .state()
        .unwrap()
        .objects
        .iter()
        .find(|o| {
            o["kind"] == "Conduit" && o["consumer"] == root["id"] && o["local_name"] == "management"
        })
        .unwrap()
        .clone();
    let registration = shell.submit(json!({
        "kind":"register-project","snapshots":[],"builtin":shell.context.builtin,"project":project,
        "request":{"sender":root["id"],"caller":root["id"],"conduit":management["id"],
          "target":management["target"],"operation":format!("{}#register.v1",shell.context.core_package)}
    }), &MissingExecutor).unwrap();
    no_marker(registration.to_string().as_bytes(), markers);
    assert_eq!(registration["accepted"], true, "{registration}");
    root
}

fn digest(value: &str) -> String {
    format!("{:x}", Sha256::digest(value.as_bytes()))
}

#[test]
#[ignore = "controller-owned stdio server fixture"]
fn scripted_server() {
    use std::os::unix::fs::MetadataExt;
    let value = std::env::var("TEST_VALUE").expect("run variable missing");
    assert!(std::env::var_os("TEST_UNUSED").is_none());
    let dir = PathBuf::from(std::env::var_os("TEST_DIR").unwrap());
    // A consumer never inherits the handle reserved for the installed store.
    let private = fs::metadata(dir.join("store-secrets")).unwrap();
    for entry in fs::read_dir("/dev/fd").unwrap() {
        let fd: i32 = entry
            .unwrap()
            .file_name()
            .to_str()
            .unwrap()
            .parse()
            .unwrap();
        let mut stat = std::mem::MaybeUninit::uninit();
        // SAFETY: fstat writes a complete stat on success. No ownership changes.
        if unsafe { libc::fstat(fd, stat.as_mut_ptr()) } == 0 {
            let stat = unsafe { stat.assume_init() };
            #[allow(clippy::unnecessary_cast)] // Darwin dev_t is signed.
            let identity = (stat.st_dev as u64, stat.st_ino as u64);
            assert_ne!(identity, (private.dev(), private.ino()));
        }
    }
    fs::write(dir.join("digest"), digest(&value)).unwrap();
    drop(value);
    thread::spawn(move || {
        loop {
            if fs::remove_file(dir.join("end-run")).is_ok() {
                std::process::exit(0);
            }
            if fs::remove_file(dir.join("verify")).is_ok() {
                let value = std::env::var("TEST_VALUE").expect("run variable missing");
                fs::write(dir.join("confirmed"), digest(&value)).unwrap();
            }
            thread::sleep(Duration::from_millis(10));
        }
    });
    for line in std::io::stdin().lock().lines() {
        let message: Value = serde_json::from_str(&line.unwrap()).unwrap();
        if message["method"] == "initialize" {
            let reply = json!({"jsonrpc":"2.0","id":message["id"],"result":{
                "protocolVersion":message["params"]["protocolVersion"],
                "serverInfo":{"name":"secret-consumer","version":"1"},"capabilities":{"tools":{}}
            }});
            println!("{reply}");
            std::io::stdout().flush().unwrap();
        }
    }
}

#[test]
fn file_store_read_is_run_local_and_decided_again_after_restart() {
    restart_with_lease(true);
}

#[test]
fn lease_refusal_settles_restart_and_waiting_read() {
    restart_with_lease(false);
}

fn restart_with_lease(renew: bool) {
    let repository = repository();
    let (archive, package_digest) = pack(&repository);
    let parent = tempfile::tempdir_in(conduitd::store_checks::socket_root()).unwrap();
    let store = parent.path().join("store");
    let port = test_endpoint(&store, &[]);
    let marker_file = parent.path().join("store-secrets/marker");
    let first = format!("synthetic-{}", Uuid::new_v4());
    let second = format!("synthetic-{}", Uuid::new_v4());
    let hashes = [digest(&first), digest(&second)];
    let markers = [
        first.as_str(),
        second.as_str(),
        &first[10..26],
        &second[10..26],
        &hashes[0],
        &hashes[1],
    ];
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&marker_file)
        .unwrap()
        .write_all(first.as_bytes())
        .unwrap();

    let mut controller = Controller::new(&store, &repository, port);
    let shell = &controller.shell;
    boundary::install_package(shell, &repository, &archive).unwrap();
    let mut project = project(&repository);
    let manifest = project.manifest.as_mut().unwrap();
    manifest["packages"][PACKAGE] =
        json!({"version":"0.1.0","digest":format!("sha256:{package_digest}")});
    manifest["implementations"]
        .as_object_mut()
        .unwrap()
        .remove("store-exec");
    manifest["implementations"]["consumer-exec"]["command"] = script_command("scripted_server");
    project.documents.retain(|doc| {
        !["scripted-secret.v1", "read-filter.v1"]
            .contains(&doc["metadata"]["name"].as_str().unwrap())
    });
    for doc in &mut project.documents {
        if doc["kind"] == "Resource" && doc["metadata"]["name"] == "fixture-secret-t" {
            doc["spec"] =
                json!({"type":format!("{PACKAGE}#file-secret.v1"),"config":{"entry":"marker"}});
        } else if doc["kind"] == "Resource" && doc["metadata"]["name"] == "consumer-t" {
            doc["spec"]["config"]["directory"] = json!(parent.path());
        } else if doc["kind"] == "Conduit" {
            doc["spec"].as_object_mut().unwrap().remove("requirements");
        }
    }
    let root = register(shell, project, &markers);
    controller.serve(port);
    let pool_setup = setup(&store, &markers, "Pool", "demo", true);
    assert_eq!(pool_setup["_meta"][format!("{META}outcome")], "succeeded");
    setup(&store, &markers, "Resource", "fixture-secret", true);
    let consumer = locate(&controller.shell, "Resource", "consumer");
    let name = consumer["name"].as_str().unwrap();
    let path = parent.path().join("digest");
    // The synthetic receiver proves delivery to private custody. The workload
    // must never run with a value in its environment.
    let refused_delivery = |controller: &Controller| {
        let since = controller.shell.state().unwrap().records.len();
        let reply = setup(&store, &markers, "Resource", name, false);
        let read = one_read_for_setup(&controller.shell, since, &reply);
        assert_eq!(read["data"]["outcome"], "succeeded");
        assert!(reply["isError"] == true);
        assert_eq!(
            RECEIPTS.lock().unwrap().last(),
            Some(&digest(&fs::read_to_string(&marker_file).unwrap()))
        );
        assert_eq!(controller.run_intents(&consumer["id"]), 0);
        assert!(!path.exists());
        assert!(
            !controller
                .shell
                .state()
                .unwrap()
                .records
                .iter()
                .any(|r| r["subject"] == consumer["id"] && r["data"]["action"] == "instance-state")
        );
    };
    refused_delivery(&controller);
    let provider = locate(&controller.shell, "Resource", "fixture-secret");
    assert_eq!(provider["type"], format!("{PACKAGE}#file-secret.v1"));
    assert_ne!(
        provider["id"],
        locate(&controller.shell, "Resource", "store")["id"]
    );
    let conduit = locate(&controller.shell, "Conduit", "source");
    let read1 = ended_read(&controller.shell, "outcome", "succeeded");
    assert_eq!(read1["data"]["caller"], root["id"]);
    assert_eq!(read1["data"]["consumer"], consumer["id"]);
    assert_eq!(read1["data"]["target"], provider["id"]);
    assert_eq!(read1["data"]["conduit"], conduit["id"]);
    cli(&store, &markers, &["inspect"], true);
    scan(&store, &markers);

    drop(controller);
    fs::write(&marker_file, &second).unwrap();
    let mut controller = Controller::new(&store, &repository, port);
    conduitd::store_checks::boot(&controller.shell).unwrap();
    if !renew {
        assert!(!controller.runner.test_renewal(300, 300, false));
        controller.serve(port);
        let reply = setup(
            &store,
            &markers,
            "Resource",
            consumer["name"].as_str().unwrap(),
            false,
        );
        assert_eq!(controller.run_intents(&provider["id"]), 0);
        // The task failure envelope omits private part diagnostics. Check
        // the original invocation's own terminal cause as well.
        let state = controller.shell.state().unwrap();
        let ended = state
            .invocations
            .iter()
            .find(|v| v["id"] == reply["_meta"][format!("{META}invocation")])
            .unwrap();
        // A completed part already had an effect. OPS-022 requires
        // uncertainty for the setup, even though the restart was refused.
        assert_eq!(ended["state"], "unknown");
        assert_eq!(ended["cause"][0]["ruleId"], "OPS-022");
        let cause = ended["cause"].to_string();
        assert!(
            cause.contains("ACC-001") && cause.contains("lease expired"),
            "lease refusal must settle the setup"
        );
        assert!(
            !controller
                .shell
                .state()
                .unwrap()
                .invocations
                .iter()
                .any(|v| v["state"] == "in-progress")
        );
        return;
    }
    controller.serve(port);
    refused_delivery(&controller);
    let read2 = ended_read(&controller.shell, "outcome", "succeeded");
    assert_eq!(controller.run_intents(&provider["id"]), 0);
    assert_ne!(read1["data"]["invocation"], read2["data"]["invocation"]);
    assert_ne!(read1["data"]["serving"], read2["data"]["serving"]);
    assert_eq!(
        locate(&controller.shell, "Resource", "fixture-secret")["revision"],
        provider["revision"]
    );

    for mode in [Some(0o644), None] {
        if let Some(mode) = mode {
            fs::set_permissions(&marker_file, fs::Permissions::from_mode(mode)).unwrap();
        } else {
            fs::remove_file(&marker_file).unwrap();
        }
        let since = controller.shell.state().unwrap().records.len();
        let starts = controller.run_intents(&consumer["id"]);
        let failed = setup(&store, &markers, "Resource", name, false);
        let record = one_read_for_setup(&controller.shell, since, &failed);
        assert_eq!(record["data"]["outcome"], "failed");
        assert_eq!(controller.run_intents(&consumer["id"]), starts);
        no_marker(record.to_string().as_bytes(), &markers);
        assert!(!path.exists());
        if mode.is_some() {
            fs::set_permissions(&marker_file, fs::Permissions::from_mode(0o600)).unwrap();
            refused_delivery(&controller);
        }
    }

    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&marker_file)
        .unwrap()
        .write_all(second.as_bytes())
        .unwrap();
    refused_delivery(&controller);
    let before_close = ended_read(&controller.shell, "outcome", "succeeded");
    let before_state = locate(&controller.shell, "Resource", "consumer")["state"].clone();
    let close = json!({"conduit":conduit["name"]}).to_string();
    cli(&store, &markers, &["call", "access.close.v1", &close], true);
    assert_eq!(
        locate(&controller.shell, "Resource", "consumer")["state"],
        before_state
    );
    assert_eq!(
        ended_read(&controller.shell, "outcome", "succeeded"),
        before_close
    );
    assert_eq!(controller.run_intents(&consumer["id"]), 0);
    assert!(!parent.path().join("confirmed").exists());
    let refused = setup(&store, &markers, "Resource", name, false);
    let record = ended_read(&controller.shell, "reason", "refused");
    assert_eq!(record["data"]["ruleId"], "ACC-001");
    assert!(!path.exists());
    let arguments = json!({"object":{"kind":"Resource","name":name}}).to_string();
    let inspection = cli(
        &store,
        &markers,
        &["call", "demo.inspect.v1", &arguments],
        true,
    );
    let inspected: Value = serde_json::from_slice(&inspection.stdout).unwrap();
    let status = &inspected["structuredContent"]["status"]["setup"];
    assert_eq!(
        status["invocation"],
        refused["_meta"][format!("{META}invocation")]
    );
    let run = status["parts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|part| part["name"] == "run")
        .expect("consumer has a run part");
    assert_eq!(run["outcome"], "unavailable");
    assert!(!controller.runner.test_renewal(300, 5, false));
    until("lease cleanup before renewal", || {
        controller.runner.test_renewal(301, 301, true)
    });
    assert!(
        !controller
            .shell
            .state()
            .unwrap()
            .invocations
            .iter()
            .any(|v| v["object"] == provider["id"] && v.get("secret_provider_run").is_some())
    );
    assert_eq!(controller.runner.running_count(), 0);
    scan(&store, &markers);
    drop(controller);
    cli(&store, &markers, &["records"], true);
    scan(&store, &markers);
}

#[test]
#[ignore = "stdio fixture that loses its transport while serving a secret read"]
fn provider_closes_transport_on_read() {
    let mut discovered = false;
    for line in std::io::stdin().lock().lines() {
        let request: Value = serde_json::from_str(&line.unwrap()).unwrap();
        let capabilities = json!({"tools":{}, "extensions":{
            format!("{META}implementation-interface"):{"revision":"v0"}
        }});
        let result = match request["method"].as_str() {
            Some("initialize") => json!({"protocolVersion":request["params"]["protocolVersion"],
                "serverInfo":{"name":"exiting-secret-provider","version":"1"},"capabilities":capabilities}),
            Some("server/discover") => {
                discovered = true;
                json!({"resultType":"complete","supportedVersions":["2026-07-28"],
                "capabilities":capabilities,"ttlMs":0,"cacheScope":"private"})
            }
            Some("tools/call") => {
                assert_eq!(request["params"]["name"], "get-secret.v1");
                // Direct, signed client reads carry no consumer Conduit.
                // Deliver two independent replies, then a partial result,
                // then lose the transport. The ordinary setup read still
                // loses its very first completion.
                if request["params"]["_meta"]
                    .get(format!("{META}conduit"))
                    .is_none()
                {
                    assert!(discovered, "missing discovery on the private pipe");
                    // Fresh store processes share just the test's call count.
                    let count = Path::new(
                        request["params"]["_meta"][format!("{META}config")]["counter"]
                            .as_str()
                            .unwrap(),
                    );
                    let private_calls =
                        fs::read_to_string(count).unwrap().parse::<usize>().unwrap() + 1;
                    fs::write(count, private_calls.to_string()).unwrap();
                    if private_calls <= 3 {
                        let result = json!({"resultType":if private_calls==3{"partial"}else{"complete"},
                            "_meta":{format!("{META}outcome"):"succeeded"},
                            "structuredContent":{"value":format!("synthetic-delivery-{private_calls}")},"content":[]});
                        println!(
                            "{}",
                            json!({"jsonrpc":"2.0","id":request["id"],"result":result})
                        );
                        std::io::stdout().flush().unwrap();
                        continue;
                    }
                }
                // Close transport before exiting so the runner's cleanup can win
                // the race with the guard's exit observation.
                unsafe { libc::close(libc::STDOUT_FILENO) };
                loop {
                    thread::park();
                }
            }
            _ => continue,
        };
        println!(
            "{}",
            json!({"jsonrpc":"2.0","id":request["id"],"result":result})
        );
        std::io::stdout().flush().unwrap();
    }
}

#[test]
fn a_provider_that_ends_during_a_read_is_not_relaunched_after_shutdown() {
    let repository = repository();
    let parent = tempfile::tempdir_in(conduitd::store_checks::socket_root()).unwrap();
    let store = parent.path().join("store");
    let port = test_endpoint(&store, &[]);
    let mut controller = Controller::new(&store, &repository, port);
    let mut project = project(&repository);
    project.manifest.as_mut().unwrap()["implementations"]["store-exec"]["command"] =
        script_command("provider_closes_transport_on_read");
    register(&controller.shell, project, &[]);
    controller.serve(port);
    let provider = locate(&controller.shell, "Resource", "fixture-secret");
    let consumer = locate(&controller.shell, "Resource", "consumer");
    setup(&store, &[], "Resource", "fixture-secret", true);
    setup(&store, &[], "Resource", "consumer", false);
    assert_eq!(controller.run_intents(&provider["id"]), 0);
    assert_eq!(controller.run_intents(&consumer["id"]), 0);
    ended_read(&controller.shell, "outcome", "unknown");
    assert_eq!(controller.runner.running_count(), 0);
    assert!(
        !controller
            .shell
            .state()
            .unwrap()
            .invocations
            .iter()
            .any(|v| v["object"] == provider["id"] && v.get("secret_provider_launch").is_some())
    );
    drop(controller);

    let mut controller = Controller::new(&store, &repository, port);
    controller.serve(port);
    let since = controller.shell.state().unwrap().records.len();
    let failed = setup(
        &store,
        &[],
        "Resource",
        consumer["name"].as_str().unwrap(),
        false,
    );
    let read = one_read_for_setup(&controller.shell, since, &failed);
    assert_eq!(read["data"]["outcome"], "unknown");
    assert_eq!(controller.run_intents(&provider["id"]), 0);
    assert_eq!(controller.run_intents(&consumer["id"]), 0);
}

#[test]
fn no_agent_or_resource_run_is_given_a_client_token() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let repository = repository();
    let (archive, package_digest) = pack(&repository);
    for (kind, newline, format) in [
        ("Agent", false, 0),
        ("Agent", true, 0),
        ("Agent", false, 1),
        ("Agent", true, 1),
        ("Resource", false, 0),
        ("Resource", true, 0),
        ("Resource", false, 1),
        ("Resource", true, 1),
    ] {
        let parent = tempfile::tempdir_in(conduitd::store_checks::socket_root()).unwrap();
        let store = parent.path().join("store");
        let port = test_endpoint(&store, &[]);
        let mut controller = Controller::new(&store, &repository, port);
        let shell = controller.shell.clone();
        let values = conduitd::client_api::fixture::blocked_markers(&shell).unwrap();
        let token = &values[format];
        let markers = [token.as_str(), token.rsplit('.').next().unwrap()];
        let marker_file = parent.path().join("store-secrets/synthetic");
        let mut sample = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&marker_file)
            .unwrap();
        sample.write_all(token.as_bytes()).unwrap();
        if newline {
            sample.write_all(b"\n").unwrap();
        }
        drop(sample);
        boundary::install_package(&shell, &repository, &archive).unwrap();
        let mut project = project(&repository);
        let manifest = project.manifest.as_mut().unwrap();
        manifest["packages"][PACKAGE] =
            json!({"version":"0.1.0","digest":format!("sha256:{package_digest}")});
        manifest["implementations"]
            .as_object_mut()
            .unwrap()
            .remove("store-exec");
        manifest["implementations"]["consumer-exec"]["command"] = script_command("scripted_server");
        project.documents.retain(|doc| {
            !["scripted-secret.v1", "read-filter.v1", "consumer"]
                .contains(&doc["metadata"]["name"].as_str().unwrap())
        });
        for doc in &mut project.documents {
            match doc["metadata"]["name"].as_str().unwrap() {
                "consumer.v1" => {
                    doc["spec"]["family"] = json!(kind);
                    if kind == "Agent" {
                        doc["spec"].as_object_mut().unwrap().remove("protocols");
                    }
                }
                "consumer-t" => {
                    doc["kind"] = json!(kind);
                    doc["spec"]["config"]["directory"] = json!(parent.path());
                }
                "fixture-secret-t" => {
                    doc["spec"] = json!({"type":format!("{PACKAGE}#file-secret.v1"),"config":{"entry":"synthetic"}})
                }
                _ => {}
            }
            if doc["kind"] == "Conduit" {
                doc["spec"].as_object_mut().unwrap().remove("requirements");
            }
        }
        register(&shell, project, &[]);
        let provider = locate(&shell, "Resource", "fixture-secret");
        let api = shell.context.templates["root-management"]["apiVersion"].clone();
        let core = &shell.context.core_package;
        let mut docs = vec![
            json!({"apiVersion":api,"kind":"Fleet","metadata":{"name":"client-test-fleet"},"from":format!("{core}#fleet")}),
        ];
        docs.push(json!({"apiVersion":api,"kind":kind,"metadata":{"name":"client-test-consumer"},"from":"consumer-t","machine":"local","owner":if kind=="Agent" {json!("client-test-fleet")} else {json!("demo")},"arguments":{"source":{"kind":"Resource","name":provider["name"]}}}));
        controller.serve(port);
        let registration = cli(
            &store,
            &markers,
            &[
                "call",
                "management.register.v1",
                &json!({"documents":docs}).to_string(),
            ],
            kind != "Agent",
        );
        let registered: Value = serde_json::from_slice(&registration.stdout).unwrap();
        if kind == "Agent" {
            // SEC-009 rejects the Agent before a read or run can occur. The
            // dispatched-read test exercises CLT-002 at completion as well.
            assert_eq!(registered["isError"], true);
            assert!(
                registered["structuredContent"]["diagnostics"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|d| d["ruleId"] == "SEC-009")
            );
            let state = shell.state().unwrap();
            assert!(
                !state
                    .objects
                    .iter()
                    .any(|o| o["name"] == "client-test-consumer")
            );
            assert!(!state.records.iter().any(is_read_ending));
            assert!(controller.executor.runs.lock().unwrap().is_empty());
            no_marker(&serde_json::to_vec(&registered).unwrap(), &markers);
            no_marker(&serde_json::to_vec(&state.records).unwrap(), &markers);
            continue;
        }
        assert_eq!(registered["isError"], false, "consumer registration");
        setup(
            &store,
            &markers,
            "Resource",
            provider["name"].as_str().unwrap(),
            true,
        );
        // A credential-shaped value cannot bootstrap an Interface on the
        // Instance listener, including in the retired bearer format.
        runtime.block_on(async {
            let client = reqwest::Client::builder().no_proxy().build().unwrap();
            for request in [
                json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"secret-client-test","version":"1"}}}),
                json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
                json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"demo.set-up.v1","arguments":{"object":{"kind":kind,"name":"client-test-consumer"}}}})
            ] {
                let response = client.post(&shell.config.controller_url).bearer_auth(token)
                    .header("accept", "application/json, text/event-stream").json(&request)
                    .send().await.unwrap();
                assert_eq!(response.status(), 401);
                no_marker(&response.bytes().await.unwrap(), &markers);
            }
        });
        let consumer = locate(&shell, kind, "client-test-consumer");
        assert_eq!(controller.run_intents(&consumer["id"]), 0);
        let since = shell.state().unwrap().records.len();
        let refused = setup(&store, &markers, kind, "client-test-consumer", false);
        let read = one_read_for_setup(&shell, since, &refused);
        assert_eq!(read["data"]["outcome"], "failed");
        assert_eq!(read["data"]["ruleId"], "CLT-002");
        assert_eq!(controller.run_intents(&consumer["id"]), 0);
        assert!(!parent.path().join("digest").exists());
        no_marker(
            &serde_json::to_vec(&shell.state().unwrap().records).unwrap(),
            &markers,
        );
        drop(controller);
        scan(&store, &markers);
    }
}

#[test]
fn private_store_delivery_uses_the_runner_and_forgets_partial_and_lost_replies() {
    let repository = repository();
    let parent = tempfile::tempdir_in(conduitd::store_checks::socket_root()).unwrap();
    let store = parent.path().join("store");
    let markers = [
        "synthetic-delivery-1",
        "synthetic-delivery-2",
        "synthetic-delivery-3",
        "synthetic-delivery-4",
    ];
    let port = test_endpoint(&store, &markers);
    let mut controller = Controller::new(&store, &repository, port);
    let mut project = project(&repository);
    project.manifest.as_mut().unwrap()["implementations"]["store-exec"]["command"] =
        script_command("provider_closes_transport_on_read");
    let counter = parent.path().join("calls");
    fs::write(&counter, "0").unwrap();
    for doc in &mut project.documents {
        match doc["metadata"]["name"].as_str() {
            Some("scripted-secret.v1") => {
                doc["spec"]["schema"] = json!({"type":"object",
                "properties":{"counter":{"type":"string"}},"required":["counter"],"additionalProperties":false})
            }
            Some("fixture-secret-t") => doc["spec"]["config"] = json!({"counter":counter}),
            _ => {}
        }
    }
    register(&controller.shell, project, &markers);
    controller.serve(port);
    setup(&store, &markers, "Resource", "fixture-secret", true);
    for index in 0..markers.len() {
        // The program admitted at init owns each connection, including
        // fresh approvals and the attempts to retrieve the result again.
        let step = format!("private-read-{}", index + 1);
        let result = cli(&store, &markers, &[&step], true);
        assert!(result.stdout.is_empty());
        let state = controller.shell.state().unwrap();
        let calls = state
            .invocations
            .iter()
            .filter(|v| v["private_exchange"] == true)
            .collect::<Vec<_>>();
        assert_eq!(calls.len(), index + 1);
        assert_eq!(
            fs::read_to_string(&counter).unwrap(),
            (index + 1).to_string()
        );
        assert_eq!(
            calls[index]["state"],
            if index < 2 { "succeeded" } else { "unknown" }
        );
        no_marker(serde_json::to_string(&*state).unwrap().as_bytes(), &markers);
        no_marker(format!("{:?}", state.records).as_bytes(), &markers);
    }
    drop(controller);
    scan(&store, &markers);
    let reopened = Controller::new(&store, &repository, port);
    let state = reopened.shell.state().unwrap();
    no_marker(serde_json::to_string(&*state).unwrap().as_bytes(), &markers);
    assert_eq!(
        state
            .invocations
            .iter()
            .filter(|v| v["private_exchange"] == true)
            .count(),
        4
    );
}
