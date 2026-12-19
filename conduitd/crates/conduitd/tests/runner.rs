mod common;
mod conduitd_support;
#[allow(dead_code)]
#[path = "../src/fixtures.rs"]
mod fixtures;
#[path = "conduitd_support/instance.rs"]
mod instance;
mod wait_support;
use conduitd::{Config, Execution, Executor, MissingExecutor, Shell, boundary, runner::Runner};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs::{self, OpenOptions},
    io::{BufRead, Seek, Write},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Arc,
    time::{Duration, Instant},
};

static TERM_RECEIVED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

extern "C" fn record_term(_: libc::c_int) {
    TERM_RECEIVED.store(true, std::sync::atomic::Ordering::SeqCst);
}

fn repository() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..")
}
fn open(parent: &Path, config: Config) -> Arc<Shell> {
    Arc::new(
        Shell::open(
            &parent.join("store"),
            boundary::context(&repository()).unwrap(),
            config,
        )
        .unwrap(),
    )
}
fn new_runner(shell: &Arc<Shell>) -> Runner {
    Runner::for_test(shell, PathBuf::from(env!("CARGO_BIN_EXE_conduit"))).unwrap()
}
fn id(shell: &Shell, name: &str) -> String {
    shell
        .state()
        .unwrap()
        .objects
        .iter()
        .find(|v| v["name"] == name && v.get("spec").is_none())
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .into()
}
fn invoke(
    shell: &Shell,
    executor: &dyn Executor,
    actor: &str,
    tool: &str,
    arguments: Value,
) -> Value {
    shell
        .submit(input(shell, actor, tool, arguments), executor)
        .unwrap()
}
fn input(shell: &Shell, actor: &str, tool: &str, arguments: Value) -> Value {
    json!({"kind":"invoke","request":{"identity":{"kind":"object","id":id(shell,actor)},"tool":tool,"arguments":arguments}})
}
fn outcome(shell: &Shell, result: &Value) -> String {
    result["_meta"][format!("{}outcome", shell.context.meta_prefix)]
        .as_str()
        .unwrap_or("")
        .into()
}
fn register(shell: &Shell, parent: &Path, real: bool, mode: &str) {
    register_with_history(shell, parent, real, mode, false);
}
fn install_s1(
    shell: &Shell,
    parent: &Path,
    real: bool,
    mode: &str,
    root_history: bool,
) -> conduit_controller::packages::Project {
    let repo = repository();
    let spec = conduit_loader::Specification::read(&repo.join("spec")).unwrap();
    let mut project =
        boundary::project(&repo.join("conformance/fixtures/s1/project"), &spec).unwrap();
    for name in ["shared", "history"] {
        let path = parent.join(name);
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("mode"), mode).unwrap();
    }
    for doc in &mut project.documents {
        if doc["kind"] == "Resource" && doc.get("from").is_some() {
            doc["arguments"]["root"] =
                json!(parent.join(doc["metadata"]["name"].as_str().unwrap()));
        }
    }
    if root_history {
        project.documents.push(json!({"apiVersion":spec.names().api_version,"kind":"Conduit","metadata":{"name":"root-history"},"from":"history-post-read","consumer":{"kind":"Interface","name":"root"},"target":{"kind":"Resource","name":"history"}}));
    }
    let mut snapshots = common::snapshots(&repo).unwrap();
    if !real {
        let implementation = &mut snapshots
            .iter_mut()
            .find(|s| s.address.ends_with("/filesystem"))
            .unwrap()
            .project
            .manifest
            .as_mut()
            .unwrap()["implementations"]["filesystem-server"];
        implementation.as_object_mut().unwrap().remove("package");
        implementation
            .as_object_mut()
            .unwrap()
            .remove("packageArguments");
        implementation["command"] = json!([
            std::env::current_exe().unwrap(),
            "--exact",
            "scripted_server",
            "--ignored",
            "--nocapture"
        ]);
        implementation["environment"] = json!({"TEST_ROOT":"/root"});
        if mode.starts_with("discovery-") {
            implementation["plain"] = json!(false);
            implementation.as_object_mut().unwrap().remove("tools");
        }
    }
    if mode == "unsupported-registry" || mode == "hash-mismatch" {
        let item = &mut snapshots
            .iter_mut()
            .find(|s| s.address.ends_with("/filesystem"))
            .unwrap()
            .project
            .manifest
            .as_mut()
            .unwrap()["implementations"]["filesystem-server"];
        if mode == "unsupported-registry" {
            item["package"]["registryType"] = json!("pypi");
        } else {
            item["package"]["fileSha256"] = json!("0".repeat(64));
        }
    }
    common::install(shell, &repo, snapshots, &mut project);
    project
}

fn register_with_history(shell: &Shell, parent: &Path, real: bool, mode: &str, root_history: bool) {
    shell.submit(json!({"kind":"first-start","machine":conduitd::local_machine(BTreeMap::new()).unwrap()}), &MissingExecutor).unwrap();
    let project = install_s1(shell, parent, real, mode, root_history);
    let root = id(shell, "root");
    let state = shell.state().unwrap();
    let route = state
        .objects
        .iter()
        .find(|v| v["local_name"] == "management" && v["consumer"] == root)
        .unwrap();
    let reply = shell.submit(json!({"kind":"register-project","snapshots":[],"builtin":shell.context.builtin,"project":project,"request":{"sender":root,"caller":root,"conduit":route["id"],"target":route["target"],"operation":format!("{}#register.v1",shell.context.core_package)}}), &MissingExecutor).unwrap();
    assert_eq!(reply["accepted"], true, "{reply}");
    let reply = invoke(
        shell,
        &MissingExecutor,
        "root",
        "access.open.v1",
        json!({"conduit":"root-workspace"}),
    );
    assert_eq!(outcome(shell, &reply), "succeeded", "{reply}");
    if root_history {
        let reply = invoke(
            shell,
            &MissingExecutor,
            "root",
            "access.open.v1",
            json!({"conduit":"root-history"}),
        );
        assert_eq!(outcome(shell, &reply), "succeeded");
    }
}
fn setup(shell: &Shell, runner: &Runner, name: &str) -> Value {
    let kind = if name == "workspace" {
        "Pool"
    } else if name == "s1" {
        "Fleet"
    } else if name.starts_with("agent") {
        "Agent"
    } else {
        "Resource"
    };
    let tool = if kind == "Resource" {
        "root-workspace.set-up.v1"
    } else if kind == "Agent" {
        "s1.set-up.v1"
    } else {
        "management.set-up.v1"
    };
    invoke(
        shell,
        runner,
        "root",
        tool,
        json!({"object":{"kind":kind,"name":name}}),
    )
}
fn establish(shell: &Shell, runner: &Runner) {
    for name in ["workspace", "s1", "shared", "history", "agent-a", "agent-b"] {
        let reply = setup(shell, runner, name);
        assert_eq!(
            outcome(shell, &reply),
            "succeeded",
            "{name}: {reply}; {:?}",
            runner.diagnostics()
        );
    }
}
fn lines(path: &Path) -> Vec<Value> {
    fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter_map(|s| serde_json::from_str(s).ok())
        .collect()
}
#[track_caller]
fn until(what: &str, ready: impl FnMut() -> bool) {
    // This bounds a hang, not the speed of startup, cancellation or cleanup.
    wait_support::until(what, wait_support::HANG, Duration::from_millis(10), ready);
}

fn call_count(parent: &Path) -> usize {
    lines(&parent.join("shared/wire.jsonl"))
        .iter()
        .filter(|v| v["method"] == "tools/call")
        .count()
}

