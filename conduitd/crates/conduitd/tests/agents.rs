//! Live S1 packages with scripted native clients and a scripted filesystem (no npm).
mod common;
mod conduitd_support;
mod package_target;
mod wait_support;

use conduitd::{
    Config, MissingExecutor, Shell, boundary,
    runner::Runner,
    server::{self, ServingExecutor},
};
use package_target::package_target_dir;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    io::{BufRead, Write},
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, OnceLock},
    time::{Duration, Instant},
};
fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()
        .unwrap()
}
fn id(shell: &Shell, name: &str) -> String {
    shell
        .state()
        .unwrap()
        .objects
        .iter()
        .find(|o| o["name"] == name && o.get("spec").is_none())
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .into()
}
fn invoke(shell: &Shell, executor: &dyn conduitd::Executor, tool: &str, arguments: Value) -> Value {
    let reply = if shell.state().unwrap().trust.active().is_ok() {
        if tool.ends_with(".set-up.v1") {
            let who = conduitd::client_api::fixture::setup(shell, tool, &arguments).unwrap();
            shell.submit(json!({"kind":"invoke","request":{"identity":who,"tool":tool,"arguments":arguments}}),executor).unwrap()
        } else {
            conduitd::client_api::fixture::local(shell, tool, arguments).unwrap()
        }
    } else {
        shell.submit(json!({"kind":"invoke","request":{"identity":{"kind":"object","id":id(shell,"root")},"tool":tool,"arguments":arguments}}),executor).unwrap()
    };
    assert_eq!(reply["isError"], false, "{reply}");
    reply
}
#[test]
#[ignore]
fn scripted_filesystem() {
    assert!(
        std::env::var(&conduit_controller::run_variables()["isolationVariable"]).as_deref()
            == Ok("none")
    );
    for line in std::io::stdin().lock().lines() {
        let v: Value = serde_json::from_str(&line.unwrap()).unwrap();
        let result = match v["method"].as_str().unwrap() {
            "initialize" => {
                json!({"protocolVersion":v["params"]["protocolVersion"],"serverInfo":{"name":"scripted-filesystem","version":"1"},"capabilities":{"tools":{}}})
            }
            "tools/list" => {
                json!({"tools":[{"name":"read_text_file","inputSchema":{"type":"object"}},{"name":"list_directory","inputSchema":{"type":"object"}},{"name":"write_file","inputSchema":{"type":"object"}}]})
            }
            "tools/call" => {
                json!({"content":[{"type":"text","text":"scripted directory"}],"isError":false})
            }
            _ => continue,
        };
        println!("{}", json!({"jsonrpc":"2.0","id":v["id"],"result":result}));
        std::io::stdout().flush().unwrap();
    }
}
fn pack(name: &str) -> String {
    static ARCHIVES: OnceLock<BTreeMap<&str, String>> = OnceLock::new();
    ARCHIVES.get_or_init(|| {
        ["agent", "agent-claude-code", "agent-codex"]
            .into_iter()
            .map(|name| (name, build_archive(name)))
            .collect()
    })[name]
        .clone()
}

