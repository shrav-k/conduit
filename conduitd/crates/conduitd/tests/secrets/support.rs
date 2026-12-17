// Shared by the production refusal test and the unit tests with a receiver.
use conduitd::{
    Config, Execution, Executor, MissingExecutor, RunIdentity, Shell, boundary,
    runner::Runner,
    server::{self, ServingExecutor},
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::Output,
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};
use tokio_util::sync::CancellationToken;

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()
        .unwrap()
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
        configure(&mut shell);
        let shell = Arc::new(shell);
        let runner = Runner::for_test(
            &shell,
            conduitd_support::program(option_env!("CARGO_BIN_EXE_conduit"), "conduit"),
        )
        .unwrap();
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

pub(crate) fn register(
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