#[test]
#[ignore = "stdio fixture, spawned by runner tests"]
fn scripted_server() {
    let root = PathBuf::from(std::env::var("TEST_ROOT").unwrap());
    let mode = fs::read_to_string(root.join("mode")).unwrap();
    fs::write(root.join("pid"), std::process::id().to_string()).unwrap();
    if mode == "exit-at-stop" {
        let release = root.join("exit-now");
        std::thread::spawn(move || {
            while !release.exists() {
                std::thread::sleep(Duration::from_millis(10));
            }
            std::process::exit(0);
        });
    }
    if mode == "trap-term" {
        // The handler only sets an atomic flag; ordinary thread code writes the file.
        unsafe {
            libc::signal(
                libc::SIGTERM,
                record_term as *const () as libc::sighandler_t,
            )
        };
        let term = root.join("term");
        std::thread::spawn(move || {
            while !TERM_RECEIVED.load(std::sync::atomic::Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(10));
            }
            fs::write(term, b"TERM\n").unwrap();
        });
    }
    if mode == "zombie-in-group" {
        // Deliberately leave an unreaped child in the old group after escaping it.
        #[allow(clippy::zombie_processes)]
        let _zombie = Command::new("/bin/sleep")
            .arg("0")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        assert!(unsafe { libc::setsid() } >= 0);
    }
    // These are synthetic test processes. No token file is read or copied.
    fs::write(
        root.join("environment.json"),
        serde_json::to_vec(&std::env::vars().collect::<BTreeMap<_, _>>()).unwrap(),
    )
    .unwrap();
    let cwd = std::env::current_dir().unwrap();
    fs::write(root.join("cwd.json"), serde_json::to_vec(&json!({"path":cwd,"mode":fs::metadata(&cwd).unwrap().permissions().mode()&0o777,"empty":fs::read_dir(&cwd).unwrap().count()==0})).unwrap()).unwrap();
    let _descendant = if mode == "descendant" {
        // Outlive every progress guard (and CI's job bound): a leaked descendant
        // must not exit on its own and make the kill/cleanup assertions pass.
        let child = Command::new("/bin/sleep")
            .arg("86400")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        fs::write(root.join("descendant-pid"), child.id().to_string()).unwrap();
        Some(child)
    } else {
        None
    };
    let mut calls = 0;
    let mut held_id = Value::Null;
    for line in std::io::stdin().lock().lines() {
        let value: Value = serde_json::from_str(&line.unwrap()).unwrap();
        let mut wire = OpenOptions::new()
            .create(true)
            .append(true)
            .open(root.join("wire.jsonl"))
            .unwrap();
        writeln!(wire, "{value}").unwrap();
        let result = match value["method"].as_str().unwrap() {
            "notifications/initialized" if mode == "disconnect" => {
                until("disconnect requested", || root.join("disconnect").exists());
                unsafe {
                    libc::close(libc::STDOUT_FILENO);
                }
                loop {
                    std::thread::park();
                }
            }
            "initialize" if mode == "no-initialize" => continue,
            "initialize" => {
                json!({"protocolVersion":value["params"]["protocolVersion"],"serverInfo":{"name":"test","version":"1"},"capabilities":{"tools":{}}})
            }
            "server/discover" if mode == "discovery-v0" => {
                json!({"capabilities":{"extensions":{
                    "io.github.shrav-k.conduit/implementation-interface":{"revision":"v0"}
                }}})
            }
            "server/discover" => json!({"capabilities":{"tools":{}}}),
            "tools/list" if mode == "repair-list-hang" => continue,
            "tools/list" if mode == "repair-list-error" => {
                println!(
                    "{}",
                    json!({"jsonrpc":"2.0","id":value["id"],"error":{"code":-32603,"message":"list unavailable"}})
                );
                std::io::stdout().flush().unwrap();
                continue;
            }
            "tools/list" => {
                json!({"tools":[{"name":"read_text_file","inputSchema":{"type":"object"}}]})
            }
            "tools/call" => {
                calls += 1;
                if mode == "exit" {
                    std::process::exit(0);
                }
                if mode == "release" {
                    until("stop-test provider: release file", || {
                        root.join("release").exists()
                    });
                }
                if mode == "hang" || mode == "cancel" {
                    held_id = value["id"].clone();
                    continue;
                }
                if mode == "hang-closed-stdin" {
                    // Hold the recorded call and stay alive with standard input closed, so the
                    // runner's next write to this run fails. The runner's stop ends the process.
                    unsafe { libc::close(0) };
                    loop {
                        std::thread::sleep(Duration::from_secs(3600));
                    }
                }
                if mode == "error-write" || mode.starts_with("repair") && calls == 1 {
                    println!(
                        "{}",
                        json!({"jsonrpc":"2.0","id":value["id"],"error":{"code":-32020,"message":"refresh","data":{"marker":"original-data"}}})
                    );
                    std::io::stdout().flush().unwrap();
                    continue;
                }
                if mode == "input-required" && calls == 1 {
                    json!({
                        "resultType": "input_required",
                        "inputRequests": {
                            "sign-in": {
                                "method": "elicitation/create",
                                "params": {
                                    "mode": "url",
                                    "message": "Sign in to continue.",
                                    "url": "https://example.org/authorize"
                                }
                            }
                        },
                        "requestState": "impl-state-1"
                    })
                } else {
                    let mut response =
                        json!({"content":[{"type":"text","text":"test result"}],"isError":false});
                    if mode == "discovery-v0" {
                        response["_meta"]["io.github.shrav-k.conduit/outcome"] = json!("succeeded");
                    }
                    response
                }
            }
            "notifications/cancelled" if mode == "cancel" => {
                println!(
                    "{}",
                    json!({"jsonrpc":"2.0","id":held_id,"result":{"content":[{"type":"text","text":"late"}]}})
                );
                std::io::stdout().flush().unwrap();
                continue;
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

const DEVICE_LOGIN_URL: &str = "https://example.org/device";

#[tokio::test]
#[ignore = "rmcp stdio fixture, spawned by the sign-in runner test"]
async fn rmcp_sign_in_provider() {
    use rmcp::{
        ErrorData, RoleServer, ServerHandler, ServiceExt, model::*, service::RequestContext,
    };

    struct SignInProvider;

    impl ServerHandler for SignInProvider {
        fn get_info(&self) -> ServerConfig {
            ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
        }

        async fn call_tool(
            &self,
            request: CallToolRequestParams,
            context: RequestContext<RoleServer>,
        ) -> Result<CallToolResponse, ErrorData> {
            match request.name.as_ref() {
                "account_hook" => {
                    Ok(CallToolResult::structured(json!({"modelAccount":null})).into())
                }
                "sign_in_hook" => {
                    if context
                        .client_capabilities()
                        .and_then(|c| c.elicitation)
                        .and_then(|e| e.url)
                        .is_none()
                    {
                        return Err(ErrorData::invalid_request(
                            "no URL elicitation declared",
                            None,
                        ));
                    }
                    let request = serde_json::from_value(json!({
                        "method":"elicitation/create",
                        "params":{"mode":"url","message":"Open the device login","url":DEVICE_LOGIN_URL}
                    }))
                    .unwrap();
                    Ok(CallToolResponse::InputRequired(InputRequiredResult::new(
                        Some(BTreeMap::from([("login".into(), request)])),
                        None,
                    )))
                }
                _ => Err(ErrorData::invalid_params("unexpected tool", None)),
            }
        }
    }

    SignInProvider
        .serve(rmcp::transport::stdio())
        .await
        .unwrap()
        .waiting()
        .await
        .unwrap();
}

#[test]
fn sign_in_relays_url_from_rmcp_stdio_provider() {
    use conduitd::server::{ServingExecutor, serve};
    use rmcp::{
        ClientServiceExt,
        model::*,
        service::ClientLifecycleMode,
        transport::{
            StreamableHttpClientTransport,
            streamable_http_client::StreamableHttpClientTransportConfig,
        },
    };
    use tokio_util::sync::CancellationToken;

    let parent = tempfile::tempdir().unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let config = Config {
        controller_url: format!("http://{}/mcp", listener.local_addr().unwrap()),
        ..Config::default()
    };
    drop(listener);
    let shell = open(parent.path(), config);
    shell.submit(
        json!({"kind":"first-start","machine":conduitd::local_machine(BTreeMap::new()).unwrap()}),
        &MissingExecutor,
    ).unwrap();

    let repo = repository();
    let fixtures = fixtures::cases().join("conventions/requests");
    let manifest_path = fixtures.join("sign-in-login-plain-hook/manifest.json");
    let documents_path = fixtures.join("sign-in-lapse-and-conflict/documents.json");
    let mut manifest = boundary::value(&manifest_path).unwrap();
    manifest["implementations"]["signed-server"]["command"] = json!([
        std::env::current_exe().unwrap(),
        "--exact",
        "rmcp_sign_in_provider",
        "--ignored",
        "--nocapture"
    ]);
    let spec = conduit_loader::Specification::read(&repo.join("spec")).unwrap();
    let project = conduit_loader::read_submitted_files(
        &[
            (
                "conduit.json".into(),
                serde_json::to_vec(&manifest).unwrap(),
            ),
            ("documents.json".into(), fs::read(documents_path).unwrap()),
        ],
        &spec,
    )
    .unwrap();
    let project = conduit_controller::packages::Project {
        manifest: project.manifest.map(|doc| doc.root.to_json()),
        documents: project
            .documents
            .iter()
            .map(|doc| doc.root.to_json())
            .collect(),
        directory: None,
    };
    let root = id(&shell, "root");
    let state = shell.state().unwrap();
    let route = state
        .objects
        .iter()
        .find(|v| v["local_name"] == "management" && v["consumer"] == root)
        .unwrap();
    let reply = shell.submit(
        json!({"kind":"register-project","snapshots":[],"builtin":shell.context.builtin,"project":project,
            "request":{"sender":root,"caller":root,"conduit":route["id"],"target":route["target"],
                "operation":format!("{}#register.v1", shell.context.core_package)}}),
        &MissingExecutor,
    ).unwrap();
    assert_eq!(reply["accepted"], true, "{reply}");

    let runner = new_runner(&shell);
    let executor = Arc::new(ServingExecutor::new(runner.executor()));
    runner.set_completion_executor(Arc::downgrade(&(executor.clone() as Arc<dyn Executor>)));
    let object = json!({"object":{"kind":"Resource","name":"signed"}});
    let setup = invoke(
        &shell,
        executor.as_ref(),
        "root",
        "group.set-up.v1",
        object.clone(),
    );
    assert_eq!(outcome(&shell, &setup), "succeeded", "{setup}");
    assert_eq!(runner.running_count(), 1);

    shell.issue_client_token(&root).unwrap();
    let token = fs::read_to_string(parent.path().join("store/client-tokens").join(root)).unwrap();
    let response = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let stop = CancellationToken::new();
            let task = tokio::spawn(serve(shell.clone(), executor, stop.clone()));
            let url = &shell.config.controller_url;
            let http = reqwest::Client::builder().no_proxy().build().unwrap();
            wait_support::future("controller server port", wait_support::HANG, async {
                while http.get(url).send().await.is_err() {
                    assert!(
                        !task.is_finished(),
                        "controller server exited before binding"
                    );
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await;
            let mut client = ClientConfig::default();
            client.capabilities.elicitation =
                Some(ElicitationCapability::new().with_url(UrlElicitationCapability::new()));
            let transport = StreamableHttpClientTransport::with_client(
                http,
                StreamableHttpClientTransportConfig::with_uri(url.as_str()).auth_header(token),
            );
            let client = client
                .serve_with_lifecycle(
                    transport,
                    ClientLifecycleMode::Discover {
                        preferred_versions: vec![ProtocolVersion::V_2026_07_28],
                    },
                )
                .await
                .unwrap();
            let request = CallToolRequestParams::new("group.sign-in.v1")
                .with_arguments(object.as_object().unwrap().clone());
            let response = client.call_tool_once(request).await;
            client.cancel().await.unwrap();
            stop.cancel();
            task.await.unwrap().unwrap();
            response.unwrap()
        });
    if let CallToolResponse::Complete(result) = response {
        let reply = serde_json::to_value(result).unwrap();
        panic!(
            "expected a relayed sign-in URL, got outcome {} under {}",
            outcome(&shell, &reply),
            reply["structuredContent"]["diagnostics"][0]["ruleId"]
                .as_str()
                .unwrap_or("no rule")
        );
    }
    let CallToolResponse::InputRequired(result) = response else {
        panic!("expected an input-required sign-in result");
    };
    let requests = result.input_requests.unwrap();
    assert_eq!(requests.len(), 1);
    let request = serde_json::to_value(&requests["url"]).unwrap();
    assert_eq!(request["method"], "elicitation/create");
    assert_eq!(request["params"]["mode"], "url");
    assert_eq!(request["params"]["url"], DEVICE_LOGIN_URL);
}

// Completion transitions must pass through the serving decorator, even though the
// initial call returned Deferred on a different thread.
struct CompletionObserver(std::sync::atomic::AtomicUsize);
impl Executor for CompletionObserver {
    fn tools_changed(&self, _: &[Value]) -> conduitd::Result<()> {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(())
    }
}
#[test]
fn deferred_setup_and_dispatch_reenter_the_completion_executor() {
    let parent = tempfile::tempdir().unwrap();
    let shell = open(parent.path(), Config::default());
    register(&shell, parent.path(), false, "normal");
    let runner = new_runner(&shell);
    let observer = Arc::new(CompletionObserver(std::sync::atomic::AtomicUsize::new(0)));
    let executor: Arc<dyn Executor> = observer.clone();
    runner.set_completion_executor(Arc::downgrade(&executor));
    establish(&shell, &runner);
    until(
        "deferred_setup_and_dispatch_reenter_the_completion_executor: completion executor callback",
        || observer.0.load(std::sync::atomic::Ordering::SeqCst) == 2,
    );
    let reply = invoke(
        &shell,
        &runner,
        "agent-b",
        "project.file.read.v1",
        json!({"path":"hello.txt"}),
    );
    assert_eq!(outcome(&shell, &reply), "succeeded", "{reply}");
    until(
        "deferred_setup_and_dispatch_reenter_the_completion_executor: completion executor callback",
        || observer.0.load(std::sync::atomic::Ordering::SeqCst) == 3,
    );
}

#[test]
fn retirement_waiting_for_stop_settles_after_real_exit() {
    struct BeforeStop<'a>(&'a Runner, &'a Shell, &'a Path);
    impl Executor for BeforeStop<'_> {
        fn builtin_runner(
            &self,
            intent: &Value,
            identity: Option<&conduitd::RunIdentity>,
        ) -> conduitd::Result<Execution> {
            if intent["operation"]
                .as_str()
                .unwrap()
                .ends_with("#stop-instance.v1")
            {
                let instance = &intent["inputs"]["instance"];
                fs::write(self.2.join("shared/exit-now"), b"").unwrap();
                until("exit committed before stop", || {
                    self.1.state().unwrap().records.iter().any(|r| {
                        r["data"]["instance"] == *instance && r["data"]["endCause"] == "exited"
                    })
                });
            }
            self.0.builtin_runner(intent, identity)
        }
    }
    let parent = tempfile::tempdir().unwrap();
    let shell = open(parent.path(), Config::default());
    register(&shell, parent.path(), false, "exit-at-stop");
    let runner = new_runner(&shell);
    establish(&shell, &runner);
    let subject = id(&shell, "shared");
    let reply = invoke(
        &shell,
        &BeforeStop(&runner, &shell, parent.path()),
        "root",
        "root-workspace.retire.v1",
        json!({"object":{"kind":"Resource","name":"shared"}}),
    );
    assert_eq!(outcome(&shell, &reply), "succeeded", "{reply}");
    let state = shell.state().unwrap();
    let ends: Vec<_> = state
        .records
        .iter()
        .filter(|r| r["subject"] == subject && r["data"]["endCause"].is_string())
        .collect();
    assert_eq!(ends.len(), 1);
    assert_eq!(ends[0]["data"]["endCause"], "exited");
    assert_eq!(ends[0]["data"]["exitCode"], 0);
}

#[test]
fn runner_exit_observes_owned_runs_as_stopped() {
    let parent = tempfile::tempdir().unwrap();
    let shell = open(parent.path(), Config::default());
    register(&shell, parent.path(), false, "normal");
    let runner = new_runner(&shell);
    establish(&shell, &runner);
    assert_eq!(runner.running_count(), 2);
    drop(runner);
    for name in ["shared", "history"] {
        let at = shutdown_evidence(&shell, name).expect("confirmed teardown");
        chrono::DateTime::parse_from_rfc3339(&at).unwrap();
    }
}

// Shutdown records whether group absence was confirmed. The next boot owns the
// controller-restarted end and the authorization to restore a Resource.
fn shutdown_evidence(shell: &Shell, name: &str) -> Option<String> {
    let reply = invoke(
        shell,
        &MissingExecutor,
        "root",
        "root-workspace.inspect.v1",
        json!({"object":{"kind":"Resource","name":name}}),
    );
    assert_eq!(outcome(shell, &reply), "succeeded");
    teardown_evidence(
        &reply["structuredContent"]["status"],
        &id(shell, name),
        &shell.state().unwrap().records,
    )
}

fn teardown_evidence(status: &Value, object: &str, records: &[Value]) -> Option<String> {
    assert_eq!(status["state"], "ready");
    assert!(
        !status["conditions"]
            .as_array()
            .is_some_and(|a| a.iter().any(|c| c["type"] == "running"))
    );
    let current = &status["instance"];
    assert_eq!(current["state"], "unknown");
    assert_eq!(current["object"], object);
    assert_eq!(current["source"], current["machine"]);
    assert!(current.get("endCause").is_none());
    let mut observed = records.iter().filter(|r| {
        r["data"]["instance"] == current["id"]
            && r["subject"] == current["object"]
            && r["data"]["machine"] == current["machine"]
    });
    assert!(
        observed.clone().any(|r| r["data"]["state"] == "running"
            && r["time"].as_str() <= current["observedAt"].as_str())
    );
    let event = observed.find(|r| r["data"]["action"] == "instance-teardown")?;
    let absent = event["data"]["groupAbsent"].as_bool().unwrap();
    assert!(!observed.any(|r| r["data"]["action"] == "instance-teardown"));
    absent.then(|| event["time"].as_str().unwrap().to_owned())
}

#[test]
fn shutdown_reports_a_run_that_traps_term_stopped_after_kill() {
    let parent = tempfile::tempdir().unwrap();
    let grace = Duration::from_secs(2);
    let shell = open(
        parent.path(),
        Config {
            stop_grace: grace,
            ..Config::default()
        },
    );
    register(&shell, parent.path(), false, "trap-term");
    let runner = new_runner(&shell);
    establish(&shell, &runner);
    let before = chrono::Utc::now();
    let started = Instant::now();
    runner.shutdown();
    assert!(started.elapsed() >= grace);
    for name in ["shared", "history"] {
        assert!(parent.path().join(name).join("term").is_file());
        let pid = fs::read_to_string(parent.path().join(name).join("pid"))
            .unwrap()
            .parse::<i32>()
            .unwrap();
        assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
        assert_eq!(
            std::io::Error::last_os_error().raw_os_error(),
            Some(libc::ESRCH)
        );
        let at = shutdown_evidence(&shell, name).expect("confirmed teardown after KILL");
        let transitioned = chrono::DateTime::parse_from_rfc3339(&at).unwrap();
        assert!(transitioned.timestamp_millis() >= (before + grace).timestamp_millis());
    }
    assert!(runner.diagnostics().is_empty());
    runner.shutdown();
    assert!(runner.diagnostics().is_empty());
}

#[test]
fn shutdown_reports_a_run_that_exits_on_term_before_the_grace() {
    let parent = tempfile::tempdir().unwrap();
    let shell = open(
        parent.path(),
        Config {
            stop_grace: Duration::from_secs(120),
            ..Config::default()
        },
    );
    register(&shell, parent.path(), false, "normal");
    let runner = new_runner(&shell);
    establish(&shell, &runner);
    let started = Instant::now();
    runner.shutdown();
    assert!(started.elapsed() < Duration::from_secs(60));
    for name in ["shared", "history"] {
        assert!(shutdown_evidence(&shell, name).is_some());
    }
    assert!(runner.diagnostics().is_empty());
}

// Construct before starting either fixture, so even a failed setup assertion cleans up
// every escaped process that managed to publish its PID.
struct EscapedFixtures(PathBuf);
impl Drop for EscapedFixtures {
    fn drop(&mut self) {
        for name in ["shared", "history"] {
            if let Ok(pid) = fs::read_to_string(self.0.join(name).join("pid"))
                && let Ok(pid) = pid.parse::<i32>()
            {
                unsafe { libc::kill(pid, libc::SIGKILL) };
            }
        }
    }
}

#[test]
fn shutdown_bars_restart_for_a_group_not_seen_absent() {
    let parent = tempfile::tempdir().unwrap();
    let shell = open(
        parent.path(),
        Config {
            stop_grace: Duration::from_secs(1),
            ..Config::default()
        },
    );
    register(&shell, parent.path(), false, "zombie-in-group");
    let runner = new_runner(&shell);
    let _fixtures = EscapedFixtures(parent.path().into());
    establish(&shell, &runner);
    runner.shutdown();
    let diagnostics = runner.diagnostics();
    assert_eq!(diagnostics.len(), 2);
    for name in ["shared", "history"] {
        assert!(shutdown_evidence(&shell, name).is_none());
        let expected = format!(
            "the run of object {} was not seen to end within 3 seconds of KILL, so its stop was not recorded",
            id(&shell, name),
        );
        assert_eq!(
            diagnostics.iter().filter(|line| **line == expected).count(),
            1
        );
    }
    runner.shutdown();
    assert_eq!(runner.diagnostics(), diagnostics);
    let starts = || {
        shell
            .state()
            .unwrap()
            .records
            .iter()
            .filter(|r| r["data"]["action"] == "instance-state" && r["data"]["state"] == "starting")
            .count()
    };
    let before = starts();
    conduitd::store_checks::boot(&shell).unwrap();
    assert!(
        conduitd::store_checks::boot(&shell)
            .unwrap_err()
            .contains("INST-007")
    );
    for name in ["shared", "history"] {
        let reply = shell
            .submit(
                json!({"kind":"restart-resource","object":id(&shell,name)}),
                &runner,
            )
            .unwrap();
        assert_eq!(reply["outcome"], "unavailable", "{reply}");
        assert_eq!(reply["diagnostics"][0]["ruleId"], "INST-001");
        assert!(
            reply["diagnostics"][0]["message"]["text"]
                .as_str()
                .unwrap()
                .contains("stop to settle")
        );
    }
    assert!(conduit_controller::instances::pending(&shell.state().unwrap()).is_empty());
    assert_eq!(starts(), before);
}

// The same admitted executable must request setup and inspection (IFC-022).
// Check both prior runs before testing their one restart attempt (INST-007).
fn prepare_serve(store: &Path, shell: Shell, mode: &str) -> Value {
    let project = install_s1(&shell, store.parent().unwrap(), false, mode, true);
    drop(shell);
    let mut input = tempfile::tempfile().unwrap();
    serde_json::to_writer(&input, &project).unwrap();
    input.rewind().unwrap();
    let prepared = conduitd_support::command(store, "prepare", &[])
        .stdin(input)
        .output()
        .unwrap();
    assert!(
        prepared.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&prepared.stdout),
        String::from_utf8_lossy(&prepared.stderr)
    );
    let replies: Vec<Value> = String::from_utf8(prepared.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    for reply in &replies {
        assert_eq!(
            reply["_meta"]["io.github.shrav-k.conduit/outcome"], "succeeded",
            "{reply}"
        );
    }
    let state = conduitd::store_checks::committed_document(store);
    for name in ["shared", "history"] {
        let object = state["objects"]
            .as_array()
            .unwrap()
            .iter()
            .find(|o| o["kind"] == "Resource" && o["name"] == name && o.get("spec").is_none())
            .unwrap();
        let inspection = replies
            .iter()
            .map(|reply| &reply["structuredContent"])
            .find(|body| body["id"] == object["id"])
            .expect("signed Resource inspection after teardown");
        teardown_evidence(
            &inspection["status"],
            object["id"].as_str().unwrap(),
            state["records"].as_array().unwrap(),
        )
        .expect("confirmed teardown before restart");
        fs::remove_file(store.parent().unwrap().join(name).join("pid")).unwrap();
    }
    state
}

// A missing request produces no reply. In particular, setup opens the S1
// Agents' Conduits (CON-004) even though neither has a program (INST-012).
fn assert_serve_setups(state: &Value) {
    let objects = state["objects"].as_array().unwrap();
    let invocations = state["invocations"].as_array().unwrap();
    let mut missing = Vec::new();
    for (kind, name) in [
        ("Pool", "workspace"),
        ("Fleet", "s1"),
        ("Resource", "shared"),
        ("Resource", "history"),
        ("Agent", "agent-a"),
        ("Agent", "agent-b"),
    ] {
        let object = objects
            .iter()
            .find(|o| o["kind"] == kind && o["name"] == name && o.get("spec").is_none())
            .unwrap_or_else(|| panic!("missing {kind}/{name} after preparation"));
        let id = object["id"].as_str().unwrap();
        if !invocations.iter().any(|v| {
            v["object"] == id
                && v["operation"] == "github.com/shrav-k/conduit/core#set-up.v1"
                && v["state"] == "succeeded"
        }) {
            missing.push(name);
        }
    }
    assert!(
        missing.is_empty(),
        "missing successful signed setup for {missing:?}"
    );
}

fn assert_serve_boot(shell: &Shell, first: Option<&str>) {
    let state = shell.state().unwrap();
    let pending = conduit_controller::instances::pending(&state);
    assert_eq!(pending.len(), usize::from(first.is_some()));
    for name in ["shared", "history", "agent-a", "agent-b"] {
        let object = id(shell, name);
        let rows: Vec<_> = state
            .records
            .iter()
            .filter(|r| r["subject"] == object && r["data"]["action"] == "instance-state")
            .map(|r| &r["data"])
            .collect();
        let starts: Vec<_> = rows
            .iter()
            .filter(|r| r["state"] == "starting")
            .map(|r| &r["instance"])
            .collect();
        if name.starts_with("agent-") {
            assert!(starts.is_empty());
            continue;
        }
        let restarted = first.is_none_or(|x| x == name);
        assert_eq!(pending.contains(&object), !restarted);
        assert_eq!(starts.len(), 1 + usize::from(restarted), "{name}");
        let ends: Vec<_> = rows
            .iter()
            .filter(|r| r["state"] == "ended" || r["state"] == "lost")
            .collect();
        assert_eq!(ends.len(), 1, "{name}");
        assert_eq!(ends[0]["instance"], *starts[0]);
        assert_eq!(ends[0]["endCause"], "controller-restarted");
        if restarted {
            assert_ne!(starts[0], starts[1]);
        }
    }
}

#[test]
fn serve_signal_during_setup_ends_run_and_starts_no_later_part() {
    let parent = tempfile::tempdir_in(conduitd::store_checks::socket_root()).unwrap();
    let store = parent.path().join("store");
    let config = Config::default();
    let init = conduitd_support::command(&store, "init", &[])
        .output()
        .unwrap();
    assert!(
        init.status.success(),
        "{}",
        String::from_utf8_lossy(&init.stderr)
    );
    let shell = Shell::open_with_role(
        &store,
        boundary::context(&repository()).unwrap(),
        config,
        Some(&parent.path().join("config")),
    )
    .unwrap();
    let prepared = prepare_serve(&store, shell, "normal");
    assert_serve_setups(&prepared);
    for name in ["shared", "history"] {
        let dir = parent.path().join(name);
        fs::write(dir.join("mode"), "no-initialize").unwrap();
    }
    struct Server(std::process::Child);
    impl Drop for Server {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let mut server = Server(
        conduitd_support::command(&parent.path().join("store"), "serve", &[])
            .env("CONDUIT_CONFIG_DIR", parent.path().join("config"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(fs::File::create(parent.path().join("serve.stderr")).unwrap())
            .spawn()
            .unwrap(),
    );
    wait_support::until(
        "first setup run pid",
        wait_support::HANG,
        Duration::from_millis(10),
        || {
            if ["shared", "history"].iter().any(|name| {
                fs::read_to_string(parent.path().join(name).join("pid"))
                    .is_ok_and(|s| s.parse::<i32>().is_ok())
            }) {
                return true;
            }
            assert!(
                server.0.try_wait().unwrap().is_none(),
                "serve exited during setup: {}",
                fs::read_to_string(parent.path().join("serve.stderr")).unwrap()
            );
            false
        },
    );
    let first = ["shared", "history"]
        .into_iter()
        .find(|name| {
            fs::read_to_string(parent.path().join(name).join("pid"))
                .is_ok_and(|s| s.parse::<i32>().is_ok())
        })
        .unwrap();
    let pid: i32 = fs::read_to_string(parent.path().join(first).join("pid"))
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(
        unsafe { libc::kill(server.0.id() as i32, libc::SIGTERM) },
        0
    );
    let shutdown_started = Instant::now();
    let status = wait_support::child("serve exit during setup", wait_support::HANG, &mut server.0);
    eprintln!(
        "SIGTERM shutdown completed in {:?}",
        shutdown_started.elapsed()
    );
    assert!(status.success());
    until(
        "setup run process exit",
        || unsafe { libc::kill(pid, 0) } != 0,
    );
    for name in ["shared", "history"] {
        if name != first {
            assert!(!parent.path().join(name).join("pid").exists());
        }
    }
    let shell = Shell::open_with_role(
        &store,
        boundary::context(&repository()).unwrap(),
        Config::default(),
        Some(&parent.path().join("config")),
    )
    .unwrap();
    assert_serve_boot(&shell, Some(first));
    assert!(
        shell
            .state()
            .unwrap()
            .invocations
            .iter()
            .all(|v| v["state"] != "in-progress")
    );
}

#[test]
fn keyed_commands_read_discovery_once_per_run_and_withhold_undeclared_calls() {
    let extension = "io.github.shrav-k.conduit/implementation-interface";
    for (mode, advertised) in [("discovery-v0", true), ("discovery-missing", false)] {
        let parent = tempfile::tempdir().unwrap();
        let shell = open(parent.path(), Config::default());
        register(&shell, parent.path(), false, mode);
        let runner = new_runner(&shell);
        establish(&shell, &runner);

        for _ in 0..2 {
            let reply = invoke(
                &shell,
                &runner,
                "agent-b",
                "project.file.read.v1",
                json!({"path":"hello.txt"}),
            );
            if advertised {
                assert_eq!(outcome(&shell, &reply), "succeeded", "{reply}");
            } else {
                assert_eq!(
                    reply["_meta"]["io.github.shrav-k.conduit/reason"],
                    "unavailable"
                );
            }
        }
        let wire = lines(&parent.path().join("shared/wire.jsonl"));
        let traffic: Vec<_> = wire
            .iter()
            .filter(|v| matches!(v["method"].as_str(), Some("server/discover" | "tools/call")))
            .collect();
        assert_eq!(traffic[0]["method"], "server/discover");
        assert_eq!(traffic.len(), if advertised { 3 } else { 1 });
        for call in &traffic[1..] {
            assert_eq!(call["method"], "tools/call");
            assert_eq!(
                call["params"]["_meta"]["io.modelcontextprotocol/clientCapabilities"]["extensions"]
                    [extension]["revision"],
                "v0"
            );
        }
        if !advertised {
            let state = shell.state().unwrap();
            let retained: Vec<_> = state
                .records
                .iter()
                .filter(|record| {
                    record["data"]["operation"]
                        .as_str()
                        .is_some_and(|op| op.ends_with("#file.read.v1"))
                })
                .collect();
            assert!(
                !retained
                    .iter()
                    .any(|record| record["type"] == "invocation-dispatched")
            );
            assert_eq!(
                retained
                    .iter()
                    .filter(|record| {
                        record["type"] == "request-ended"
                            && record["data"]["missingExtension"] == extension
                    })
                    .count(),
                2
            );
        }
    }
}

#[test]
fn no_workload_dispatch_to_an_ended_instance() {
    let parent = tempfile::tempdir().unwrap();
    let shell = open(parent.path(), Config::default());
    register(&shell, parent.path(), false, "normal");
    let runner = new_runner(&shell);
    establish(&shell, &runner);
    let key =
        instance::instruction(&shell, &id(&shell, "shared"), "inspect")["instanceKey"].clone();
    let before = call_count(parent.path());
    // The peer stays open until shutdown, as when transport cleanup lags the end.
    let result = shell
        .submit(
            json!({"kind":"instance-observed", "key":key, "observation":{
                "state":"ended", "end":{"endCause":"exited","exitCode":0}
            }}),
            &MissingExecutor,
        )
        .unwrap();
    assert_eq!(result["accepted"], true);
    let inspection = invoke(
        &shell,
        &runner,
        "root",
        "root-workspace.inspect.v1",
        json!({"object":{"kind":"Resource","name":"shared"}}),
    );
    let k = &inspection["structuredContent"]["status"]["instance"];
    assert_eq!(k["id"], key["instance"]);
    assert_eq!(k["state"], "ended");
    let reply = invoke(
        &shell,
        &runner,
        "agent-b",
        "project.file.read.v1",
        json!({"path":"hello.txt"}),
    );
    let after = call_count(parent.path());
    runner.shutdown();
    assert_eq!(
        after,
        before,
        "unexpected wire dispatch after end, outcome {}",
        outcome(&shell, &reply)
    );
    assert_eq!(
        reply["structuredContent"]["diagnostics"][0]["ruleId"], "INST-004",
        "{reply}"
    );
}

#[test]
fn plain_wire_environment_workdir_records_and_restart() {
    let parent = tempfile::tempdir().unwrap();
    let shell = open(parent.path(), Config::default());
    register(&shell, parent.path(), false, "normal");
    let runner = new_runner(&shell);
    establish(&shell, &runner);
    assert_eq!(runner.running_count(), 2);
    let inspection = invoke(
        &shell,
        &runner,
        "root",
        "root-workspace.inspect.v1",
        json!({"object":{"kind":"Resource","name":"shared"}}),
    );
    assert_eq!(outcome(&shell, &inspection), "succeeded");
    assert!(
        inspection["structuredContent"]["declared"]
            .get("past_conditions")
            .is_none()
    );
    let current = &inspection["structuredContent"]["status"]["instance"];
    assert_eq!(current["state"], "running");
    assert_eq!(current["object"], id(&shell, "shared"));
    assert!(current["id"].is_string() && current["observedAt"].is_string());
    assert_eq!(current["source"], current["machine"]);
    let reply = invoke(
        &shell,
        &runner,
        "agent-b",
        "project.file.read.v1",
        json!({"path":"hello.txt"}),
    );
    assert_eq!(outcome(&shell, &reply), "succeeded", "{reply}");
    let wire = lines(&parent.path().join("shared/wire.jsonl"));
    let init = wire.iter().find(|v| v["method"] == "initialize").unwrap();
    assert!(init["params"]["capabilities"].get("roots").is_none());
    let call = wire.iter().find(|v| v["method"] == "tools/call").unwrap();
    assert_eq!(
        call["params"],
        json!({"name":"read_text_file","arguments":{"path":"hello.txt"}})
    );
    let environment: Value =
        serde_json::from_slice(&fs::read(parent.path().join("shared/environment.json")).unwrap())
            .unwrap();
    for key in environment.as_object().unwrap().keys() {
        // Apple's test harness adds this in-process. The exec-boundary test below
        // independently checks the environment delivered by the production spawn path.
        if cfg!(target_os = "macos") && key == "__CF_USER_TEXT_ENCODING" {
            continue;
        }
        assert!(
            [
                "HOME",
                "LOGNAME",
                "PATH",
                "SHELL",
                "TERM",
                "USER",
                "TEST_ROOT",
                "CONDUIT_URL",
                "CONDUIT_IDENTITY_DIR",
                &conduit_controller::run_variables()["isolationVariable"],
                &conduit_controller::run_variables()["homeDirVariable"]
            ]
            .contains(&key.as_str()),
            "unexpected environment name: {key}"
        );
    }
    assert!(environment.get("GITHUB_TOKEN").is_none());
    assert!(environment[&conduit_controller::run_variables()["isolationVariable"]] == "none");
    assert_eq!(environment["CONDUIT_URL"], shell.config.controller_url);
    let state_variable = &conduit_controller::run_variables()["homeDirVariable"];
    let state_dir = PathBuf::from(environment[state_variable].as_str().unwrap());
    assert_eq!(
        state_dir,
        parent
            .path()
            .join("store/objects")
            .join(id(&shell, "shared"))
    );
    assert_eq!(
        fs::metadata(&state_dir).unwrap().permissions().mode() & 0o777,
        0o700
    );
    assert_eq!(fs::read_dir(&state_dir).unwrap().count(), 0);
    let history_env: Value =
        serde_json::from_slice(&fs::read(parent.path().join("history/environment.json")).unwrap())
            .unwrap();
    assert_ne!(environment[state_variable], history_env[state_variable]);
    fs::write(state_dir.join("synthetic-state"), "persists").unwrap();
    let cwd: Value =
        serde_json::from_slice(&fs::read(parent.path().join("shared/cwd.json")).unwrap()).unwrap();
    assert_eq!(cwd["mode"], 0o700);
    assert_eq!(cwd["empty"], true);
    assert!(
        Path::new(cwd["path"].as_str().unwrap())
            .starts_with(parent.path().join("store/work").canonicalize().unwrap())
    );
    let state = shell.state().unwrap();
    let invocation = state
        .invocations
        .iter()
        .find(|v| {
            v["target"] == id(&shell, "shared")
                && v["operation"] == "example.org/s1/filesystem#file.read.v1"
        })
        .unwrap();
    assert_eq!(invocation["attempt"], 1);
    assert_eq!(
        state
            .records
            .iter()
            .filter(
                |r| r["type"] == "invocation-ended" && r["data"]["invocation"] == invocation["id"]
            )
            .count(),
        1
    );
    let pid = fs::read_to_string(parent.path().join("shared/pid"))
        .unwrap()
        .parse::<i32>()
        .unwrap();
    drop(shell);
    until(
        "plain_wire_environment_workdir_records_and_restart: process exit",
        || unsafe { libc::kill(pid, 0) } != 0,
    ); // Runner may still be held.
    drop(runner);
    let shell = open(parent.path(), Config::default());
    let runner = new_runner(&shell);
    let inspect = instance::instruction(&shell, &id(&shell, "shared"), "inspect");
    assert!(
        matches!(runner.builtin_runner(&inspect,None).unwrap(),Execution::SetupReport(v) if v["state"]=="gone")
    );
    assert_eq!(
        outcome(&shell, &setup(&shell, &runner, "shared")),
        "succeeded"
    );
    let mut old = inspect.clone();
    old["operation"] = json!(format!("{}#stop-instance.v1", shell.context.core_package));
    let new = instance::instruction(&shell, &id(&shell, "shared"), "inspect");
    assert_ne!(new["inputs"]["instance"], old["inputs"]["instance"]);
    assert!(
        matches!(runner.builtin_runner(&old,None).unwrap(), Execution::SetupReport(v) if v["outcome"]=="succeeded")
    );
    old["instanceKey"]["placement"] = json!("different");
    assert!(runner.builtin_runner(&old, None).is_err());
    old["instanceKey"]["instance"] = json!("never-issued");
    old["inputs"]["instance"] = json!("never-issued");
    assert!(runner.builtin_runner(&old, None).is_err());
    assert!(
        matches!(runner.builtin_runner(&new,None).unwrap(), Execution::SetupReport(v) if v["state"]=="running")
    );
    let restarted_env: Value =
        serde_json::from_slice(&fs::read(parent.path().join("shared/environment.json")).unwrap())
            .unwrap();
    assert_eq!(restarted_env[state_variable], environment[state_variable]);
    assert_eq!(
        fs::read_to_string(state_dir.join("synthetic-state")).unwrap(),
        "persists"
    );
    let retired = invoke(
        &shell,
        &runner,
        "root",
        "root-workspace.retire.v1",
        json!({"object":{"kind":"Resource","name":"shared"}}),
    );
    assert_eq!(outcome(&shell, &retired), "succeeded", "{retired}");
    // LIF-035 preserves Resource data until a confirmed purge.
    assert!(state_dir.is_dir());
    let object = json!({"kind":"Resource","name":"shared"});
    let inspected = invoke(
        &shell,
        &runner,
        "root",
        "root-workspace.inspect.v1",
        json!({"object":object}),
    );
    let status = &inspected["structuredContent"]["status"];
    assert_eq!(status["state"], "retired", "{inspected}");
    assert_eq!(status["shutdown"], "confirmed", "{inspected}");
    assert_eq!(status["removalBlocker"], "resource-data", "{inspected}");
    assert_eq!(
        status["removal"],
        "Resource data remains. Have root use purge.v1 before unregistering."
    );
    assert_eq!(status["instance"]["endCause"], "retired");
    let revision = shell
        .state()
        .unwrap()
        .objects
        .iter()
        .find(|o| o["id"] == id(&shell, "shared"))
        .unwrap()["revision"]
        .clone();
    let before_unregister = shell.state().unwrap().records.len();
    let removed = invoke(
        &shell,
        &runner,
        "root",
        "management.unregister.v1",
        json!({"object":object,"revision":revision}),
    );
    assert_eq!(
        removed["_meta"][format!("{}reason", shell.context.meta_prefix)],
        "refused",
        "{removed}"
    );
    assert_eq!(
        removed["structuredContent"]["diagnostics"][0]["ruleId"],
        "LIF-035"
    );
    assert!(
        removed["structuredContent"]["diagnostics"][0]["message"]["text"]
            .as_str()
            .unwrap()
            .contains("purge.v1")
    );
    assert!(
        shell
            .state()
            .unwrap()
            .records
            .iter()
            .skip(before_unregister)
            .all(|r| r["type"] != "invocation-dispatched" && r["type"] != "provider-call")
    );
    assert_eq!(
        fs::read_to_string(state_dir.join("synthetic-state")).unwrap(),
        "persists"
    );
}

// The wire shows the deadline's cancellation sent, for the held request and with its reason, and
// before the next call on the run. That it comes before the missing report rests on the code
// order in `Inner::dispatch_later` (src/runner.rs:1151-1187), which awaits the send before it
// calls `shell.complete`.
#[test]
fn dispatch_deadline_cancels_the_held_request_before_the_next_call() {
    for mode in ["hang", "repair-list-hang"] {
        let parent = tempfile::tempdir().unwrap();
        let shell = open(
            parent.path(),
            Config {
                call_timeout: Duration::from_secs(1),
                ..Config::default()
            },
        );
        register(&shell, parent.path(), false, mode);
        let runner = new_runner(&shell);
        assert_eq!(
            outcome(&shell, &setup(&shell, &runner, "workspace")),
            "succeeded"
        );
        assert_eq!(
            outcome(&shell, &setup(&shell, &runner, "shared")),
            "succeeded"
        );
        setup(&shell, &runner, "agent-b");
        let (tool, args, held_method) = if mode == "hang" {
            (
                "project.file.write.v1",
                json!({"path":"x","content":"y"}),
                "tools/call",
            )
        } else {
            ("project.file.read.v1", json!({"path":"x"}), "tools/list")
        };
        let reply = shell
            .begin(input(&shell, "agent-b", tool, args), &runner)
            .unwrap()
            .wait()
            .unwrap();
        assert_eq!(outcome(&shell, &reply), "unknown", "{mode}: {reply}");

        let second = shell
            .begin(
                input(
                    &shell,
                    "agent-b",
                    "project.file.read.v1",
                    json!({"path":"y"}),
                ),
                &runner,
            )
            .unwrap();
        until(
            "dispatch_deadline_cancels_the_held_request_before_the_next_call: provider call count",
            || call_count(parent.path()) == 2,
        );
        let wire = lines(&parent.path().join("shared/wire.jsonl"));
        let cancellation = wire
            .iter()
            .position(|v| v["method"] == "notifications/cancelled")
            .expect("deadline must send notifications/cancelled");
        let held = wire.iter().find(|v| v["method"] == held_method).unwrap();
        assert_eq!(wire[cancellation]["params"]["requestId"], held["id"]);
        assert_eq!(
            wire[cancellation]["params"]["reason"],
            "call deadline exceeded"
        );
        let calls = wire
            .iter()
            .enumerate()
            .filter(|(_, v)| v["method"] == "tools/call")
            .map(|(index, _)| index)
            .collect::<Vec<_>>();
        assert_eq!(calls.len(), 2, "{mode}");
        assert!(cancellation < calls[1], "{mode}");
        assert_eq!(
            wire.iter().filter(|v| v["method"] == "tools/list").count(),
            usize::from(mode == "repair-list-hang"),
            "{mode}"
        );
        second.wait().unwrap();
    }
}

// The run closed its standard input while holding the call, so the deadline's cancellation
// cannot be written. The call is still reported missing, and one fixed line names the invocation.
#[test]
fn dispatch_deadline_reports_a_cancellation_that_could_not_be_sent() {
    let parent = tempfile::tempdir().unwrap();
    let shell = open(
        parent.path(),
        Config {
            call_timeout: Duration::from_secs(1),
            ..Config::default()
        },
    );
    register(&shell, parent.path(), false, "hang-closed-stdin");
    let runner = new_runner(&shell);
    assert_eq!(
        outcome(&shell, &setup(&shell, &runner, "workspace")),
        "succeeded"
    );
    assert_eq!(
        outcome(&shell, &setup(&shell, &runner, "shared")),
        "succeeded"
    );
    setup(&shell, &runner, "agent-b");
    let ticket = shell
        .begin(
            input(
                &shell,
                "agent-b",
                "project.file.write.v1",
                json!({"path":"x","content":"y"}),
            ),
            &runner,
        )
        .unwrap();
    let invocation = ticket.invocation().unwrap().to_owned();
    let reply = ticket.wait().unwrap();
    assert_eq!(outcome(&shell, &reply), "unknown", "{reply}");
    assert_eq!(
        runner.diagnostics(),
        [format!(
            "the call of invocation {invocation} passed its deadline and its cancellation could not be sent"
        )]
    );
    assert_eq!(call_count(parent.path()), 1);
}

#[test]
fn implementation_input_request_reaches_the_core_and_its_retry_is_sent_as_written() {
    let parent = tempfile::tempdir().unwrap();
    let shell = open(parent.path(), Config::default());
    register(&shell, parent.path(), false, "input-required");
    let runner = new_runner(&shell);
    for name in ["workspace", "shared"] {
        let reply = setup(&shell, &runner, name);
        assert_eq!(outcome(&shell, &reply), "succeeded", "{name}: {reply}");
    }
    setup(&shell, &runner, "agent-b");

    let ticket = shell
        .begin(
            input(
                &shell,
                "agent-b",
                "project.file.read.v1",
                json!({"path":"x"}),
            ),
            &runner,
        )
        .unwrap();
    let invocation = ticket.invocation().unwrap().to_owned();
    let reply = ticket.wait().unwrap();
    assert_eq!(outcome(&shell, &reply), "unknown", "{reply}");
    assert!(
        reply["structuredContent"]["diagnostics"]
            .as_array()
            .is_some_and(|diagnostics| diagnostics.iter().any(|diagnostic| {
                diagnostic["ruleId"] == "IFC-016"
                    && diagnostic["message"]["text"]
                        .as_str()
                        .is_some_and(|text| text.contains("the object's Type states no signIn"))
            })),
        "{reply}"
    );
    let reply_text = reply.to_string();
    assert!(!reply_text.contains("impl-state-1"));
    assert!(!reply_text.contains("example.org/authorize"));

    let wire_path = parent.path().join("shared/wire.jsonl");
    let wire = lines(&wire_path);
    let first = wire.iter().find(|v| v["method"] == "tools/call").unwrap();
    assert_eq!(
        first["params"],
        json!({"name":"read_text_file","arguments":{"path":"x"}})
    );
    let protocol_version = wire
        .iter()
        .find(|v| v["method"] == "initialize")
        .map_or(&Value::Null, |v| &v["params"]["protocolVersion"]);
    eprintln!("initialize protocolVersion: {protocol_version}");

    let mut params = first["params"].clone();
    params["requestState"] = json!("impl-state-1");
    params["inputResponses"] = json!({"sign-in":{"action":"accept"}});
    let retry = json!({
        "epoch": 1, "kind": "dispatch",
        "invocation": invocation,
        "attempt": 1,
        "target": id(&shell, "shared"),
        "call": {"method":"tools/call","params":params}
    });
    // IFC-016 ended the original invocation. No stop was requested and a
    // returned requestState cannot reopen that attempt (OPS-013).
    let error = runner.dispatch(&retry).err().expect("ended attempt");
    assert!(error.contains("OPS-013"), "{error}");
    assert_eq!(call_count(parent.path()), 1);

    // Test the transport with the same parameters on a live instruction.
    // Only the controller supplies the attempt, target and epoch.
    struct Retry<'a> {
        runner: &'a Runner,
        params: &'a Value,
    }
    impl Executor for Retry<'_> {
        fn dispatch(&self, intent: &Value) -> conduitd::Result<Execution> {
            let mut call = intent.clone();
            assert_eq!(call["call"]["method"], "tools/call");
            call["call"]["params"] = self.params.clone();
            self.runner.dispatch(&call)
        }
    }
    let adapter = Retry {
        runner: &runner,
        params: &params,
    };
    let request = input(
        &shell,
        "agent-b",
        "project.file.read.v1",
        json!({"path":"x"}),
    );
    let live = shell.submit(request.clone(), &adapter).unwrap();
    assert_eq!(outcome(&shell, &live), "succeeded", "{live}");
    assert_eq!(call_count(parent.path()), 2);
    let wire = lines(&wire_path);
    let second = wire
        .iter()
        .filter(|v| v["method"] == "tools/call")
        .nth(1)
        .unwrap();
    assert_eq!(second["params"], params);

    // Compete for the writer. A stop can refuse a fresh start or allow
    // the acquired call to finish. Check the durable result against the wire.
    let barrier = std::sync::Barrier::new(2);
    let answer = std::thread::scope(|s| {
        let start = s.spawn(|| {
            barrier.wait();
            shell.submit(request, &adapter).unwrap()
        });
        barrier.wait();
        shell
            .submit(json!({"kind":"stop","means":"token"}), &runner)
            .unwrap();
        start.join().unwrap()
    });
    let count = call_count(parent.path());
    if outcome(&shell, &answer) == "succeeded" {
        assert_eq!(count, 3);
        assert_eq!(
            lines(&wire_path)
                .iter()
                .filter(|v| v["method"] == "tools/call")
                .nth(2)
                .unwrap()["params"],
            params
        );
    } else {
        assert_eq!(
            answer["_meta"][format!("{}reason", shell.context.meta_prefix)],
            "unavailable",
            "{answer}"
        );
        assert_eq!(
            answer["structuredContent"]["diagnostics"][0]["ruleId"], "OPS-037",
            "{answer}"
        );
        assert_eq!(count, 2);
    }
}

#[test]
fn deadlines_exit_repair_write_and_cancel() {
    for mode in [
        "no-initialize",
        "hang",
        "exit",
        "repair",
        "repair-list-error",
        "error-write",
        "cancel",
    ] {
        let parent = tempfile::tempdir().unwrap();
        let shell = open(
            parent.path(),
            Config {
                initialize_timeout: if mode == "no-initialize" {
                    Duration::from_secs(1)
                } else {
                    wait_support::HANG
                },
                call_timeout: if mode == "hang" {
                    Duration::from_millis(400)
                } else {
                    wait_support::HANG
                },
                ..Config::default()
            },
        );
        register(&shell, parent.path(), false, mode);
        let runner = new_runner(&shell);
        assert_eq!(
            outcome(&shell, &setup(&shell, &runner, "workspace")),
            "succeeded"
        );
        let reply = setup(&shell, &runner, "shared");
        if mode == "no-initialize" {
            // The program may have acted before the initialization deadline (OPS-004).
            assert_eq!(outcome(&shell, &reply), "unknown");
            assert_eq!(runner.running_count(), 0);
            continue;
        }
        assert_eq!(outcome(&shell, &reply), "succeeded", "{reply}");
        setup(&shell, &runner, "agent-b");
        let write = mode == "error-write";
        let tool = if write {
            "project.file.write.v1"
        } else {
            "project.file.read.v1"
        };
        let args = if write {
            json!({"path":"x","content":"y"})
        } else {
            json!({"path":"x"})
        };
        let ticket = shell
            .begin(input(&shell, "agent-b", tool, args), &runner)
            .unwrap();
        if mode == "cancel" {
            until(
                "deadlines_exit_repair_write_and_cancel: provider call count",
                || call_count(parent.path()) == 1,
            );
            shell
                .submit(
                    json!({"kind":"cancel","invocation":ticket.invocation().unwrap()}),
                    &runner,
                )
                .unwrap();
            until(
                "deadlines_exit_repair_write_and_cancel: provider cancellation notification",
                || {
                    lines(&parent.path().join("shared/wire.jsonl"))
                        .iter()
                        .any(|v| v["method"] == "notifications/cancelled")
                },
            );
            let wire = lines(&parent.path().join("shared/wire.jsonl"));
            assert_eq!(
                wire.iter().find(|v| v["method"] == "tools/call").unwrap()["id"],
                wire.iter()
                    .find(|v| v["method"] == "notifications/cancelled")
                    .unwrap()["params"]["requestId"]
            );
        }
        let reply = ticket.wait().unwrap();
        assert_eq!(
            outcome(&shell, &reply),
            if mode == "repair" {
                "succeeded"
            } else {
                "unknown"
            },
            "{mode}: {reply}"
        );
        let wire = lines(&parent.path().join("shared/wire.jsonl"));
        assert_eq!(
            wire.iter().filter(|v| v["method"] == "tools/call").count(),
            if mode == "repair" { 2 } else { 1 }
        );
        assert_eq!(
            wire.iter().filter(|v| v["method"] == "tools/list").count(),
            usize::from(mode.starts_with("repair"))
        );
        if mode == "exit" {
            let intent = instance::instruction(&shell, &id(&shell, "shared"), "inspect");
            // The transport can close before the guard is reaped. Wait for
            // absence of this reservation, not merely completion of the call.
            until(
                "exit inspection confirms the original Instance gone",
                || {
                    let Execution::SetupReport(report) =
                        runner.builtin_runner(&intent, None).unwrap()
                    else {
                        panic!("missing inspection after exit");
                    };
                    assert_eq!(report["instance"], intent["inputs"]["instance"]);
                    report["state"] == "gone"
                },
            );
        }
    }
}

#[test]
fn cancel_setup_initializing_starts_no_later_part() {
    let parent = tempfile::tempdir().unwrap();
    let shell = open(parent.path(), Config::default());
    register(&shell, parent.path(), false, "no-initialize");
    let runner = new_runner(&shell);
    setup(&shell, &runner, "workspace");
    let ticket = shell
        .begin(
            input(
                &shell,
                "root",
                "root-workspace.set-up.v1",
                json!({"object":{"kind":"Resource","name":"shared"}}),
            ),
            &runner,
        )
        .unwrap();
    until(
        "cancel_setup_initializing_starts_no_later_part: provider pid file",
        || {
            fs::read_to_string(parent.path().join("shared/pid"))
                .is_ok_and(|s| s.parse::<i32>().is_ok())
        },
    );
    let pid = fs::read_to_string(parent.path().join("shared/pid"))
        .unwrap()
        .parse::<i32>()
        .unwrap();
    shell
        .submit(
            json!({"kind":"cancel","invocation":ticket.invocation().unwrap()}),
            &runner,
        )
        .unwrap();
    assert_eq!(outcome(&shell, &ticket.wait().unwrap()), "unknown");
    until(
        "cancel_setup_initializing_starts_no_later_part: process exit",
        || unsafe { libc::kill(pid, 0) } != 0,
    );
    assert_eq!(runner.running_count(), 0);
    assert!(!parent.path().join("history/pid").exists());
}

#[test]
#[ignore = "controller process fixture, spawned to test SIGKILL"]
fn controller_child() {
    let parent = PathBuf::from(std::env::var("WO021_CONTROLLER_TEST_PARENT").unwrap());
    let shell = open(&parent, Config::default());
    register(&shell, &parent, false, "descendant");
    let runner = new_runner(&shell);
    setup(&shell, &runner, "workspace");
    assert_eq!(
        outcome(&shell, &setup(&shell, &runner, "shared")),
        "succeeded"
    );
    fs::write(parent.join("ready"), b"ready").unwrap();
    loop {
        std::thread::park();
    }
}
fn entry_names(path: &Path) -> std::collections::BTreeSet<String> {
    fs::read_dir(path)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect()
}
fn canonical_uuid(name: &str) -> bool {
    uuid::Uuid::parse_str(name).is_ok_and(|id| id.to_string() == name)
}

#[test]
fn a_killed_run_leaves_nothing_after_the_next_open() {
    let parent = tempfile::tempdir().unwrap();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "controller_child", "--ignored", "--nocapture"])
        .env("WO021_CONTROLLER_TEST_PARENT", parent.path())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    until(
        "a_killed_run_leaves_nothing_after_the_next_open: controller readiness file",
        || parent.path().join("ready").is_file(),
    );
    let store = parent.path().join("store");
    for name in ["runs", "work", "run-groups"] {
        assert!(!entry_names(&store.join(name)).is_empty());
    }
    let pids: Vec<i32> = ["pid", "descendant-pid"]
        .into_iter()
        .map(|name| {
            fs::read_to_string(parent.path().join("shared").join(name))
                .unwrap()
                .parse()
                .unwrap()
        })
        .collect();
    child.kill().unwrap();
    child.wait().unwrap();
    for pid in pids {
        until(
            "a_killed_run_leaves_nothing_after_the_next_open: process exit",
            || unsafe { libc::kill(pid, 0) } != 0,
        );
    }
    let old_program = store
        .join("programs")
        .join(uuid::Uuid::new_v4().to_string());
    fs::create_dir_all(old_program.join("bin")).unwrap();
    fs::write(old_program.join("bin/worker"), b"old program").unwrap();
    fs::create_dir_all(store.join("programs/kept")).unwrap();
    let old_bridge = store
        .join("http-bridges")
        .join(uuid::Uuid::new_v4().to_string());
    fs::create_dir_all(&old_bridge).unwrap();
    for name in ["pin", "peer-proved"] {
        fs::write(old_bridge.join(name), format!("{}\n", "0".repeat(64))).unwrap();
    }
    let outside = parent.path().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("kept"), b"outside").unwrap();
    std::os::unix::fs::symlink(
        &outside,
        store.join("work").join(uuid::Uuid::new_v4().to_string()),
    )
    .unwrap();
    let old_identity = store.join("runs").join(uuid::Uuid::new_v4().to_string());
    fs::create_dir(&old_identity).unwrap();
    let outside_file = parent.path().join("outside-file");
    fs::write(&outside_file, b"file").unwrap();
    std::os::unix::fs::symlink(&outside_file, old_identity.join("link")).unwrap();
    let id = uuid::Uuid::parse_str("abcdefab-cdef-4abc-8def-abcdefabcdef").unwrap();
    let other_names = [id.to_string().to_uppercase(), id.simple().to_string()];
    for name in &other_names {
        fs::create_dir(store.join("work").join(name)).unwrap();
    }
    let objects = entry_names(&store.join("objects"));
    let shell = open(parent.path(), Config::default());
    assert!(old_identity.exists());
    conduitd::store_checks::boot(&shell).unwrap();
    for name in ["runs", "work", "run-groups", "http-bridges"] {
        assert!(
            !entry_names(&store.join(name))
                .iter()
                .any(|name| canonical_uuid(name)),
            "leftover in {name}"
        );
    }
    assert_eq!(
        entry_names(&store.join("work")),
        other_names.into_iter().collect()
    );
    assert_eq!(
        entry_names(&store.join("programs")),
        ["kept".to_owned()].into_iter().collect()
    );
    assert_eq!(fs::read(outside.join("kept")).unwrap(), b"outside");
    assert_eq!(fs::read(outside_file).unwrap(), b"file");
    assert_eq!(entry_names(&store.join("objects")), objects);
}