fn build_archive(name: &str) -> String {
    let path = repo().join("packages").join(name);
    if name != "agent" {
        assert!(
            Command::new("cargo")
                .current_dir(&path)
                .envs(package_target_dir(&path).map(|dir| ("CARGO_TARGET_DIR", dir)))
                .args(["build", "--locked", "--release", "--bin", "scripted-client"])
                .args(
                    (name == "agent-codex")
                        .then_some(["--bin", "scripted-worker"])
                        .into_iter()
                        .flatten()
                )
                .status()
                .unwrap()
                .success()
        );
    }
    let output = Command::new("cargo")
        .current_dir(&path)
        .envs(package_target_dir(&path).map(|dir| ("CARGO_TARGET_DIR", dir)))
        .args(["run", "--locked", "--release", "--bin", "package"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().into()
}
fn cli(store: &Path, verb: &str, args: &[&str]) -> Value {
    let o = wait_support::output(
        &format!("conduit {verb} child exit"),
        wait_support::HANG,
        &mut conduitd_support::command(store, verb, args),
    );
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    if verb == "init" {
        conduitd_support::first_reply(&o.stdout)
    } else {
        serde_json::from_slice(&o.stdout).unwrap()
    }
}

#[test]
fn agent_package_templates_resolve_through_the_controller() {
    let root = repo();
    let spec = conduit_loader::Specification::read(&root.join("spec")).unwrap();
    for (name, agent_type) in [
        ("agent-claude-code", "claude-code.v3"),
        ("agent-codex", "codex.v1"),
    ] {
        let parent = tempfile::tempdir_in(conduitd::store_checks::socket_root()).unwrap();
        let shell = Shell::open(
            &parent.path().join("store"),
            boundary::context(&root).unwrap(),
            Config::default(),
        )
        .unwrap();
        shell
            .submit(
                json!({
                    "kind": "first-start",
                    "machine": conduitd::local_machine(BTreeMap::new()).unwrap(),
                }),
                &MissingExecutor,
            )
            .unwrap();
        let codex = name == "agent-codex";
        if codex {
            boundary::install_package(&shell, &root, &pack("agent")).unwrap();
        }
        boundary::install_package(&shell, &root, &pack(name)).unwrap();

        let address = format!("example.org/conduit/{name}");
        let state = shell.state().unwrap();
        let project_dir = parent.path().join("project");
        fs::create_dir(&project_dir).unwrap();
        let api = &spec.names().api_version;
        let mut packages = json!({});
        for installed in &state.installed_packages {
            let package = &installed.package;
            packages[&package.address] =
                json!({"version":package.version, "digest":package.digest});
        }
        fs::write(
            project_dir.join("conduit.json"),
            serde_json::to_vec(&json!({"apiVersion":api,"packages":packages})).unwrap(),
        )
        .unwrap();
        let qualified_type = format!("{address}#{agent_type}");
        let contracts = if codex {
            "example.org/conduit/agent"
        } else {
            &address
        };
        let login_type = if codex {
            "codex-login.v1"
        } else {
            "account-home.v1"
        };
        let mut objects = json!({
            "apiVersion":api,"fleet":"operators",
            "agents":{
                "turn-agent":{"type":qualified_type,"machine":"local","consumes":{"model-login":{"to":{"kind":"Resource","name":"login"},"protocol":"filesystem","operations":["read","write"]}},"operator":{"from":format!("{contracts}#turn")}},
                "conversation-agent":{"type":qualified_type,"machine":"local","consumes":{"model-login":{"to":{"kind":"Resource","name":"login"},"protocol":"filesystem","operations":["read","write"]}},"operator":{"from":format!("{contracts}#conversation")}}
            }
        });
        {
            objects["pools"] = json!({"logins":{"type":"github.com/shrav-k/conduit/core#pool.v1"}});
            objects["resources"] = json!({"login":{"type":format!("{address}#{login_type}"),"machine":"local","owner":"logins","config":{"modelAccount":"account-a"}}});
            if codex {
                objects["resources"]["login"]["config"]["guard"] = trial_guard();
            }
        }
        fs::write(
            project_dir.join("agents.json"),
            serde_json::to_vec(&objects).unwrap(),
        )
        .unwrap();
        let project = boundary::project(&project_dir, &spec).unwrap();
        let root_id = id(&shell, "root");
        let route = state
            .objects
            .iter()
            .find(|o| o["local_name"] == "management" && o["consumer"] == root_id)
            .unwrap();
        let registered = shell
            .submit(
                json!({
                    "kind": "register-project",
                    "snapshots": [],
                    "builtin": shell.context.builtin,
                    "project": project,
                    "request": {
                        "sender": root_id,
                        "caller": root_id,
                        "conduit": route["id"],
                        "target": route["target"],
                        "operation": format!("{}#register.v1", shell.context.core_package),
                    },
                }),
                &MissingExecutor,
            )
            .unwrap();
        assert_eq!(registered["accepted"], true, "{name}: {registered}");

        let state = shell.state().unwrap();
        for (conduit_name, operations) in [
            (
                "turn-agent--operator",
                json!([format!("{contracts}#turn.v1")]),
            ),
            (
                "conversation-agent--operator",
                json!([
                    format!("{contracts}#turn.v1"),
                    format!("{contracts}#new-conversation.v1"),
                ]),
            ),
        ] {
            let conduit = state
                .objects
                .iter()
                .find(|o| o["kind"] == "Conduit" && o["name"] == conduit_name)
                .unwrap();
            assert_eq!(conduit["protocol"], "mcp");
            assert_eq!(conduit["operations"], operations);
        }
    }
}

#[test]
fn live_s1_scripted_agents_call_controller_with_distinct_run_identities() {
    // IFC-012/IFC-033: preserve every assertion through the shared setup.
    let parent = tempfile::tempdir_in(conduitd::store_checks::socket_root()).unwrap();
    let (shell, store, _) = setup_s1(parent.path());
    run_agents(shell, &store);
}

// IFC-033: register the same S1 project for the live run and latency measurement.
fn trial_guard() -> Value {
    json!({"billing":"included","paidUsage":"refuse","whenUnknown":"hold","staleAfterMinutes":1,
        "windows":{"default":{"warnAt":80,"refuseAt":90}}})
}

fn setup_s1(parent: &Path) -> (Arc<Shell>, PathBuf, Duration) {
    let root = repo();
    let store = parent.join("store");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let url = format!("http://127.0.0.1:{port}/mcp");
    conduitd_support::initialize_here(&store, &url);
    let shell = Arc::new(
        Shell::open_with_role(
            &store,
            boundary::context(&root).unwrap(),
            Config {
                controller_url: url,
                initialize_timeout: wait_support::HANG,
                call_timeout: wait_support::HANG,
                ..Config::default()
            },
            Some(&parent.join("config")),
        )
        .unwrap(),
    );
    let agent = pack("agent");
    boundary::install_package(&shell, &root, &agent).unwrap();
    for name in ["agent-codex", "agent-claude-code"] {
        let codex = name == "agent-codex";
        if !codex {
            for file in ["conduit.yaml", "contracts.yaml"] {
                assert_eq!(
                    fs::read(root.join("packages").join(name).join(file)).unwrap(),
                    fs::read(
                        root.join("conformance/fixtures/agents")
                            .join(name)
                            .join(file)
                    )
                    .unwrap()
                );
            }
        }
        let package = pack(name);
        let before = shell.state().unwrap();
        let path = package.rsplit_once('#').unwrap().0;
        assert!(
            boundary::install_package(&shell, &root, &format!("{path}#{}", "0".repeat(64)))
                .is_err()
        );
        assert_eq!(shell.state().unwrap(), before);
        // CLI installation of the unmodified package, without executing any client.
        // Both disposable stores must leave room for client.sock on macOS.
        let catalog_store = parent.join(if codex { "cat-1" } else { "cat-2" });
        cli(&catalog_store, "init", &[]);
        let template = parent.join(format!("template-{name}"));
        fs::create_dir(&template).unwrap();
        let (ty, version, config) = if codex {
            ("codex.v1", "0.1.0", "")
        } else {
            ("claude-code.v1", "0.2.6", "peerMessaging: false")
        };
        let api = spec_api(&root);
        let mut manifest = json!({"apiVersion":api,"packages":{format!("example.org/conduit/{name}"):{
            "version":version,"digest":format!("sha256:{}",package.rsplit_once('#').unwrap().1)
        }}});
        let mut register = Command::new(env!("CARGO_BIN_EXE_fixture-installation"));
        register.args(["register", "--store"]).arg(&catalog_store);
        if codex {
            register.arg("--package").arg(&agent);
            manifest["packages"]["example.org/conduit/agent"] = json!({"version":"0.1.0","digest":format!("sha256:{}",agent.rsplit_once('#').unwrap().1)});
        }
        fs::write(
            template.join("conduit.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        fs::write(template.join("template.yaml"),format!("apiVersion: {api}\nkind: Agent\nmetadata:\n  name: test-template\nspec:\n  type: example.org/conduit/{name}#{ty}\n  config:\n    accountServices: false\n    {config}\n")).unwrap();
        let out = register
            .env("CONDUIT_CONFIG_DIR", parent.join("config"))
            .env("HOME", parent)
            .arg("--package")
            .arg(&package)
            .arg(&template)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let replies: Vec<Value> = String::from_utf8(out.stdout)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(replies[0]["accepted"], true, "{replies:?}");
        boundary::install_package(&shell, &root, &scripted_package(&package, name, parent))
            .unwrap();
    }
    let spec = conduit_loader::Specification::read(&root.join("spec")).unwrap();
    let mut project = boundary::project(&root.join("conduitd/examples/s1"), &spec).unwrap();
    for installed in &shell.state().unwrap().installed_packages {
        project.manifest.as_mut().unwrap()["packages"][&installed.package.address] =
            json!({"version":installed.package.version,"digest":installed.package.digest});
    }
    for d in &mut project.documents {
        if d["metadata"]["name"] == "reader-agent" {
            d["spec"]["type"] = json!("example.org/conduit/agent-claude-code#claude-code.v3");
        } else if d["metadata"]["name"] == "writer-agent" {
            d["spec"]["config"] = json!({"accountServices":false});
        }
        if matches!(
            d["metadata"]["name"].as_str(),
            Some("reader-agent" | "writer-agent")
        ) {
            d["spec"]["conduits"]["model-login"] =
                json!({"from":"login-access","target":{"kind":"Resource","name":"login"}});
        } else if d["metadata"]["name"] == "codex-turn" {
            d["spec"] =
                json!({"protocol":"mcp","operations":["example.org/conduit/agent#turn.v1"]});
        } else if d["kind"] == "Resource" {
            let path = parent.join(d["metadata"]["name"].as_str().unwrap());
            fs::create_dir(&path).unwrap();
            d["arguments"]["root"] = json!(path);
        }
    }
    let api = &spec.names().api_version;
    project.documents.push(json!({"apiVersion":api,"kind":"Conduit","metadata":{"name":"login-access"},"spec":{"protocol":"filesystem","operations":["read","write"]}}));
    project.documents.push(json!({"apiVersion":api,"kind":"Resource","metadata":{"name":"codex-login"},
        "spec":{"type":"example.org/conduit/agent-codex#codex-login.v1","config":{"modelAccount":"fixture-account","guard":trial_guard()}}}));
    project.documents.push(
        json!({"apiVersion":api,"kind":"Resource","metadata":{"name":"login"},
        "from":"codex-login","machine":"local","owner":"workspace"}),
    );
    let mut snapshots = common::snapshots(&root).unwrap();
    let item = &mut snapshots
        .iter_mut()
        .find(|s| s.address.ends_with("/filesystem"))
        .unwrap()
        .project
        .manifest
        .as_mut()
        .unwrap()["implementations"]["filesystem-server"];
    item.as_object_mut().unwrap().remove("package");
    item.as_object_mut().unwrap().remove("packageArguments");
    item["command"] = json!([
        std::env::current_exe().unwrap(),
        "--exact",
        "scripted_filesystem",
        "--ignored",
        "--nocapture"
    ]);
    let state = shell.state().unwrap();
    let root_id = id(&shell, "root");
    let route = state
        .objects
        .iter()
        .find(|o| o["local_name"] == "management" && o["consumer"] == root_id)
        .unwrap();
    common::install(&shell, &root, snapshots, &mut project);
    let registration_started = Instant::now();
    let registered=shell.submit(json!({"kind":"register-project","snapshots":[],"builtin":shell.context.builtin,"project":project,"request":{"sender":root_id,"caller":root_id,"conduit":route["id"],"target":route["target"],"operation":format!("{}#register.v1",shell.context.core_package)}}),&MissingExecutor).unwrap();
    let registration_time = registration_started.elapsed();
    assert_eq!(registered["accepted"], true, "{registered}");
    for name in ["root-workspace", "turn-a", "turn-b"] {
        invoke(
            &shell,
            &MissingExecutor,
            "access.open.v1",
            json!({"conduit":name}),
        );
    }
    (shell, store, registration_time)
}

// ACC-033: exercise the same core/provider setup loop in both S1 runs.
fn setup_objects(shell: &Shell, store: &Path, executor: &dyn conduitd::Executor) {
    use std::os::unix::fs::DirBuilderExt;

    // Each scripted client expects its own home under the shared login Resource.
    let login = store.join("objects").join(id(shell, "login"));
    let login_home = login.join("codex-home");
    let mut homes = fs::DirBuilder::new();
    homes.recursive(true).mode(0o700);
    homes.create(&login_home).unwrap();
    homes.create(login.join("account-home")).unwrap();
    // Only this fixture asks the scripted model-account hook for a matching login.
    fs::write(login_home.join("s1-model-account"), []).unwrap();
    for (kind, name) in [
        ("Pool", "workspace"),
        ("Fleet", "s1"),
        ("Resource", "shared"),
        ("Resource", "history"),
        ("Resource", "login"),
        ("Agent", "agent-a"),
        ("Agent", "agent-b"),
    ] {
        invoke(
            shell,
            executor,
            if kind == "Resource" {
                "root-workspace.set-up.v1"
            } else if kind == "Agent" {
                "s1.set-up.v1"
            } else {
                "management.set-up.v1"
            },
            json!({"object":{"kind":kind,"name":name}}),
        );
        if name == "login" {
            let file = fs::symlink_metadata(login_home.join("auth.json")).unwrap();
            assert!(file.is_file(), "the S1 hook must create a regular file");
            assert_eq!(file.len(), 0, "the S1 placeholder must be empty");
        }
    }
}

fn run_agents(shell: Arc<Shell>, store: &Path) {
    // ACC-033/IMP-002: the shared setup loop preserves the live isolation assertions.
    let runner = Runner::for_test(&shell, env!("CARGO_BIN_EXE_conduit").into()).unwrap();
    let executor = Arc::new(ServingExecutor::new(runner.executor()));
    let completion: Arc<dyn conduitd::Executor> = executor.clone();
    runner.set_completion_executor(Arc::downgrade(&completion));
    setup_objects(&shell, store, executor.as_ref());
    // Starting wrappers and listing their tools must not start either scripted client.
    // Two filesystem runs, one login and the two Agents.
    let set_up_runs = 5;
    assert_eq!(runner.running_count(), set_up_runs);
    for entry in fs::read_dir(store.join("work")).unwrap() {
        assert!(!entry.unwrap().path().join("client-started").exists());
    }
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let shutdown = tokio_util::sync::CancellationToken::new();
    let task = runtime.spawn(server::serve(
        shell.clone(),
        executor.clone(),
        shutdown.clone(),
    ));
    let port = url::Url::parse(&shell.config.controller_url)
        .unwrap()
        .port()
        .unwrap();
    wait_support::until(
        "controller port",
        wait_support::HANG,
        Duration::from_millis(10),
        || std::net::TcpStream::connect(("127.0.0.1", port)).is_ok(),
    );
    assert!(shell.issue_client_token(&id(&shell, "root")).is_err());
    let request = |tool: &str, input: Value| {
        runtime
            .block_on(conduitd::client_api::fixture::call(
                store,
                Some(tool),
                input,
                None,
            ))
            .unwrap()
    };
    for (name, turn, count) in [
        ("agent-a", "turn-a.turn.v1", 5),
        ("agent-b", "turn-b.turn.v1", 6),
    ] {
        let reply = request(turn, json!({"message":"CONTROLLER"}));
        assert_eq!(reply["isError"], false, "{reply}");
        assert_eq!(reply["structuredContent"]["text"], "controller reached");
        assert_eq!(
            reply["structuredContent"]["clientTools"]["observations"][0]["names"]
                .as_array()
                .unwrap()
                .len(),
            count
        );
        let state = shell.state().unwrap();
        assert!(state.records.iter().any(|r| r["type"] == "invocation-ended"
            && r["data"]["guard"]["reason"] == "within-levers"
            && r["data"]["guard"]["paidUsage"]["inUse"].is_null()
            && r["data"]["limits"]["usageAllowed"] == true
            && r["data"]["limits"].get("paidUsage").is_none()));
        assert!(
            reply["_meta"]
                .get("io.github.shrav-k.conduit/limits")
                .is_none()
        );
        let agent = id(&shell, name);
        let ends: Vec<_> = state
            .records
            .iter()
            .filter(|r| {
                r["type"] == "request-ended"
                    && r["data"]["consumer"] == agent
                    && r["data"]["operation"] == "example.org/s1/filesystem#directory.list.v1"
            })
            .collect();
        assert_eq!(ends.len(), 1);
        assert_eq!(ends[0]["data"]["outcome"], "succeeded");
        assert_eq!(ends[0]["data"]["caller"], agent);
    }
    let native_workdirs: Vec<_> = fs::read_dir(store.join("work"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.join("client-started").exists())
        .collect();
    assert_eq!(native_workdirs.len(), 2);
    assert_ne!(native_workdirs[0], native_workdirs[1]);
    for dir in &native_workdirs {
        assert!(!dir.starts_with(store.parent().unwrap().join("shared")));
    }
    // Verify the actual running Codex fixture as well as its invocation path.
    let codex = scripted_client("agent-codex").canonicalize().unwrap();
    let actual_clients: std::collections::BTreeSet<_> = native_workdirs
        .iter()
        .map(|p| {
            let program = PathBuf::from(fs::read_to_string(p.join("client-started")).unwrap())
                .canonicalize()
                .unwrap();
            if program == codex {
                use sha2::{Digest, Sha256};
                assert_eq!(
                    fs::read_to_string(p.join("client-sha256")).unwrap(),
                    format!("{:x}", Sha256::digest(fs::read(&codex).unwrap()))
                );
            }
            program
        })
        .collect();
    let expected_clients = ["agent-claude-code", "agent-codex"]
        .into_iter()
        .map(|n| scripted_client(n).canonicalize().unwrap())
        .collect();
    assert_eq!(actual_clients, expected_clients);
    // DL2: inspect records through the shared committed snapshot.
    let records = &shell.state().unwrap().records;
    assert!(!records.iter().any(|r| {
        r["data"].get("inputs").is_some()
            && r["data"]["operation"]
                .as_str()
                .is_some_and(|s| s.ends_with("#turn.v1"))
    }));
    assert!(!records.iter().any(|r| {
        r["data"].get("outputs").is_some()
            && r["data"]["operation"]
                .as_str()
                .is_some_and(|s| s.ends_with("#turn.v1"))
    }));
    // Public retirement ends the actual scripted Agent wrapper, leaving the
    // other Agent, the login and the two filesystem runs available.
    let retired = id(&shell, "agent-a");
    let reply = request(
        "s1.retire.v1",
        json!({"object":{"kind":"Agent","name":"agent-a"}}),
    );
    assert_eq!(reply["isError"], false, "{reply}");
    assert_eq!(runner.running_count(), set_up_runs - 1);
    assert!(
        !shell
            .state()
            .unwrap()
            .objects
            .iter()
            .any(|o| o["id"] == retired)
    );
    assert!(
        shell
            .state()
            .unwrap()
            .records
            .iter()
            .any(|r| r["type"] == "object-change"
                && r["data"]["target"] == retired
                && r["data"]["action"] == "removed")
    );
    shutdown.cancel();
    runtime.block_on(task).unwrap().unwrap();
    drop(completion);
    drop(runner);
}

// DL2/ACC-033: time actual commits and a successful core inspection of an Agent.
#[test]
#[ignore]
fn commit_latency_on_s1() {
    let parent = tempfile::tempdir_in(conduitd::store_checks::socket_root()).unwrap();
    let (shell, store, registration_time) = setup_s1(parent.path());
    let runner = Runner::for_test(&shell, env!("CARGO_BIN_EXE_conduit").into()).unwrap();
    let executor = Arc::new(ServingExecutor::new(runner.executor()));
    let completion: Arc<dyn conduitd::Executor> = executor.clone();
    runner.set_completion_executor(Arc::downgrade(&completion));
    setup_objects(&shell, &store, executor.as_ref());
    let root = id(&shell, "root");
    for (name, input) in [
        (
            "list-tools",
            json!({"kind":"list-tools","identity":{"kind":"object","id":root}}),
        ),
        (
            "s1.inspect.v1",
            json!({"kind":"invoke","request":{"identity":{"kind":"object","id":root},"tool":"s1.inspect.v1","arguments":{"object":{"kind":"Agent","name":"agent-a"}}}}),
        ),
    ] {
        let mut elapsed = Vec::new();
        for _ in 0..20 {
            let started = Instant::now();
            // MissingExecutor makes an accidental external dispatch fail the inspection.
            let reply = shell.submit(input.clone(), &MissingExecutor).unwrap();
            elapsed.push(started.elapsed());
            if name == "s1.inspect.v1" {
                assert_eq!(reply["isError"], false, "inspection must run in core");
            } else {
                assert!(reply["tools"].is_array());
            }
        }
        elapsed.sort();
        println!(
            "{name} median_ms={:.3} max_ms={:.3}",
            (elapsed[9].as_secs_f64() + elapsed[10].as_secs_f64()) * 500.0,
            elapsed[19].as_secs_f64() * 1000.0
        );
    }
    let state = shell.state().unwrap();
    let package_bytes: usize = state
        .installed_packages
        .iter()
        .map(|p| serde_json::to_vec(&p.files).unwrap().len())
        .sum();
    println!(
        "register_project_ms={:.3}",
        registration_time.as_secs_f64() * 1000.0
    );
    println!(
        "state_bytes={} objects_bytes={} package_file_bytes={}",
        conduitd::store_checks::stored_bytes(&store),
        serde_json::to_vec(&state.objects).unwrap().len(),
        package_bytes
    );
    drop(completion);
    drop(runner);
}

fn spec_api(root: &Path) -> String {
    boundary::value(&root.join("spec/names.yaml")).unwrap()["apiVersion"]
        .as_str()
        .unwrap()
        .into()
}
fn scripted_package(package: &str, name: &str, parent: &Path) -> String {
    use std::io::Read;
    let bytes = fs::read(package.rsplit_once('#').unwrap().0).unwrap();
    let mut original = tar::Archive::new(flate2::read::GzDecoder::new(bytes.as_slice()));
    let mut packed = tar::Builder::new(
        flate2::GzBuilder::new()
            .mtime(0)
            .write(Vec::new(), flate2::Compression::default()),
    );
    for entry in original.entries().unwrap() {
        let mut entry = entry.unwrap();
        let path = entry.path().unwrap().into_owned();
        let mode = entry.header().mode().unwrap();
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes).unwrap();
        // The v3 reader already declares model-login. Share the writer's guard.
        if name == "agent-claude-code" && path == Path::new("contracts.yaml") {
            let contracts = String::from_utf8(bytes).unwrap();
            let reader = contracts
                .split("\n---\n")
                .find(|doc| doc.contains("\n  name: claude-code.v3\n"))
                .unwrap();
            let guarded = format!(
                "{reader}\n  guard: {{loginTypes: ['example.org/conduit/agent-codex#codex-login.v1']}}"
            );
            bytes = contracts.replace(reader, &guarded).into_bytes();
        }
        if name == "agent-codex" && path == Path::new("bin/agent-codex") {
            // Only this synthetic archive trusts the scripted signing authority.
            bytes = fs::read(scripted_client(name).with_file_name("scripted-worker")).unwrap();
        }
        if path == Path::new("conduit.yaml") {
            let source = String::from_utf8(bytes).unwrap();
            let client = scripted_client(name);
            let prefix = format!("command: [bin/{name}");
            let scripted = format!(
                "{prefix}, --client-program, {}",
                serde_json::to_string(&client).unwrap()
            );
            let mut source = source.replace(&prefix, &scripted);
            if name == "agent-claude-code" {
                let login = fs::read(parent.join("agent-codex-scripted.tar.gz")).unwrap();
                let digest = conduit_controller::packages::bytes_digest(&login);
                let packages = format!(
                    "packages:\n  example.org/conduit/agent-codex: {{version: 0.1.0, digest: '{digest}'}}\nexports:"
                );
                source = source.replacen("exports:", &packages, 1);
            }
            if name == "agent-codex" {
                let mut count = 0;
                for command in source
                    .lines()
                    .map(str::trim)
                    .filter(|line| line.starts_with("command:"))
                {
                    assert!(
                        command.starts_with(&scripted),
                        "Codex item lacks the scripted client"
                    );
                    count += 1;
                }
                assert_eq!(count, 2, "expected a worker and a login");
            }
            bytes = source.into_bytes();
        }
        let mut h = tar::Header::new_ustar();
        h.set_size(bytes.len() as u64);
        h.set_mode(mode);
        h.set_uid(0);
        h.set_gid(0);
        h.set_mtime(0);
        h.set_cksum();
        packed.append_data(&mut h, path, bytes.as_slice()).unwrap();
    }
    let bytes = packed.into_inner().unwrap().finish().unwrap();
    let digest = conduit_controller::packages::bytes_digest(&bytes);
    let path = parent.join(format!("{name}-scripted.tar.gz"));
    fs::write(&path, bytes).unwrap();
    format!("{}#{digest}", path.display())
}

fn scripted_client(name: &str) -> PathBuf {
    let directory = repo().join("packages").join(name);
    let output = Command::new("cargo")
        .current_dir(&directory)
        .envs(package_target_dir(&directory).map(|dir| ("CARGO_TARGET_DIR", dir)))
        .args(["metadata", "--format-version", "1", "--no-deps"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let metadata: Value = serde_json::from_slice(&output.stdout).unwrap();
    Path::new(metadata["target_directory"].as_str().unwrap())
        .join("release")
        .join(format!("scripted-client{}", std::env::consts::EXE_SUFFIX))
}

#[test]
fn cli_admits_alternate_and_linked_package_manifests() {
    use std::io::Read;
    for (filename, link) in [
        ("conduit.yml", None),
        ("conduit.json", None),
        ("conduit.yaml", Some(tar::EntryType::Link)),
        ("conduit.yaml", Some(tar::EntryType::Symlink)),
    ] {
        let parent = tempfile::tempdir_in(conduitd::store_checks::socket_root()).unwrap();
        let root = repo();
        let source =
            fs::read(root.join("conformance/fixtures/install-archives/hardlink.tar.gz")).unwrap();
        let mut original = tar::Archive::new(flate2::read::GzDecoder::new(source.as_slice()));
        let mut packed = tar::Builder::new(flate2::write::GzEncoder::new(
            Vec::new(),
            flate2::Compression::default(),
        ));
        for entry in original.entries().unwrap() {
            let mut entry = entry.unwrap();
            let path = entry.path().unwrap().into_owned();
            if path == Path::new("conduit.yaml") {
                continue;
            }
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).unwrap();
            let manifest = path == Path::new("a-manifest");
            if manifest {
                bytes = String::from_utf8(bytes)
                    .unwrap()
                    .replace("example.org/s1/filesystem", "example.org/test/manifest")
                    .into_bytes();
            }
            let path = if manifest && link.is_none() {
                Path::new(filename)
            } else {
                &path
            };
            if manifest && filename.ends_with(".json") {
                let value = conduit_loader::read_bytes(conduit_loader::Syntax::Yaml, &bytes)
                    .unwrap()[0]
                    .to_json();
                bytes = serde_json::to_vec(&value).unwrap();
            }
            let mut h = tar::Header::new_ustar();
            h.set_size(bytes.len() as u64);
            h.set_mode(0o644);
            h.set_cksum();
            packed.append_data(&mut h, path, bytes.as_slice()).unwrap();
        }
        if let Some(kind) = link {
            let mut h = tar::Header::new_ustar();
            h.set_entry_type(kind);
            h.set_size(0);
            h.set_mode(0o644);
            h.set_link_name("a-manifest").unwrap();
            h.set_cksum();
            packed.append_data(&mut h, filename, &[][..]).unwrap();
        }
        let bytes = packed.into_inner().unwrap().finish().unwrap();
        let archive = parent.path().join("package.tar.gz");
        fs::write(&archive, &bytes).unwrap();
        let argument = format!(
            "{}#{}",
            archive.display(),
            conduit_controller::packages::bytes_digest(&bytes)
        );
        let project = parent.path().join("project");
        fs::create_dir(&project).unwrap();
        fs::write(
            project.join("conduit.yaml"),
            format!("apiVersion: {}\n", spec_api(&root)),
        )
        .unwrap();
        let store = parent.path().join("store");
        cli(&store, "init", &[]);
        let output = cli(
            &store,
            "register",
            &["--package", &argument, project.to_str().unwrap()],
        );
        assert_eq!(output["accepted"], true, "{filename} {link:?}: {output}");
        let shell = Shell::open_with_role(
            &store,
            boundary::context(&root).unwrap(),
            Config::default(),
            Some(&parent.path().join("config")),
        )
        .unwrap();
        assert_eq!(shell.state().unwrap().installed_packages.len(), 1);
    }
}

#[test]
fn codex_login_resource_registers_through_the_controller() {
    let repository = repo();
    let spec = conduit_loader::Specification::read(&repository.join("spec")).unwrap();
    let parent = tempfile::tempdir_in(conduitd::store_checks::socket_root()).unwrap();
    let shell = Shell::open(
        &parent.path().join("store"),
        boundary::context(&repository).unwrap(),
        Config::default(),
    )
    .unwrap();
    shell.submit(
        json!({"kind": "first-start", "machine": conduitd::local_machine(BTreeMap::new()).unwrap()}),
        &MissingExecutor,
    )
    .unwrap();
    boundary::install_package(&shell, &repository, &pack("agent")).unwrap();
    boundary::install_package(&shell, &repository, &pack("agent-codex")).unwrap();

    let address = "example.org/conduit/agent-codex";
    let state = shell.state().unwrap();
    let installed = state
        .installed_packages
        .iter()
        .find(|installed| installed.package.address == address)
        .unwrap();
    let project_dir = parent.path().join("project");
    fs::create_dir(&project_dir).unwrap();
    let api = &spec.names().api_version;
    for (file, content) in [
        (
            "conduit.json",
            json!({
                "apiVersion": api, "packages": {address: {
                    "version": installed.package.version, "digest": installed.package.digest
                }}
            }),
        ),
        (
            "agents.json",
            json!({
                "apiVersion": api, "fleet": "operators",
                "pools": {"logins": {"type": "github.com/shrav-k/conduit/core#pool.v1"}},
                "resources": {
                    "login": {
                        "type": format!("{address}#codex-login.v1"), "machine":"local",
                        "owner": "logins", "config": {"modelAccount": "account-a","guard":trial_guard()}
                    }
                },
                "agents": {
                    "agent-a": {"type": format!("{address}#codex.v1"), "machine":"local", "consumes":{"model-login":{"to":{"kind":"Resource","name":"login"},"protocol":"filesystem","operations":["read","write"]}}},
                    "agent-b": {"type": format!("{address}#codex.v1"), "machine":"local", "consumes":{"model-login":{"to":{"kind":"Resource","name":"login"},"protocol":"filesystem","operations":["read","write"]}}}
                }
            }),
        ),
    ] {
        fs::write(
            project_dir.join(file),
            serde_json::to_vec(&content).unwrap(),
        )
        .unwrap();
    }

    let project = boundary::project(&project_dir, &spec).unwrap();
    let root_id = id(&shell, "root");
    let route = state
        .objects
        .iter()
        .find(|object| object["local_name"] == "management" && object["consumer"] == root_id)
        .unwrap();
    let register = |submitted: &conduit_controller::packages::Project| {
        shell
            .submit(
                json!({
                    "kind": "register-project",
                    "snapshots": [],
                    "builtin": shell.context.builtin,
                    "project": submitted,
                    "request": {
                        "sender": root_id, "caller": root_id, "conduit": route["id"],
                        "target": route["target"],
                        "operation": format!("{}#register.v1", shell.context.core_package),
                    },
                }),
                &MissingExecutor,
            )
            .unwrap()
    };
    for (key, invalid) in [
        ("billing", json!("paid-from-first-token")),
        ("paidUsage", json!("allow")),
        ("whenUnknown", json!("one-trial")),
        ("staleAfterMinutes", json!(10)),
    ] {
        let mut refused = project.clone();
        let config = refused
            .documents
            .iter_mut()
            .find_map(|doc| doc.pointer_mut("/spec/config/guard"))
            .unwrap();
        config[key] = invalid;
        let r = register(&refused);
        assert_ne!(r["accepted"], true, "{key} escaped the trial limits");
        assert!(
            r["diagnostics"]
                .as_array()
                .unwrap()
                .iter()
                .any(
                    |d| matches!(d["ruleId"].as_str(), Some("TPL-114" | "LGN-002"))
                        && d.to_string().contains(&format!("/guard/{key}"))
                ),
            "{r}"
        );
    }
    let reply = register(&project);
    assert_eq!(reply["accepted"], true, "{reply}");
    let state = shell.state().unwrap();
    let login = id(&shell, "login");
    for name in ["agent-a", "agent-b"] {
        let agent = state
            .objects
            .iter()
            .find(|object| {
                object["kind"] == "Agent" && object["name"] == name && object.get("spec").is_none()
            })
            .unwrap();
        assert_eq!(agent["login_link"]["resource"], login);
    }
}

#[test]
fn claude_account_home_registers_through_the_controller() {
    let repository = repo();
    let spec = conduit_loader::Specification::read(&repository.join("spec")).unwrap();
    let parent = tempfile::tempdir_in(conduitd::store_checks::socket_root()).unwrap();
    let shell = Shell::open(
        &parent.path().join("store"),
        boundary::context(&repository).unwrap(),
        Config::default(),
    )
    .unwrap();
    shell.submit(
        json!({"kind": "first-start", "machine": conduitd::local_machine(BTreeMap::new()).unwrap()}),
        &MissingExecutor,
    )
    .unwrap();
    boundary::install_package(&shell, &repository, &pack("agent-claude-code")).unwrap();

    let address = "example.org/conduit/agent-claude-code";
    let state = shell.state().unwrap();
    let installed = state
        .installed_packages
        .iter()
        .find(|installed| installed.package.address == address)
        .unwrap();
    let project_dir = parent.path().join("project");
    fs::create_dir(&project_dir).unwrap();
    let api = &spec.names().api_version;
    for (file, content) in [
        (
            "conduit.json",
            json!({
                "apiVersion": api, "packages": {address: {
                    "version": installed.package.version, "digest": installed.package.digest
                }}
            }),
        ),
        (
            "agents.json",
            json!({
                "apiVersion": api, "fleet": "operators",
                "pools": {"logins": {"type": "github.com/shrav-k/conduit/core#pool.v1"}},
                "resources": {
                    "login": {
                        "type": format!("{address}#account-home.v1"), "machine":"local",
                        "owner": "logins", "config": {"modelAccount": "account-a"}
                    }
                },
                "agents": {
                    "agent-a": {"type": format!("{address}#claude-code.v3"), "machine":"local", "consumes":{"model-login":{"to":{"kind":"Resource","name":"login"},"protocol":"filesystem","operations":["read","write"]}}},
                    "agent-b": {"type": format!("{address}#claude-code.v3"), "machine":"local", "consumes":{"model-login":{"to":{"kind":"Resource","name":"login"},"protocol":"filesystem","operations":["read","write"]}}}
                }
            }),
        ),
    ] {
        fs::write(
            project_dir.join(file),
            serde_json::to_vec(&content).unwrap(),
        )
        .unwrap();
    }

    let project = boundary::project(&project_dir, &spec).unwrap();
    let root_id = id(&shell, "root");
    let route = state
        .objects
        .iter()
        .find(|object| object["local_name"] == "management" && object["consumer"] == root_id)
        .unwrap();
    let reply = shell
        .submit(
            json!({
                "kind": "register-project",
                "snapshots": [],
                "builtin": shell.context.builtin,
                "project": project,
                "request": {
                    "sender": root_id, "caller": root_id, "conduit": route["id"],
                    "target": route["target"],
                    "operation": format!("{}#register.v1", shell.context.core_package),
                },
            }),
            &MissingExecutor,
        )
        .unwrap();
    assert_eq!(reply["accepted"], true, "{reply}");
    let state = shell.state().unwrap();
    let login = id(&shell, "login");
    for name in ["agent-a", "agent-b"] {
        let agent = state
            .objects
            .iter()
            .find(|object| {
                object["kind"] == "Agent" && object["name"] == name && object.get("spec").is_none()
            })
            .unwrap();
        assert_eq!(agent["login_link"]["resource"], login);
    }
}

#[test]
fn codex_roles_register_through_the_controller() {
    let repository = repo();
    let spec = conduit_loader::Specification::read(&repository.join("spec")).unwrap();
    let parent = tempfile::tempdir_in(conduitd::store_checks::socket_root()).unwrap();
    let shell = Shell::open(
        &parent.path().join("store"),
        boundary::context(&repository).unwrap(),
        Config::default(),
    )
    .unwrap();
    shell.submit(
        json!({"kind": "first-start", "machine": conduitd::local_machine(BTreeMap::new()).unwrap()}),
        &MissingExecutor,
    )
    .unwrap();
    boundary::install_package(&shell, &repository, &pack("agent")).unwrap();
    boundary::install_package(&shell, &repository, &pack("agent-codex")).unwrap();

    let address = "example.org/conduit/agent-codex";
    let state = shell.state().unwrap();
    let installed = state
        .installed_packages
        .iter()
        .find(|installed| installed.package.address == address)
        .unwrap();
    let project_dir = parent.path().join("project");
    fs::create_dir(&project_dir).unwrap();
    let api = &spec.names().api_version;
    for (file, content) in [
        (
            "conduit.json",
            json!({
                "apiVersion": api, "packages": {address: {
                    "version": installed.package.version, "digest": installed.package.digest
                }}
            }),
        ),
        (
            "agents.json",
            json!({
                "apiVersion": api, "fleet": "operators",
                "pools": {"logins": {"type": "github.com/shrav-k/conduit/core#pool.v1"}},
                "resources": {
                    "login": {
                        "type": format!("{address}#codex-login.v1"), "machine":"local",
                        "owner": "logins", "config": {"modelAccount": "account-a","guard":trial_guard()}
                    }
                },
                "agents": {
                    "agent-a": {"type": format!("{address}#codex.v1"), "machine":"local", "consumes":{"model-login":{"to":{"kind":"Resource","name":"login"},"protocol":"filesystem","operations":["read","write"]}}, "config": {"instructions": "Report the result.", "outputSchema": "{\"type\":\"object\"}"}},
                    "agent-b": {"type": format!("{address}#codex.v1"), "machine":"local", "consumes":{"model-login":{"to":{"kind":"Resource","name":"login"},"protocol":"filesystem","operations":["read","write"]}}}
                }
            }),
        ),
    ] {
        fs::write(
            project_dir.join(file),
            serde_json::to_vec(&content).unwrap(),
        )
        .unwrap();
    }

    let project = boundary::project(&project_dir, &spec).unwrap();
    let root_id = id(&shell, "root");
    let route = state
        .objects
        .iter()
        .find(|object| object["local_name"] == "management" && object["consumer"] == root_id)
        .unwrap();
    let reply = shell
        .submit(
            json!({
                "kind": "register-project",
                "snapshots": [],
                "builtin": shell.context.builtin,
                "project": project,
                "request": {
                    "sender": root_id, "caller": root_id, "conduit": route["id"],
                    "target": route["target"],
                    "operation": format!("{}#register.v1", shell.context.core_package),
                },
            }),
            &MissingExecutor,
        )
        .unwrap();
    assert_eq!(reply["accepted"], true, "{reply}");
    let state = shell.state().unwrap();
    let login = id(&shell, "login");
    for name in ["agent-a", "agent-b"] {
        let agent = state
            .objects
            .iter()
            .find(|object| {
                object["kind"] == "Agent" && object["name"] == name && object.get("spec").is_none()
            })
            .unwrap();
        assert_eq!(agent["login_link"]["resource"], login);
        if name == "agent-a" {
            assert_eq!(agent["config"]["instructions"], "Report the result.");
            assert_eq!(agent["config"]["outputSchema"], r#"{"type":"object"}"#);
        } else {
            assert_eq!(agent["config"].get("instructions"), Some(&Value::Null));
            assert_eq!(agent["config"].get("outputSchema"), Some(&Value::Null));
        }
    }
}

#[test]
fn claude_code_v4_registers_through_the_controller() {
    let repository = repo();
    let spec = conduit_loader::Specification::read(&repository.join("spec")).unwrap();
    let parent = tempfile::tempdir_in(conduitd::store_checks::socket_root()).unwrap();
    let shell = Shell::open(
        &parent.path().join("store"),
        boundary::context(&repository).unwrap(),
        Config::default(),
    )
    .unwrap();
    shell.submit(
        json!({"kind": "first-start", "machine": conduitd::local_machine(BTreeMap::new()).unwrap()}),
        &MissingExecutor,
    )
    .unwrap();
    boundary::install_package(&shell, &repository, &pack("agent-claude-code")).unwrap();

    let address = "example.org/conduit/agent-claude-code";
    let state = shell.state().unwrap();
    let installed = state
        .installed_packages
        .iter()
        .find(|installed| installed.package.address == address)
        .unwrap();
    let project_dir = parent.path().join("project");
    fs::create_dir(&project_dir).unwrap();
    let api = &spec.names().api_version;
    for (file, content) in [
        (
            "conduit.json",
            json!({
                "apiVersion": api, "packages": {address: {
                    "version": installed.package.version, "digest": installed.package.digest
                }}
            }),
        ),
        (
            "agents.json",
            json!({
                "apiVersion": api, "fleet": "operators",
                "pools": {"logins": {"type": "github.com/shrav-k/conduit/core#pool.v1"}},
                "resources": {
                    "login": {
                        "type": format!("{address}#account-home.v1"), "machine":"local",
                        "owner": "logins", "config": {"modelAccount": "account-a"}
                    }
                },
                "agents": {
                    "agent-a": {"type": format!("{address}#claude-code.v4"), "machine":"local", "consumes":{"model-login":{"to":{"kind":"Resource","name":"login"},"protocol":"filesystem","operations":["read","write"]}}, "config": {"instructions": "Report the result.", "outputSchema": "{\"type\":\"object\"}"}},
                    "agent-b": {"type": format!("{address}#claude-code.v4"), "machine":"local", "consumes":{"model-login":{"to":{"kind":"Resource","name":"login"},"protocol":"filesystem","operations":["read","write"]}}}
                }
            }),
        ),
    ] {
        fs::write(
            project_dir.join(file),
            serde_json::to_vec(&content).unwrap(),
        )
        .unwrap();
    }

    let project = boundary::project(&project_dir, &spec).unwrap();
    let root_id = id(&shell, "root");
    let route = state
        .objects
        .iter()
        .find(|object| object["local_name"] == "management" && object["consumer"] == root_id)
        .unwrap();
    let reply = shell
        .submit(
            json!({
                "kind": "register-project",
                "snapshots": [],
                "builtin": shell.context.builtin,
                "project": project,
                "request": {
                    "sender": root_id, "caller": root_id, "conduit": route["id"],
                    "target": route["target"],
                    "operation": format!("{}#register.v1", shell.context.core_package),
                },
            }),
            &MissingExecutor,
        )
        .unwrap();
    assert_eq!(reply["accepted"], true, "{reply}");
    let state = shell.state().unwrap();
    let login = id(&shell, "login");
    for name in ["agent-a", "agent-b"] {
        let agent = state
            .objects
            .iter()
            .find(|object| {
                object["kind"] == "Agent" && object["name"] == name && object.get("spec").is_none()
            })
            .unwrap();
        assert_eq!(agent["login_link"]["resource"], login);
        if name == "agent-a" {
            assert_eq!(agent["config"]["instructions"], "Report the result.");
            assert_eq!(agent["config"]["outputSchema"], r#"{"type":"object"}"#);
        } else {
            assert_eq!(agent["config"].get("instructions"), Some(&Value::Null));
            assert_eq!(agent["config"].get("outputSchema"), Some(&Value::Null));
        }
    }
}

#[test]
fn claude_code_v5_registers_through_the_controller() {
    let repository = repo();
    let spec = conduit_loader::Specification::read(&repository.join("spec")).unwrap();
    let parent = tempfile::tempdir_in(conduitd::store_checks::socket_root()).unwrap();
    let shell = Shell::open(
        &parent.path().join("store"),
        boundary::context(&repository).unwrap(),
        Config::default(),
    )
    .unwrap();
    shell.submit(
        json!({"kind": "first-start", "machine": conduitd::local_machine(BTreeMap::new()).unwrap()}),
        &MissingExecutor,
    )
    .unwrap();
    boundary::install_package(&shell, &repository, &pack("agent-claude-code")).unwrap();

    let address = "example.org/conduit/agent-claude-code";
    let state = shell.state().unwrap();
    let installed = state
        .installed_packages
        .iter()
        .find(|installed| installed.package.address == address)
        .unwrap();
    let project_dir = parent.path().join("project");
    fs::create_dir(&project_dir).unwrap();
    let api = &spec.names().api_version;
    for (file, content) in [
        (
            "conduit.json",
            json!({
                "apiVersion": api, "packages": {address: {
                    "version": installed.package.version, "digest": installed.package.digest
                }}
            }),
        ),
        (
            "agents.json",
            json!({
                "apiVersion": api, "fleet": "operators",
                "pools": {"logins": {"type": "github.com/shrav-k/conduit/core#pool.v1"}},
                "resources": {
                    "login": {
                        "type": format!("{address}#account-home.v1"), "machine":"local",
                        "owner": "logins", "config": {"modelAccount": "account-a"}
                    }
                },
                "agents": {
                    "agent-a": {"type": format!("{address}#claude-code.v5"), "machine":"local", "consumes":{"model-login":{"to":{"kind":"Resource","name":"login"},"protocol":"filesystem","operations":["read","write"]}}},
                }
            }),
        ),
    ] {
        fs::write(
            project_dir.join(file),
            serde_json::to_vec(&content).unwrap(),
        )
        .unwrap();
    }

    let project = boundary::project(&project_dir, &spec).unwrap();
    let root_id = id(&shell, "root");
    let route = state
        .objects
        .iter()
        .find(|object| object["local_name"] == "management" && object["consumer"] == root_id)
        .unwrap();
    let reply = shell
        .submit(
            json!({
                "kind": "register-project",
                "snapshots": [],
                "builtin": shell.context.builtin,
                "project": project,
                "request": {
                    "sender": root_id, "caller": root_id, "conduit": route["id"],
                    "target": route["target"],
                    "operation": format!("{}#register.v1", shell.context.core_package),
                },
            }),
            &MissingExecutor,
        )
        .unwrap();
    assert_eq!(reply["accepted"], true, "{reply}");
    let state = shell.state().unwrap();
    let template = state
        .objects
        .iter()
        .find(|object| {
            object["kind"] == "Agent"
                && object["name"] == "agent-a--t"
                && object.get("spec").is_some()
        })
        .expect("missing resolved Agent template");
    let setup = format!("{}#setup-hook.v1", shell.context.core_package);
    assert_eq!(
        template["resolved_implementations"][setup]["selection"],
        format!("{address}#wrapper-v5")
    );
}

#[test]
fn claude_account_home_v2_registers_through_the_controller() {
    for scenario in ["valid", "pair", "agent"] {
        let repository = repo();
        let spec = conduit_loader::Specification::read(&repository.join("spec")).unwrap();
        let parent = tempfile::tempdir_in(conduitd::store_checks::socket_root()).unwrap();
        let shell = Shell::open(
            &parent.path().join("store"),
            boundary::context(&repository).unwrap(),
            Config::default(),
        )
        .unwrap();
        shell.submit(
        json!({"kind": "first-start", "machine": conduitd::local_machine(BTreeMap::new()).unwrap()}),
        &MissingExecutor,
    )
    .unwrap();
        boundary::install_package(&shell, &repository, &pack("agent-claude-code")).unwrap();

        let address = "example.org/conduit/agent-claude-code";
        let state = shell.state().unwrap();
        let installed = state
            .installed_packages
            .iter()
            .find(|installed| installed.package.address == address)
            .unwrap();
        assert_eq!(installed.package.version, "0.2.6");
        let mut levers = json!({"billing":"included","paidUsage":"refuse","whenUnknown":"one-trial",
        "staleAfterMinutes":60,"usageRead":"when-stale",
        "windows":{"default":{"warnAt":80,"refuseAt":90},"claude/opus/*":{"refuseAt":85}}});
        if scenario == "pair" {
            levers["whenUnknown"] = json!("allow");
        }
        let project_dir = parent.path().join("project");
        fs::create_dir(&project_dir).unwrap();
        let api = &spec.names().api_version;
        for (file, content) in [
            (
                "conduit.json",
                json!({
                    "apiVersion": api, "packages": {address: {
                        "version": installed.package.version, "digest": installed.package.digest
                    }}
                }),
            ),
            (
                "agents.json",
                json!({
                    "apiVersion": api, "fleet": "operators",
                    "pools": {"logins": {"type": "github.com/shrav-k/conduit/core#pool.v1"}},
                    "resources": {
                        "login": {
                            "type": format!("{address}#account-home.v2"), "machine":"local",
                            "owner": "logins", "config": {"modelAccount": "", "guard": levers}
                        }
                    },
                    "agents": if scenario == "agent" {json!({
                        "agent": {"type": format!("{address}#claude-code.v5"), "machine":"local", "consumes":{"model-login":{"to":{"kind":"Resource","name":"login"},"protocol":"filesystem","operations":["read","write"]}}}
                    })} else {json!({})}
                }),
            ),
        ] {
            fs::write(
                project_dir.join(file),
                serde_json::to_vec(&content).unwrap(),
            )
            .unwrap();
        }

        let project = match boundary::project(&project_dir, &spec) {
            Ok(project) => project,
            Err(error) => {
                assert_eq!(
                    scenario, "pair",
                    "unexpected registration diagnostic: {error}"
                );
                assert!(error.to_string().contains("REV-015"), "{error}");
                println!("pair diagnostic: REV-015");
                continue;
            }
        };
        let root_id = id(&shell, "root");
        let route = state
            .objects
            .iter()
            .find(|object| object["local_name"] == "management" && object["consumer"] == root_id)
            .unwrap();
        let reply = shell
            .submit(
                json!({
                    "kind": "register-project",
                    "snapshots": [],
                    "builtin": shell.context.builtin,
                    "project": project,
                    "request": {
                        "sender": root_id, "caller": root_id, "conduit": route["id"],
                        "target": route["target"],
                        "operation": format!("{}#register.v1", shell.context.core_package),
                    },
                }),
                &MissingExecutor,
            )
            .unwrap();
        if scenario == "valid" {
            assert_eq!(reply["accepted"], true, "{reply}");
            assert!(!id(&shell, "login").is_empty());
        } else {
            assert_ne!(reply["accepted"], true, "{reply}");
            let text = reply.to_string();
            let rule = "LGN-002";
            assert!(text.contains(rule), "{reply}");
            assert!(text.contains("invalid"), "{reply}");
            if scenario == "agent" {
                assert!(
                    text.contains("claude-code.v5") && text.contains("account-home.v2"),
                    "{reply}"
                );
            }
            println!("{scenario} diagnostic: {rule}");
        }
    }
}