#[test]
fn a_running_runs_directories_are_never_removed() {
    let parent = tempfile::tempdir().unwrap();
    let shell = open(parent.path(), Config::default());
    register(&shell, parent.path(), false, "success");
    let runner = new_runner(&shell);
    establish(&shell, &runner);
    let paths = |name: &str| {
        let root = parent.path().join(name);
        let cwd: Value = serde_json::from_slice(&fs::read(root.join("cwd.json")).unwrap()).unwrap();
        let environment: Value =
            serde_json::from_slice(&fs::read(root.join("environment.json")).unwrap()).unwrap();
        [
            PathBuf::from(cwd["path"].as_str().unwrap()),
            PathBuf::from(environment["CONDUIT_IDENTITY_DIR"].as_str().unwrap()),
        ]
    };
    let shared = paths("shared");
    let history = paths("history");
    let reply = invoke(
        &shell,
        &runner,
        "root",
        "root-workspace.inspect.v1",
        json!({"object":{"kind":"Resource","name":"shared"}}),
    );
    assert_eq!(outcome(&shell, &reply), "succeeded");
    let reply = invoke(
        &shell,
        &runner,
        "agent-b",
        "project.file.read.v1",
        json!({"path":"hello.txt"}),
    );
    assert_eq!(outcome(&shell, &reply), "succeeded");
    let second = new_runner(&shell);
    assert!(shared.iter().chain(&history).all(|path| path.exists()));
    drop(second);
    let groups = parent.path().join("store/run-groups");
    let count = entry_names(&groups).len();
    let stop = instance::instruction(&shell, &id(&shell, "history"), "stop");
    runner.builtin_runner(&stop, None).unwrap();
    until(
        "a_running_runs_directories_are_never_removed: stopped run's directories and group removal",
        || history.iter().all(|path| !path.exists()) && entry_names(&groups).len() == count - 1,
    );
    assert!(shared.iter().all(|path| path.exists()));
    let inspect = instance::instruction(&shell, &id(&shell, "shared"), "inspect");
    assert!(
        matches!(runner.builtin_runner(&inspect,None).unwrap(),Execution::SetupReport(v) if v["state"]=="running")
    );
    drop(runner);
    for name in ["runs", "work", "run-groups"] {
        assert!(
            entry_names(&parent.path().join("store").join(name)).is_empty(),
            "leftover in {name}"
        );
    }
}

#[test]
fn replaced_run_entry_never_removes_a_live_runs_work() {
    let parent = tempfile::tempdir().unwrap();
    let shell = open(parent.path(), Config::default());
    register(&shell, parent.path(), false, "normal");
    let runner = new_runner(&shell);
    for name in ["workspace", "shared", "history"] {
        assert_eq!(outcome(&shell, &setup(&shell, &runner, name)), "succeeded");
    }
    let work = |name: &str| {
        let cwd: Value =
            serde_json::from_slice(&fs::read(parent.path().join(name).join("cwd.json")).unwrap())
                .unwrap();
        PathBuf::from(cwd["path"].as_str().unwrap())
    };
    let ended = work("shared");
    let live = work("history");
    fs::write(live.join("marker"), b"live run").unwrap();
    fs::rename(&ended, ended.parent().unwrap().join("kept-ended")).unwrap();
    fs::rename(&live, &ended).unwrap();
    let stop = instance::instruction(&shell, &id(&shell, "shared"), "stop");
    runner.builtin_runner(&stop, None).unwrap();
    until(
        "replaced_run_entry_never_removes_a_live_runs_work: stopped run's group removal",
        || entry_names(&parent.path().join("store/run-groups")).len() == 1,
    );
    assert!(
        ended.join("marker").exists(),
        "stopping one run removed a live run's replacement work directory"
    );
    let inspect = instance::instruction(&shell, &id(&shell, "history"), "inspect");
    assert!(
        matches!(runner.builtin_runner(&inspect,None).unwrap(),Execution::SetupReport(v) if v["state"]=="running")
    );
    assert_eq!(fs::read(ended.join("marker")).unwrap(), b"live run");
    fs::rename(&ended, &live).unwrap();
}

#[test]
fn killed_controller_ends_run_and_descendant_and_does_not_pass_token() {
    let parent = tempfile::tempdir().unwrap();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "controller_child", "--ignored", "--nocapture"])
        .env("WO021_CONTROLLER_TEST_PARENT", parent.path())
        .env("GITHUB_TOKEN", "synthetic-controller-token-sentinel")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    // FST-002's expanded first-start publication and setup happen in the child.
    // Startup and post-kill waits guard progress, without asserting its speed.
    until(
        "killed_controller_ends_run_and_descendant_and_does_not_pass_token: controller readiness file",
        || parent.path().join("ready").is_file(),
    );
    let environment: Value =
        serde_json::from_slice(&fs::read(parent.path().join("shared/environment.json")).unwrap())
            .unwrap();
    assert!(environment.get("GITHUB_TOKEN").is_none());
    let pids: Vec<i32> = ["pid", "descendant-pid"]
        .into_iter()
        .map(|name| {
            fs::read_to_string(parent.path().join("shared").join(name))
                .unwrap()
                .parse()
                .unwrap()
        })
        .collect();
    child.kill().unwrap();
    child.wait().unwrap();
    for pid in pids {
        until(
            "killed_controller_ends_run_and_descendant_and_does_not_pass_token: process exit",
            || unsafe { libc::kill(pid, 0) } != 0,
        );
    }
    let shell = open(parent.path(), Config::default());
    let runner = new_runner(&shell);
    let inspect = instance::instruction(&shell, &id(&shell, "shared"), "inspect");
    assert!(
        matches!(runner.builtin_runner(&inspect,None).unwrap(),Execution::SetupReport(v) if v["state"]=="gone")
    );
}

#[test]
fn unsupported_registry_reports_its_name_without_starting() {
    let parent = tempfile::tempdir().unwrap();
    let shell = open(parent.path(), Config::default());
    register(&shell, parent.path(), true, "unsupported-registry");
    let runner = new_runner(&shell);
    setup(&shell, &runner, "workspace");
    let reply = setup(&shell, &runner, "shared");
    assert_eq!(outcome(&shell, &reply), "failed");
    assert!(
        runner
            .diagnostics()
            .iter()
            .any(|d| d.contains("unsupported registryType") && d.contains("pypi"))
    );
    assert_eq!(runner.running_count(), 0);
}

#[test]
fn dropping_runner_during_initialize_ends_group_with_shell_still_open() {
    let parent = tempfile::tempdir().unwrap();
    let shell = open(parent.path(), Config::default());
    register(&shell, parent.path(), false, "no-initialize");
    let runner = new_runner(&shell);
    setup(&shell, &runner, "workspace");
    let _ticket = shell
        .begin(
            input(
                &shell,
                "root",
                "root-workspace.set-up.v1",
                json!({"object":{"kind":"Resource","name":"shared"}}),
            ),
            &runner,
        )
        .unwrap();
    until(
        "dropping_runner_during_initialize_ends_group_with_shell_still_open: provider pid file",
        || {
            fs::read_to_string(parent.path().join("shared/pid"))
                .is_ok_and(|s| s.parse::<i32>().is_ok())
        },
    );
    let pid = fs::read_to_string(parent.path().join("shared/pid"))
        .unwrap()
        .parse::<i32>()
        .unwrap();
    drop(runner);
    until(
        "dropping_runner_during_initialize_ends_group_with_shell_still_open: process exit",
        || unsafe { libc::kill(pid, 0) } != 0,
    );
    assert!(shell.state().unwrap().started);
}

struct StopTestChild(std::process::Child);
impl Drop for StopTestChild {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn stop_test_command(parent: &Path) -> Command {
    let mut command = Command::new(if parent.join("store/fixture.json").exists() {
        env!("CARGO_BIN_EXE_fixture-installation")
    } else {
        env!("CARGO_BIN_EXE_conduit")
    });
    command
        .env("CONDUIT_CONFIG_DIR", parent.join("config"))
        .stdin(Stdio::null());
    command
}
fn stop_test_output(command: &mut Command, parent: &Path) -> (std::process::ExitStatus, Value) {
    let output = tempfile::NamedTempFile::new_in(parent).unwrap();
    let mut child = StopTestChild(
        command
            .stdout(output.as_file().try_clone().unwrap())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let mut status = None;
    until("stop_test_output: process exit", || {
        status = child.0.try_wait().unwrap();
        status.is_some()
    });
    (
        status.unwrap(),
        serde_json::from_slice(&fs::read(output.path()).unwrap()).unwrap_or(Value::Null),
    )
}
fn prepare_signal_stop(mode: &str) -> tempfile::TempDir {
    let parent = tempfile::tempdir_in(conduitd::store_checks::socket_root()).unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let config = Config {
        controller_url: format!(
            "http://127.0.0.1:{}/mcp",
            listener.local_addr().unwrap().port()
        ),
        ..Config::default()
    };
    drop(listener);
    let store = parent.path().join("store");
    let init = conduitd_support::command(&store, "init", &["--url", &config.controller_url])
        .output()
        .unwrap();
    assert!(
        init.status.success(),
        "{}",
        String::from_utf8_lossy(&init.stderr)
    );
    let shell = Shell::open_with_role(
        &store,
        boundary::context(&repository()).unwrap(),
        config,
        Some(&parent.path().join("config")),
    )
    .unwrap();
    let prepared = prepare_serve(&store, shell, mode);
    assert_serve_setups(&prepared);
    parent
}

fn check_signal_stop(parent: &tempfile::TempDir, mode: &str, seconds: &str, second: bool) {
    let store = parent.path().join("store");
    let ready_path = parent.path().join("ready.jsonl");
    let stop_log = parent.path().join("stop.log");
    let mut serve = StopTestChild(
        conduitd_support::command(
            &parent.path().join("store"),
            "serve",
            &["--grace-period-seconds", seconds],
        )
        .stdin(Stdio::null())
        .stdout(fs::File::create(&ready_path).unwrap())
        .stderr(fs::File::create(&stop_log).unwrap())
        .spawn()
        .unwrap(),
    );
    until("check_signal_stop: controller readiness file", || {
        assert!(
            serve.0.try_wait().unwrap().is_none(),
            "serve exited before readiness"
        );
        lines(&ready_path).iter().any(|v| v.get("ready").is_some())
    });
    let path = parent.path().to_owned();
    let (tx, rx) = std::sync::mpsc::channel();
    let call = std::thread::spawn(move || {
        let result = stop_test_output(
            stop_test_command(&path)
                .args(["call", "--store"])
                .arg(path.join("store"))
                .args(["root-history.file.read.v1", "{\"path\":\"hello.txt\"}"]),
            &path,
        );
        tx.send(result).unwrap();
    });
    until("check_signal_stop: provider call on the wire", || {
        assert!(rx.try_recv().is_err(), "call ended before dispatch");
        lines(&parent.path().join("history/wire.jsonl"))
            .iter()
            .any(|v| v["method"] == "tools/call")
    });
    assert_eq!(unsafe { libc::kill(serve.0.id() as i32, libc::SIGTERM) }, 0);
    if mode == "release" {
        // Poll a new request until the signal's stop transition has committed.
        until("check_signal_stop: the signal's stop transition", || {
            let (_, reply) = stop_test_output(
                stop_test_command(parent.path())
                    .args(["call", "--store"])
                    .arg(parent.path().join("store"))
                    .args([
                        "management.inspect.v1",
                        "{\"object\":{\"kind\":\"Pool\",\"name\":\"core\"}}",
                    ]),
                parent.path(),
            );
            reply["_meta"]["io.github.shrav-k.conduit/reason"] == "unavailable"
                && reply["structuredContent"]["diagnostics"][0]["ruleId"] == "OPS-037"
        });
        fs::write(parent.path().join("history/release"), b"release").unwrap();
    } else if second {
        // Establish that the first signal has committed its ask before the second signal.
        until("check_signal_stop: the first signal's ask", || {
            let (_, reply) = stop_test_output(
                stop_test_command(parent.path())
                    .args(["call", "--store"])
                    .arg(parent.path().join("store"))
                    .args([
                        "management.inspect.v1",
                        "{\"object\":{\"kind\":\"Pool\",\"name\":\"core\"}}",
                    ]),
                parent.path(),
            );
            reply["_meta"]["io.github.shrav-k.conduit/reason"] == "unavailable"
        });
        assert_eq!(unsafe { libc::kill(serve.0.id() as i32, libc::SIGINT) }, 0);
    }
    let (status, reply) = rx.recv_timeout(Duration::from_secs(60)).unwrap();
    call.join().unwrap();
    assert_eq!(
        reply["_meta"]["io.github.shrav-k.conduit/outcome"],
        if mode == "release" {
            "succeeded"
        } else {
            "unknown"
        },
        "terminal response for {mode}, rule {}",
        reply["structuredContent"]["diagnostics"][0]["ruleId"]
    );
    if mode == "release" {
        assert!(status.success());
    } else {
        assert_eq!(
            reply["structuredContent"]["diagnostics"][0]["ruleId"],
            "OPS-037"
        );
        assert!(
            reply["structuredContent"]["diagnostics"][0]["message"]["text"]
                .as_str()
                .unwrap()
                .contains("controller stopped before the call ended")
        );
    }
    let mut status = None;
    until("check_signal_stop: serve process exit", || {
        status = serve.0.try_wait().unwrap();
        status.is_some()
    });
    assert!(status.unwrap().success());
    let messages = fs::read_to_string(stop_log).unwrap();
    assert_eq!(messages.matches("stopping (OPS-037)").count(), 1);
    assert!(messages.contains("send SIGTERM or Ctrl-C again"));
    assert_eq!(messages.matches("stopped (OPS-037)").count(), 1);
    assert!(messages.contains(if mode == "release" {
        "cut 0 call(s)"
    } else {
        "cut 1 call(s)"
    }));
    assert_eq!(
        messages.contains("grace period ended (OPS-037)"),
        mode != "release"
    );

    for name in ["shared", "history"] {
        let pid: i32 = fs::read_to_string(parent.path().join(name).join("pid"))
            .unwrap()
            .parse()
            .unwrap();
        assert_ne!(
            unsafe { libc::kill(-pid, 0) },
            0,
            "test run group survived shutdown"
        );
    }
    let shell = Shell::open_with_role(
        &store,
        boundary::context(&repository()).unwrap(),
        Config::for_store(&store).unwrap(),
        Some(&parent.path().join("config")),
    )
    .unwrap();
    assert_serve_boot(&shell, None);
    let state = shell.state().unwrap();
    let records: Vec<_> = state
        .records
        .iter()
        .filter(|r| r["type"] == "controller-stop")
        .collect();
    assert_eq!(records.len(), 2);
    assert_eq!(records[0]["data"]["means"], "SIGTERM");
    assert_eq!(records[1]["data"]["phase"], "stopped");
    assert_eq!(records[1]["data"]["cut"], mode != "release");
    let invocation = &reply["_meta"]["io.github.shrav-k.conduit/invocation"];
    assert!(state.invocations.iter().any(|v| v["id"] == *invocation
        && v["state"] == reply["_meta"]["io.github.shrav-k.conduit/outcome"]));
    drop(shell);
    let output = conduitd_support::command(&store, "inspect", &[])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let inspect = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|v| v["object"]["kind"] == "Pool" && v["object"]["name"] == "core")
        .unwrap();
    assert_eq!(
        inspect["result"]["_meta"]["io.github.shrav-k.conduit/outcome"],
        "succeeded"
    );
    let inspect = inspect.to_string();
    for record in records {
        assert!(inspect.contains(record["id"].as_str().unwrap()));
    }
}
#[test]
fn serve_sigterm_lets_the_call_in_progress_end() {
    let parent = prepare_signal_stop("release");
    check_signal_stop(&parent, "release", "600", false);
}
#[test]
fn serve_grace_end_cuts_the_hanging_call_by_timer_or_second_signal() {
    // Both stops must start with the same two pending restarts (INST-007).
    // Keep the closed, signed S1 installation at its original paths and run
    // the timer case on a copy of just the store files, including any WAL.
    let parent = prepare_signal_stop("hang");
    let store = parent.path().join("store");
    let prepared = conduitd::store_checks::mark(&store);
    let saved = tempfile::tempdir_in(parent.path()).unwrap();
    for path in conduitd::store_checks::store_files(&store) {
        let original = saved.path().join(path.file_name().unwrap());
        fs::rename(&path, &original).unwrap();
        fs::copy(original, path).unwrap();
    }
    check_signal_stop(&parent, "hang", "2", false);

    // The controller, providers and inspector have exited. Discard their
    // writes and wire logs so only a fresh dispatch can satisfy the wait.
    for path in conduitd::store_checks::store_files(&store) {
        fs::remove_file(path).unwrap();
    }
    for path in conduitd::store_checks::store_files(saved.path()) {
        fs::rename(&path, store.join(path.file_name().unwrap())).unwrap();
    }
    assert!(conduitd::store_checks::unchanged(&store, &prepared));
    assert_serve_setups(&conduitd::store_checks::committed_document(&store));
    for name in ["shared", "history"] {
        let dir = parent.path().join(name);
        fs::remove_file(dir.join("pid")).unwrap();
        fs::remove_file(dir.join("wire.jsonl")).unwrap();
    }
    check_signal_stop(&parent, "hang", "600", true);

    for (command, value) in [("serve", "x"), ("init", "1")] {
        let parent = tempfile::tempdir().unwrap();
        let store = parent.path().join("unopened");
        let (status, _) = stop_test_output(
            stop_test_command(parent.path())
                .arg(command)
                .arg("--store")
                .arg(&store)
                .args(["--grace-period-seconds", value]),
            parent.path(),
        );
        assert!(!status.success());
        assert!(!store.exists());
    }
}

#[test]
fn busy_writer_does_not_end_instances_on_wake() {
    let parent = tempfile::tempdir().unwrap();
    let shell = open(parent.path(), Config::default());
    register(&shell, parent.path(), false, "normal");
    let runner = new_runner(&shell);
    establish(&shell, &runner);
    let object = id(&shell, "shared");
    let first = runner.test_instance(&object).unwrap();
    let state = shell.state().unwrap();
    let store = parent.path().join("store");
    let before = conduitd::store_checks::mark(&store);

    assert!(runner.test_busy_writer_on_wake());
    assert_eq!(runner.test_instance(&object), Some(first));
    assert_eq!(shell.state().unwrap().records, state.records);
    assert!(conduitd::store_checks::unchanged(&store, &before));
    assert!(
        !runner
            .diagnostics()
            .iter()
            .any(|d| d.contains("lease-ended") || d.contains("lease expired"))
    );
}

#[test]
fn wake_renews_before_dispatch_and_lapse_ends_only_instances() {
    let parent = tempfile::tempdir().unwrap();
    let shell = open(parent.path(), Config::default());
    register_with_history(&shell, parent.path(), false, "normal", true);
    let runner = new_runner(&shell);
    establish(&shell, &runner);
    let object = id(&shell, "shared");
    let first = runner.test_instance(&object).unwrap();
    let conduits = || {
        shell
            .state()
            .unwrap()
            .objects
            .iter()
            .filter(|o| o["kind"] == "Conduit")
            .cloned()
            .collect::<Vec<_>>()
    };
    let open = conduits();
    let store = parent.path().join("store");
    let before = conduitd::store_checks::mark(&store);
    assert!(runner.test_renewal(100, 100, true));
    assert!(runner.test_renewal(400, 400, true));
    assert!(conduitd::store_checks::unchanged(&store, &before));
    assert_eq!(runner.test_instance(&object), Some(first));
    let read = || {
        invoke(
            &shell,
            &runner,
            "agent-b",
            "project.file.read.v1",
            json!({"path":"hello.txt"}),
        )
    };
    assert_eq!(outcome(&shell, &read()), "succeeded");
    let calls = call_count(parent.path());
    assert!(!runner.test_renewal(0, 300, false));
    let refused = read();
    let diagnostic = &refused["error"]["data"]["diagnostics"][0];
    assert_eq!(diagnostic["ruleId"], "ACC-001", "{refused}");
    let cause = diagnostic["properties"]["refusal"]["cause"]
        .as_str()
        .unwrap();
    assert!(cause.contains("lease expired") && cause.contains("controller renews"));
    assert_eq!(calls, call_count(parent.path()));
    let machine = format!("Machine {}", id(&shell, "local"));
    until("lease-ended observations", || {
        runner
            .diagnostics()
            .iter()
            .filter(|s| s.contains("ended (lease-ended)") && s.contains(&machine))
            .count()
            == 2
    });
    for directory in ["runs", "work", "run-groups"] {
        assert!(entry_names(&store.join(directory)).is_empty());
    }
    assert_eq!(conduits(), open);
    assert_eq!(runner.running_count(), 0);
    let blocked = setup(&shell, &runner, "shared");
    assert_eq!(
        blocked["error"]["data"]["diagnostics"][0]["ruleId"], "ACC-001",
        "{blocked}"
    );
    assert_eq!(runner.running_count(), 0);
    let close = invoke(
        &shell,
        &runner,
        "root",
        "access.close.v1",
        json!({"conduit":"root-history"}),
    );
    assert_eq!(outcome(&shell, &close), "succeeded", "{close}");
    let closed = || {
        let reply = invoke(
            &shell,
            &runner,
            "root",
            "root-history.file.read.v1",
            json!({"path":"x"}),
        );
        assert_eq!(
            reply["error"]["data"]["diagnostics"][0]["ruleId"], "ACC-001",
            "{reply}"
        );
        assert!(!reply.to_string().contains("lease expired"));
    };
    closed();
    until("new lease after termination", || {
        runner.test_renewal(301, 301, true)
    });
    assert_eq!(runner.running_count(), 0);
    assert_eq!(
        outcome(&shell, &setup(&shell, &runner, "shared")),
        "succeeded"
    );
    assert!(runner.test_instance(&object).unwrap() > first);
    closed();
    assert_eq!(outcome(&shell, &read()), "succeeded");
}

#[test]
fn lease_lapse_cancels_pending_initialization() {
    let parent = tempfile::tempdir().unwrap();
    let shell = open(parent.path(), Config::default());
    register(&shell, parent.path(), false, "no-initialize");
    let runner = new_runner(&shell);
    setup(&shell, &runner, "workspace");
    let ticket = shell
        .begin(
            input(
                &shell,
                "root",
                "root-workspace.set-up.v1",
                json!({"object":{"kind":"Resource","name":"shared"}}),
            ),
            &runner,
        )
        .unwrap();
    until("initializing child", || {
        parent.path().join("shared/pid").exists()
    });
    assert!(!runner.test_renewal(300, 1, false));
    let reply = ticket.wait().unwrap();
    assert_eq!(
        reply["error"]["data"]["diagnostics"][0]["ruleId"], "ACC-001",
        "{reply}"
    );
    until("pending cleanup", || {
        ["runs", "work", "run-groups"]
            .iter()
            .all(|name| entry_names(&parent.path().join("store").join(name)).is_empty())
    });
    assert_eq!(runner.running_count(), 0);
}

#[test]
fn lease_lapse_fences_a_dispatched_attempt() {
    let parent = tempfile::tempdir().unwrap();
    let shell = open(parent.path(), Config::default());
    register(&shell, parent.path(), false, "hang");
    let runner = new_runner(&shell);
    establish(&shell, &runner);
    let ticket = shell
        .begin(
            input(
                &shell,
                "agent-b",
                "project.file.read.v1",
                json!({"path":"x"}),
            ),
            &runner,
        )
        .unwrap();
    until("first dispatch", || call_count(parent.path()) == 1);
    assert!(!runner.test_renewal(300, 300, false));
    until("fresh lease", || runner.test_renewal(301, 301, true));
    let invocation = ticket.invocation().unwrap().to_owned();
    let reply = ticket.wait().unwrap();
    assert_eq!(outcome(&shell, &reply), "unknown");
    assert!(
        reply["structuredContent"]["diagnostics"][0]["message"]["text"]
            .as_str()
            .unwrap()
            .contains("lease expired")
    );
    let state = shell.state().unwrap();
    let records: Vec<_> = state
        .records
        .iter()
        .filter(|record| record["data"]["invocation"] == invocation)
        .collect();
    assert!(records.iter().any(|r| r["type"] == "invocation-dispatched"));
    assert!(
        records
            .iter()
            .any(|r| r["type"] == "invocation-ended" && r["data"]["outcome"] == "unknown")
    );
    assert!(
        records
            .iter()
            .all(|r| r["data"]["dispatched"] != false && r["data"]["reason"] != "refused")
    );
    assert_eq!(call_count(parent.path()), 1);
    assert_eq!(runner.running_count(), 0);
}

#[test]
fn disconnected_native_run_keeps_ownership_until_absent() {
    let p = tempfile::tempdir().unwrap();
    let shell = open(p.path(), Config::default());
    register(&shell, p.path(), false, "disconnect");
    let runner = new_runner(&shell);
    setup(&shell, &runner, "workspace");
    let object = id(&shell, "shared");
    setup(&shell, &runner, "shared");
    let first = runner.test_instance(&object).unwrap();
    let root = p.path().join("shared");
    let pid = fs::read_to_string(root.join("pid")).unwrap();
    let count = runner.running_count();
    fs::write(root.join("disconnect"), b"").unwrap();
    until("transport closed", || runner.running_count() < count);
    assert_eq!(unsafe { libc::kill(pid.parse().unwrap(), 0) }, 0);
    setup(&shell, &runner, "shared");
    assert_eq!(fs::read_to_string(root.join("pid")).unwrap(), pid);
    assert_eq!(runner.test_instance(&object), Some(first));
    let inspect = instance::instruction(&shell, &id(&shell, "shared"), "inspect");
    assert!(
        matches!(runner.builtin_runner(&inspect,None),Ok(Execution::SetupReport(r)) if r["state"]=="unknown")
    );
}

#[test]
fn verify_lower_instruction_settles_request() {
    let parent = tempfile::tempdir().unwrap();
    let shell = open(parent.path(), Config::default());
    register(&shell, parent.path(), false, "normal");
    let runner = new_runner(&shell);
    establish(&shell, &runner);
    let evidence = fs::read_dir(parent.path().join("role-config/machine-role"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path()
        .join("epoch");
    fs::write(evidence, b"2").unwrap();
    let r = shell.begin(
        input(
            &shell,
            "agent-b",
            "project.file.read.v1",
            json!({"path":"x"}),
        ),
        &runner,
    );
    let state = shell.state().unwrap();
    let count = state
        .invocations
        .iter()
        .filter(|v| v["state"] == "in-progress")
        .count();
    let refusals = state
        .records
        .iter()
        .filter(|r| r["type"] == "refuse-lower-epoch" && r["data"]["kind"] == "instruction")
        .count();
    assert_eq!((count, refusals, call_count(parent.path())), (0, 1, 0));
    assert!(r.unwrap().wait().unwrap().to_string().contains("MCH-036"));
}

#[test]
fn verify_interrupted_write_preserves_key() {
    let parent = tempfile::tempdir().unwrap();
    let shell = open(
        parent.path(),
        Config {
            call_timeout: Duration::from_secs(10),
            ..Default::default()
        },
    );
    register(&shell, parent.path(), false, "hang");
    let runner = new_runner(&shell);
    establish(&shell, &runner);
    let mut req = input(
        &shell,
        "agent-b",
        "project.file.write.v1",
        json!({"path":"x","content":"y"}),
    );
    req["key"] = json!("once");
    let first = shell.begin(req.clone(), &runner).unwrap();
    let iid = first.invocation().unwrap().to_owned();
    until("initial write", || call_count(parent.path()) == 1);
    assert!(!runner.test_renewal(300, 300, false));
    first.wait().unwrap();
    until("new lease", || runner.test_renewal(301, 301, true));
    let state = shell.state().unwrap();
    let kept = state
        .invocations
        .iter()
        .any(|v| v["id"] == iid && v["state"] == "unknown");
    let ended = state
        .records
        .iter()
        .any(|r| r["type"] == "invocation-ended" && r["data"]["invocation"] == iid);
    assert_eq!(
        outcome(&shell, &setup(&shell, &runner, "shared")),
        "succeeded"
    );
    let retry = shell.begin(req, &runner).unwrap();
    assert!(kept && ended);
    assert_eq!(outcome(&shell, &retry.wait().unwrap()), "unknown");
    assert_eq!(call_count(parent.path()), 1);
}

#[test]
fn verify_stop_while_starting() {
    let p = tempfile::tempdir().unwrap();
    let shell = open(
        p.path(),
        Config {
            initialize_timeout: Duration::from_secs(3),
            ..Config::default()
        },
    );
    register(&shell, p.path(), false, "no-initialize");
    let runner = new_runner(&shell);
    setup(&shell, &runner, "workspace");
    let ticket = shell
        .begin(
            input(
                &shell,
                "root",
                "root-workspace.set-up.v1",
                json!({"object":{"kind":"Resource","name":"shared"}}),
            ),
            &runner,
        )
        .unwrap();
    let mut pid = None;
    until("started pending child", || {
        // The child creates the file before writing its PID.
        pid = fs::read_to_string(p.path().join("shared/pid"))
            .ok()
            .and_then(|value| value.parse::<i32>().ok());
        pid.is_some()
    });
    let pid = pid.unwrap();
    let mut stop = instance::instruction(&shell, &id(&shell, "shared"), "stop");
    stop["invocation"] = json!("stop-pending");
    let success = matches!(runner.builtin_runner(&stop,None),Ok(Execution::SetupReport(r)) if r["outcome"]=="succeeded");

    let alive = unsafe { libc::kill(pid, 0) } == 0;
    let reply = ticket.wait().unwrap();
    let expired = reply.to_string().contains("lease expired");
    assert!(!expired && (!success || !alive));
    assert!(runner.test_renewal(1, 1, false));
    until(
        "pending child reaped",
        || unsafe { libc::kill(pid, 0) } != 0,
    );
    fs::write(p.path().join("shared/mode"), "normal").unwrap();
    assert_eq!(
        outcome(&shell, &setup(&shell, &runner, "shared")),
        "succeeded"
    );
}

#[test]
fn verify_fault_cancellation_epoch() {
    struct Deferred;
    impl Executor for Deferred {
        fn builtin_runner(
            &self,
            _: &Value,
            _: Option<&conduitd::RunIdentity>,
        ) -> conduitd::Result<Execution> {
            Ok(Execution::Deferred)
        }
    }
    let p = tempfile::tempdir().unwrap();
    let shell = open(p.path(), Config::default());
    register(&shell, p.path(), false, "normal");
    let runner = new_runner(&shell);
    setup(&shell, &runner, "workspace");
    let ticket = shell
        .begin(
            input(
                &shell,
                "root",
                "root-workspace.set-up.v1",
                json!({"object":{"kind":"Resource","name":"shared"}}),
            ),
            &Deferred,
        )
        .unwrap();
    let iid = ticket.invocation().unwrap().to_owned();
    let state = shell.state().unwrap();
    let mut report = instance::instruction(&shell, &id(&shell, "shared"), "start")["inputs"].take();
    report["kind"] = json!("start-instance");
    report["outcome"] = json!("succeeded");
    let report=serde_json::from_value::<conduit_controller::Input>(json!({"kind":"setup-report","invocation":iid,"report":report,"evidence":{"ids": (0..100).map(|_|uuid::Uuid::new_v4().to_string()).collect::<Vec<_>>(),"time":"2026-12-14T12:00:00Z"}})).unwrap();
    let trial = conduit_controller::step(&state, report.clone(), &shell.context).unwrap();
    let fault = conduit_controller::RecordFault::from_trial(report, &trial, false).unwrap();
    let mut prior = state.as_ref().clone();
    prior
        .invocations
        .push(json!({"id":"secret-read","state":"in-progress","attempt":1,
        "secret_read":{"run":iid,"phase":"dispatched"}}));
    let result = fault.step(prior, &shell.context).unwrap();
    for kind in ["cancel-setup-parts", "cancel"] {
        let intent = result
            .external_intents
            .iter()
            .find(|v| v["kind"] == kind)
            .unwrap();
        assert_eq!(intent["epoch"], 1);
        if kind == "cancel" {
            runner.cancel(intent)
        } else {
            runner.cancel_setup_parts(intent)
        }
        .unwrap();
    }
}
