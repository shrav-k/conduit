//! Live S1 packages with scripted native clients and a scripted filesystem (no npm).
mod common;
mod package_target;
mod wait_support;

use conduit_shell::{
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
fn invoke(
    shell: &Shell,
    executor: &dyn conduit_shell::Executor,
    tool: &str,
    arguments: Value,
) -> Value {
    let reply=shell.submit(json!({"kind":"invoke","request":{"identity":{"kind":"instance","id":id(shell,"root")},"tool":tool,"arguments":arguments}}),executor).unwrap();
    assert_eq!(reply["isError"], false, "{reply}");
    reply
}
#[test]
#[ignore]
fn scripted_filesystem() {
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
        ["agent-claude-code", "agent-codex"]
            .into_iter()
            .map(|name| (name, build_archive(name)))
            .collect()
    })[name]
        .clone()
}

fn build_archive(name: &str) -> String {
    let path = repo().join("packages").join(name);
    assert!(
        Command::new("cargo")
            .current_dir(&path)
            .envs(package_target_dir(&path).map(|dir| ("CARGO_TARGET_DIR", dir)))
            .args(["build", "--locked", "--release", "--bin", "scripted-client"])
            .status()
            .unwrap()
            .success()
    );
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
        Command::new(env!("CARGO_BIN_EXE_conduit"))
            .arg(verb)
            .arg("--store")
            .arg(store)
            .args(args),
    );
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    serde_json::from_slice(&o.stdout).unwrap()
}

#[test]
fn agent_package_templates_resolve_through_the_engine() {
    let root = repo();
    let spec = conduit_loader::Specification::read(&root.join("spec")).unwrap();
    for (name, agent_type) in [
        ("agent-claude-code", "claude-code.v2"),
        ("agent-codex", "codex.v2"),
    ] {
        let parent = tempfile::tempdir().unwrap();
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
                    "machine": conduit_shell::local_machine(BTreeMap::new()).unwrap(),
                }),
                &MissingExecutor,
            )
            .unwrap();
        boundary::install_package(&shell, &root, &pack(name)).unwrap();

        let address = format!("example.org/conduit/{name}");
        let state = shell.state().unwrap();
        let installed = state
            .installed_packages
            .iter()
            .find(|installed| installed.package.address == address)
            .unwrap();
        let project_dir = parent.path().join("project");
        fs::create_dir(&project_dir).unwrap();
        let api = &spec.names().api_version;
        fs::write(
            project_dir.join("conduit.json"),
            serde_json::to_vec(&json!({
                "apiVersion": api,
                "packages": {
                    &address: {
                        "version": installed.package.version,
                        "digest": installed.package.digest,
                    }
                },
            }))
            .unwrap(),
        )
        .unwrap();
        let qualified_type = format!("{address}#{agent_type}");
        fs::write(
            project_dir.join("agents.json"),
            serde_json::to_vec(&json!({
                "apiVersion": api,
                "fleet": "operators",
                "agents": {
                    "turn-agent": {
                        "type": qualified_type,
                        "config": {"account": null},
                        "operator": {"from": format!("{address}#turn")},
                    },
                    "conversation-agent": {
                        "type": qualified_type,
                        "config": {"account": null},
                        "operator": {"from": format!("{address}#conversation")},
                    }
                },
            }))
            .unwrap(),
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
                json!([format!("{address}#turn.v1")]),
            ),
            (
                "conversation-agent--operator",
                json!([
                    format!("{address}#turn.v1"),
                    format!("{address}#new-conversation.v1"),
                ]),
            ),
        ] {
            let conduit = state
                .objects
                .iter()
                .find(|o| o["kind"] == "Conduit" && o["name"] == conduit_name)
                .unwrap();
            assert_eq!(conduit["capability"], format!("{address}#conversation.v1"));
            assert_eq!(conduit["operations"], operations);
        }
    }
}

#[test]
fn live_s1_scripted_agents_call_engine_with_distinct_run_identities() {
    // IFC-012/IFC-033: preserve every assertion through the shared setup.
    let parent = tempfile::tempdir().unwrap();
    let (shell, store, _) = setup_s1(parent.path());
    run_agents(shell, &store);
}

// IFC-033: register the same S1 project for the live run and latency measurement.
fn setup_s1(parent: &Path) -> (Arc<Shell>, PathBuf, Duration) {
    let root = repo();
    let store = parent.join("store");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let shell = Arc::new(
        Shell::open(
            &store,
            boundary::context(&root).unwrap(),
            Config {
                engine_url: format!("http://127.0.0.1:{port}/mcp"),
                initialize_timeout: wait_support::HANG,
                call_timeout: wait_support::HANG,
                ..Config::default()
            },
        )
        .unwrap(),
    );
    shell.submit(json!({"kind":"first-start","machine":conduit_shell::local_machine(BTreeMap::new()).unwrap()}),&MissingExecutor).unwrap();
    for name in ["agent-claude-code", "agent-codex"] {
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
        let package = pack(name);
        let before = shell.state().unwrap();
        let path = package.rsplit_once('#').unwrap().0;
        assert!(
            boundary::install_package(&shell, &root, &format!("{path}#{}", "0".repeat(64)))
                .is_err()
        );
        assert_eq!(shell.state().unwrap(), before);
        // CLI installation of the unmodified package, without executing any client.
        let catalog_store = parent.join(format!("catalog-{name}"));
        cli(&catalog_store, "init", &[]);
        let template = parent.join(format!("template-{name}"));
        fs::create_dir(&template).unwrap();
        let (ty, version) = if name == "agent-codex" {
            ("codex.v1", "0.2.7")
        } else {
            ("claude-code.v1", "0.2.6")
        };
        fs::write(template.join("conduit.yaml"),format!("apiVersion: {}\npackages:\n  example.org/conduit/{name}:\n    version: {version}\n    digest: sha256:{}\n",spec_api(&root),package.rsplit_once('#').unwrap().1)).unwrap();
        fs::write(template.join("template.yaml"),format!("apiVersion: {}\nkind: Agent\nmetadata:\n  name: test-template\nspec:\n  type: example.org/conduit/{name}#{ty}\n  config:\n    accountServices: false\n    peerMessaging: false\n",spec_api(&root))).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_conduit"))
            .args(["register", "--store"])
            .arg(&catalog_store)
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
        project.manifest.as_mut().unwrap()["packages"][&installed.package.address]["digest"] =
            json!(installed.package.digest);
    }
    for d in &mut project.documents {
        if d["kind"] == "Resource" {
            let path = parent.join(d["metadata"]["name"].as_str().unwrap());
            fs::create_dir(&path).unwrap();
            d["arguments"]["root"] = json!(path);
        }
    }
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
fn setup_instances(shell: &Shell, executor: &dyn conduit_shell::Executor) {
    for (kind, name) in [
        ("Pool", "workspace"),
        ("Fleet", "s1"),
        ("Resource", "shared"),
        ("Resource", "history"),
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
            json!({"instance":{"kind":kind,"name":name}}),
        );
    }
}

fn run_agents(shell: Arc<Shell>, store: &Path) {
    // ACC-033/IMP-002: the shared setup loop preserves the live isolation assertions.
    let runner = Runner::new(&shell, env!("CARGO_BIN_EXE_conduit").into()).unwrap();
    let executor = Arc::new(ServingExecutor::new(runner.executor()));
    let completion: Arc<dyn conduit_shell::Executor> = executor.clone();
    runner.set_completion_executor(Arc::downgrade(&completion));
    setup_instances(&shell, executor.as_ref());
    // Starting wrappers and listing their tools must not start either scripted client.
    assert_eq!(runner.running_count(), 4);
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
    let port = url::Url::parse(&shell.config.engine_url)
        .unwrap()
        .port()
        .unwrap();
    wait_support::until(
        "engine port",
        wait_support::HANG,
        Duration::from_millis(10),
        || std::net::TcpStream::connect(("127.0.0.1", port)).is_ok(),
    );
    shell.issue_client_token(&id(&shell, "root")).unwrap();
    for (name, turn, count) in [
        ("agent-a", "turn-a.turn.v1", 5),
        ("agent-b", "turn-b.turn.v1", 6),
    ] {
        let reply = cli(store, "call", &[turn, r#"{"message":"ENGINE"}"#]);
        assert_eq!(reply["isError"], false, "{reply}");
        assert_eq!(reply["structuredContent"]["text"], "engine reached");
        assert_eq!(
            reply["structuredContent"]["clientTools"]["observations"][0]["names"]
                .as_array()
                .unwrap()
                .len(),
            count
        );
        let state = shell.state().unwrap();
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
    let actual_clients: std::collections::BTreeSet<_> = native_workdirs
        .iter()
        .map(|p| {
            PathBuf::from(fs::read_to_string(p.join("client-started")).unwrap())
                .canonicalize()
                .unwrap()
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
    // other Agent and the two filesystem runs available.
    let retired = id(&shell, "agent-a");
    let reply = cli(
        store,
        "call",
        &[
            "s1.retire.v1",
            r#"{"instance":{"kind":"Agent","name":"agent-a"}}"#,
        ],
    );
    assert_eq!(reply["isError"], false, "{reply}");
    assert_eq!(runner.running_count(), 3);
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
    let parent = tempfile::tempdir().unwrap();
    let (shell, store, registration_time) = setup_s1(parent.path());
    let runner = Runner::new(&shell, env!("CARGO_BIN_EXE_conduit").into()).unwrap();
    let executor = Arc::new(ServingExecutor::new(runner.executor()));
    let completion: Arc<dyn conduit_shell::Executor> = executor.clone();
    runner.set_completion_executor(Arc::downgrade(&completion));
    setup_instances(&shell, executor.as_ref());
    let root = id(&shell, "root");
    for (name, input) in [
        (
            "list-tools",
            json!({"kind":"list-tools","identity":{"kind":"instance","id":root}}),
        ),
        (
            "s1.inspect.v1",
            json!({"kind":"invoke","request":{"identity":{"kind":"instance","id":root},"tool":"s1.inspect.v1","arguments":{"object":{"kind":"Agent","name":"agent-a"}}}}),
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
        fs::metadata(store.join("state.json")).unwrap().len(),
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
        if path == Path::new("conduit.yaml") {
            let source = String::from_utf8(bytes).unwrap();
            let client = scripted_client(name);
            let source = if name == "agent-codex" {
                source.replace("command: [bin/agent-codex, --login-resource, --admission]",
                    &format!("command: [bin/agent-codex, --client-program, {}, --login-resource, --admission]",
                        serde_json::to_string(&client).unwrap()))
            } else {
                source
            };
            bytes = source
                .replace(
                    &format!("command: [bin/{name}]"),
                    &format!(
                        "command: [bin/{name}, --client-program, {}]",
                        serde_json::to_string(&client).unwrap()
                    ),
                )
                .into_bytes();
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
    let digest = conduit_core::packages::bytes_digest(&bytes);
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
        let parent = tempfile::tempdir().unwrap();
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
            conduit_core::packages::bytes_digest(&bytes)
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
        let shell =
            Shell::open(&store, boundary::context(&root).unwrap(), Config::default()).unwrap();
        assert_eq!(shell.state().unwrap().installed_packages.len(), 1);
    }
}

#[test]
fn codex_login_resource_registers_through_the_engine() {
    let repository = repo();
    let spec = conduit_loader::Specification::read(&repository.join("spec")).unwrap();
    let parent = tempfile::tempdir().unwrap();
    let shell = Shell::open(
        &parent.path().join("store"),
        boundary::context(&repository).unwrap(),
        Config::default(),
    )
    .unwrap();
    shell.submit(
        json!({"kind": "first-start", "machine": conduit_shell::local_machine(BTreeMap::new()).unwrap()}),
        &MissingExecutor,
    )
    .unwrap();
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
                        "type": format!("{address}#codex-login.v1"),
                        "owner": "logins", "config": {"account": "account-a"}
                    }
                },
                "agents": {
                    "agent-a": {"type": format!("{address}#codex.v3"), "config": {"login": "login"}},
                    "agent-b": {"type": format!("{address}#codex.v3"), "config": {"login": "login"}}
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
        assert_eq!(
            agent["config"]["login"],
            json!({"id": login, "kind": "Resource"})
        );
    }
}

fn login_v2_levers() -> Value {
    json!({"billing":"included","paidUsage":"refuse","whenUnknown":"refuse",
        "staleAfterMinutes":15,"windows":{"default":{"warnAt":80,"refuseAt":90}}})
}

fn login_v2_register(
    shell: &Shell,
    parent: &Path,
    packages: Value,
    agent_type: Option<&str>,
    levers: Value,
) -> Value {
    let api = spec_api(&repo());
    let project_dir = parent.join("project");
    fs::create_dir_all(&project_dir).unwrap();
    fs::write(
        project_dir.join("conduit.json"),
        json!({"apiVersion":api,"packages":packages}).to_string(),
    )
    .unwrap();
    let mut project = json!({"apiVersion":api,"fleet":"operators",
        "pools":{"logins":{"type":"github.com/shrav-k/conduit/core#pool.v1"}},
        "resources":{"login":{"type":"example.org/conduit/agent-codex#codex-login.v2",
            "owner":"logins","config":{"account":"fixture-account","admission":levers}}},
        "conduits":{"root-logins":{"from":"github.com/shrav-k/conduit/core#root-pool",
            "consumer":{"kind":"Interface","name":"root"},"target":{"kind":"Pool","name":"logins"}}}});
    if let Some(ty) = agent_type {
        project["agents"] = json!({"worker":{"type":ty,"config":{"login":"login"}}});
        if ty.starts_with("example.org/test/") {
            project["agents"]["worker"]["operator"] =
                json!({"from":"example.org/test/admission-agent#turn"});
        }
    }
    fs::write(project_dir.join("instances.json"), project.to_string()).unwrap();
    let spec = conduit_loader::Specification::read(&repo().join("spec")).unwrap();
    let project = boundary::project(&project_dir, &spec).unwrap();
    let state = shell.state().unwrap();
    let root_id = id(shell, "root");
    let route = state
        .objects
        .iter()
        .find(|o| o["local_name"] == "management" && o["consumer"] == root_id)
        .unwrap();
    shell.submit(json!({"kind":"register-project","snapshots":[],"builtin":shell.context.builtin,
        "project":project,"request":{"sender":root_id,"caller":root_id,"conduit":route["id"],
            "target":route["target"],"operation":format!("{}#register.v1",shell.context.core_package)}}),&MissingExecutor).unwrap()
}

fn login_v2_pins(shell: &Shell) -> Value {
    let mut pins = json!({});
    for installed in &shell.state().unwrap().installed_packages {
        pins[&installed.package.address] =
            json!({"version":installed.package.version,"digest":installed.package.digest});
    }
    pins
}

#[test]
fn codex_login_v2_registers_through_the_engine() {
    for case in ["login", "agent-v5", "bad-pair"] {
        let parent = tempfile::tempdir().unwrap();
        let shell = Shell::open(
            &parent.path().join("store"),
            boundary::context(&repo()).unwrap(),
            Config::default(),
        )
        .unwrap();
        shell.submit(json!({"kind":"first-start","machine":conduit_shell::local_machine(BTreeMap::new()).unwrap()}),&MissingExecutor).unwrap();
        boundary::install_package(&shell, &repo(), &pack("agent-codex")).unwrap();
        let mut levers = login_v2_levers();
        if case == "bad-pair" {
            levers["whenUnknown"] = json!("admit");
        }
        let reply = login_v2_register(
            &shell,
            parent.path(),
            login_v2_pins(&shell),
            (case == "agent-v5").then_some("example.org/conduit/agent-codex#codex.v5"),
            levers,
        );
        if case == "login" {
            assert_eq!(reply["accepted"], true, "{reply}");
        } else {
            assert_eq!(reply["accepted"], false, "{reply}");
            if case == "agent-v5" {
                for word in ["CTR-015", "codex.v5", "codex-login.v2"] {
                    assert!(reply.to_string().contains(word), "{word}: {reply}");
                }
            }
        }
    }
}

fn login_v2_test_archive(parent: &Path, pins: Value) -> String {
    let api = spec_api(&repo());
    let manifest = json!({"apiVersion":api,"address":"example.org/test/admission-agent","version":"0.1.0",
        "packages":pins,"exports":["worker.v1","turn.v1","turns.v1","turn"],
        "implementations":{"script":{"implements":["#turn.v1"],"plain":true,
            "command":[std::env::current_exe().unwrap(),"--exact","scripted_filesystem","--ignored","--nocapture"],
            "tools":{"#turn.v1":"list_directory"}}}});
    let document = |kind: &str, name: &str, spec: Value| json!({"apiVersion":api,"kind":kind,"metadata":{"name":name},"spec":spec});
    let docs = json!([
        document(
            "Type",
            "worker.v1",
            json!({"family":"Agent","schema":{"type":"object",
            "properties":{"login":{"$ref":"github.com/shrav-k/conduit/core#resource-reference.v1"}},
            "required":["login"],"additionalProperties":false},"loginResource":{"place":"/login"},
            "admission":{"loginTypes":["example.org/conduit/agent-codex#codex-login.v2"]},
            "offers":["#turns.v1"],"requires":[],"implementation":{"#turn.v1":"#script"}})
        ),
        document(
            "Operation",
            "turn.v1",
            json!({"startsModelWork":true,"effect":"Starts one scripted turn."})
        ),
        document("Capability", "turns.v1", json!({"operations":["#turn.v1"]})),
        document(
            "Conduit",
            "turn",
            json!({"capability":"#turns.v1","operations":["#turn.v1"]})
        )
    ]);
    let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(
        Vec::new(),
        flate2::Compression::default(),
    ));
    for (name, value) in [("conduit.json", manifest), ("contracts.json", docs)] {
        let bytes = serde_json::to_vec(&value).unwrap();
        let mut header = tar::Header::new_ustar();
        header.set_size(bytes.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        tar.append_data(&mut header, name, bytes.as_slice())
            .unwrap();
    }
    let bytes = tar.into_inner().unwrap().finish().unwrap();
    let digest = conduit_core::packages::bytes_digest(&bytes);
    let path = parent.join("admission-agent.tar.gz");
    fs::write(&path, bytes).unwrap();
    format!("{}#{digest}", path.display())
}

struct LoginV2Observer {
    inner: Arc<dyn conduit_shell::Executor>,
    calls: std::sync::Mutex<Vec<Value>>,
}
impl conduit_shell::Executor for LoginV2Observer {
    fn dispatch(&self, intent: &Value) -> conduit_shell::Result<conduit_shell::Execution> {
        self.calls.lock().unwrap().push(intent["call"].clone());
        // Account identity is a fixed fixture answer; only the admission client is under test.
        if intent["call"]["params"]["name"] == "account" {
            return Ok(conduit_shell::Execution::Complete(
                json!({"kind":"result","result":{"isError":false,
                "content":[{"type":"text","text":"fixture account"}],
                "structuredContent":{"account":"fixture-account"}}}),
            ));
        }
        self.inner.dispatch(intent)
    }
    fn builtin_runner(
        &self,
        v: &Value,
        i: Option<&conduit_shell::RunIdentity>,
    ) -> conduit_shell::Result<conduit_shell::Execution> {
        self.inner.builtin_runner(v, i)
    }
    fn provider_call(
        &self,
        v: &Value,
        i: Option<&conduit_shell::RunIdentity>,
    ) -> conduit_shell::Result<conduit_shell::Execution> {
        self.inner.provider_call(v, i)
    }
    fn connect(&self, v: &Value) -> conduit_shell::Result<conduit_shell::Execution> {
        self.inner.connect(v)
    }
    fn refresh_tools_and_call(&self, v: &Value) -> conduit_shell::Result<conduit_shell::Execution> {
        self.inner.refresh_tools_and_call(v)
    }
}

fn login_v2_invoke(
    shell: &Shell,
    executor: &dyn conduit_shell::Executor,
    tool: &str,
    arguments: Value,
) -> Value {
    let ticket = shell
        .begin(
            json!({"kind":"invoke","request":{"identity":{"kind":"instance","id":id(shell,"root")},
        "tool":tool,"arguments":arguments}}),
            executor,
        )
        .unwrap();
    let until = Instant::now() + Duration::from_secs(60);
    loop {
        if let Some(reply) = ticket.try_reply().unwrap() {
            assert_eq!(reply["isError"], false, "{tool}: {reply}");
            return reply;
        }
        assert!(Instant::now() < until, "{tool}: reply timed out");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn login_v2_until(mut ready: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(60);
    while !ready() {
        assert!(
            Instant::now() < until,
            "login-v2 integration wait timed out"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn codex_login_v2_admission_ask_reaches_the_hook() {
    let parent = tempfile::tempdir().unwrap();
    let store = parent.path().join("store");
    let shell = Arc::new(
        Shell::open(
            &store,
            boundary::context(&repo()).unwrap(),
            Config::default(),
        )
        .unwrap(),
    );
    shell.submit(json!({"kind":"first-start","machine":conduit_shell::local_machine(BTreeMap::new()).unwrap()}),&MissingExecutor).unwrap();
    boundary::install_package(
        &shell,
        &repo(),
        &scripted_package(&pack("agent-codex"), "agent-codex", parent.path()),
    )
    .unwrap();
    let fixture = login_v2_test_archive(parent.path(), login_v2_pins(&shell));
    boundary::install_package(&shell, &repo(), &fixture).unwrap();
    let registered = login_v2_register(
        &shell,
        parent.path(),
        login_v2_pins(&shell),
        Some("example.org/test/admission-agent#worker.v1"),
        login_v2_levers(),
    );
    assert_eq!(registered["accepted"], true, "{registered}");
    for name in ["root-logins", "worker--operator"] {
        login_v2_invoke(
            &shell,
            &MissingExecutor,
            "access.open.v1",
            json!({"conduit":name}),
        );
    }
    let runner = Runner::new(&shell, env!("CARGO_BIN_EXE_conduit").into()).unwrap();
    let observer = Arc::new(LoginV2Observer {
        inner: runner.executor(),
        calls: std::sync::Mutex::new(Vec::new()),
    });
    let completion: Arc<dyn conduit_shell::Executor> = observer.clone();
    runner.set_completion_executor(Arc::downgrade(&completion));
    for (tool, kind, name) in [
        ("management.set-up.v1", "Pool", "logins"),
        ("management.set-up.v1", "Fleet", "operators"),
        ("root-logins.set-up.v1", "Resource", "login"),
        ("operators.set-up.v1", "Agent", "worker"),
    ] {
        let reply = login_v2_invoke(
            &shell,
            observer.as_ref(),
            tool,
            json!({"instance":{"kind":kind,"name":name}}),
        );
        assert_ne!(
            reply["_meta"]["io.github.shrav-k.conduit/outcome"], "failed",
            "{reply}"
        );
    }
    let home = store
        .join("instances")
        .join(id(&shell, "login"))
        .join("codex-home");
    fs::create_dir_all(&home).unwrap();
    fs::write(home.join("auth.json"), []).unwrap();
    let answer = json!({"ordinaryUsageAllowed":true,"rateLimitsByLimitId":{"codex":{
        "primary":{"windowDurationMins":10080,"usedPercent":0,"resetsAt":null},"secondary":null,
        "credits":{"hasCredits":false,"unlimited":false},"spendControlReached":false}}});
    for work in fs::read_dir(store.join("work")).unwrap() {
        fs::write(
            work.unwrap().path().join("usage-limits.json"),
            json!({"answer":answer}).to_string(),
        )
        .unwrap();
    }
    let reply = login_v2_invoke(&shell, observer.as_ref(), "worker.turn.v1", json!({}));
    let invocation = reply["_meta"]["io.github.shrav-k.conduit/invocation"].clone();
    login_v2_until(|| {
        shell
            .state()
            .unwrap()
            .records
            .iter()
            .any(|r| r["type"] == "invocation-ended" && r["data"]["invocation"] == invocation)
    });
    let inspected = login_v2_invoke(
        &shell,
        observer.as_ref(),
        "root-logins.inspect.v1",
        json!({"object":{"kind":"Resource","name":"login"}}),
    );
    let status = &inspected["structuredContent"]["status"];
    assert_eq!(status["admission"]["state"], "current", "{inspected}");
    assert_eq!(
        status["admission"]["report"]["reason"], "within-levers",
        "{inspected}"
    );
    assert_eq!(
        status["limits"]["windows"][0]["id"], "codex/codex/10080m",
        "{inspected}"
    );
    let calls = observer.calls.lock().unwrap();
    let asks: Vec<_> = calls
        .iter()
        .filter(|c| c["params"]["name"] == "admission")
        .collect();
    assert_eq!(asks.len(), 1);
    assert_eq!(asks[0]["method"], "tools/call");
    assert!(!asks[0]["params"]["_meta"].as_object().is_some_and(|m| {
        m.keys()
            .any(|key| key.starts_with("io.github.shrav-k.conduit/"))
    }));
    assert!(calls.iter().all(|c| c["method"] != "server/discover"));
    assert!(
        calls
            .iter()
            .any(|c| c["params"]["name"] == "list_directory")
    );
    let state = shell.state().unwrap();
    let ask = state
        .invocations
        .iter()
        .find(|v| v["operation"] == "github.com/shrav-k/conduit/core#admission-hook.v1")
        .unwrap();
    assert_eq!(ask["plain"], true);
    assert!(ask.get("discovery").is_none());
    assert!(state.records.iter().any(|r| r["type"] == "invocation-ended"
        && r["data"]["invocation"] == invocation
        && r["data"]["outcome"] == "succeeded"));
}

#[test]
fn claude_account_home_registers_through_the_engine() {
    let repository = repo();
    let spec = conduit_loader::Specification::read(&repository.join("spec")).unwrap();
    let parent = tempfile::tempdir().unwrap();
    let shell = Shell::open(
        &parent.path().join("store"),
        boundary::context(&repository).unwrap(),
        Config::default(),
    )
    .unwrap();
    shell.submit(
        json!({"kind": "first-start", "machine": conduit_shell::local_machine(BTreeMap::new()).unwrap()}),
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
                        "type": format!("{address}#account-home.v1"),
                        "owner": "logins", "config": {"account": "account-a"}
                    }
                },
                "agents": {
                    "agent-a": {"type": format!("{address}#claude-code.v3"), "config": {"login": "login"}},
                    "agent-b": {"type": format!("{address}#claude-code.v3"), "config": {"login": "login"}}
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
        assert_eq!(
            agent["config"]["login"],
            json!({"id": login, "kind": "Resource"})
        );
    }
}

#[test]
fn codex_v4_registers_through_the_engine() {
    let repository = repo();
    let spec = conduit_loader::Specification::read(&repository.join("spec")).unwrap();
    let parent = tempfile::tempdir().unwrap();
    let shell = Shell::open(
        &parent.path().join("store"),
        boundary::context(&repository).unwrap(),
        Config::default(),
    )
    .unwrap();
    shell.submit(
        json!({"kind": "first-start", "machine": conduit_shell::local_machine(BTreeMap::new()).unwrap()}),
        &MissingExecutor,
    )
    .unwrap();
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
                        "type": format!("{address}#codex-login.v1"),
                        "owner": "logins", "config": {"account": "account-a"}
                    }
                },
                "agents": {
                    "agent-a": {"type": format!("{address}#codex.v4"), "config": {"login": "login", "instructions": "Report the result.", "outputSchema": "{\"type\":\"object\"}"}},
                    "agent-b": {"type": format!("{address}#codex.v4"), "config": {"login": "login"}}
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
        assert_eq!(
            agent["config"]["login"],
            json!({"id": login, "kind": "Resource"})
        );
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
fn claude_code_v4_registers_through_the_engine() {
    let repository = repo();
    let spec = conduit_loader::Specification::read(&repository.join("spec")).unwrap();
    let parent = tempfile::tempdir().unwrap();
    let shell = Shell::open(
        &parent.path().join("store"),
        boundary::context(&repository).unwrap(),
        Config::default(),
    )
    .unwrap();
    shell.submit(
        json!({"kind": "first-start", "machine": conduit_shell::local_machine(BTreeMap::new()).unwrap()}),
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
                        "type": format!("{address}#account-home.v1"),
                        "owner": "logins", "config": {"account": "account-a"}
                    }
                },
                "agents": {
                    "agent-a": {"type": format!("{address}#claude-code.v4"), "config": {"login": "login", "instructions": "Report the result.", "outputSchema": "{\"type\":\"object\"}"}},
                    "agent-b": {"type": format!("{address}#claude-code.v4"), "config": {"login": "login"}}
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
        assert_eq!(
            agent["config"]["login"],
            json!({"id": login, "kind": "Resource"})
        );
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
fn claude_code_v5_registers_through_the_engine() {
    let repository = repo();
    let spec = conduit_loader::Specification::read(&repository.join("spec")).unwrap();
    let parent = tempfile::tempdir().unwrap();
    let shell = Shell::open(
        &parent.path().join("store"),
        boundary::context(&repository).unwrap(),
        Config::default(),
    )
    .unwrap();
    shell.submit(
        json!({"kind": "first-start", "machine": conduit_shell::local_machine(BTreeMap::new()).unwrap()}),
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
                        "type": format!("{address}#account-home.v1"),
                        "owner": "logins", "config": {"account": "account-a"}
                    }
                },
                "agents": {
                    "agent-a": {"type": format!("{address}#claude-code.v5"), "config": {"login": "login"}},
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
fn claude_account_home_v2_registers_through_the_engine() {
    for scenario in ["valid", "pair", "agent"] {
        let repository = repo();
        let spec = conduit_loader::Specification::read(&repository.join("spec")).unwrap();
        let parent = tempfile::tempdir().unwrap();
        let shell = Shell::open(
            &parent.path().join("store"),
            boundary::context(&repository).unwrap(),
            Config::default(),
        )
        .unwrap();
        shell.submit(
        json!({"kind": "first-start", "machine": conduit_shell::local_machine(BTreeMap::new()).unwrap()}),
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
            levers["whenUnknown"] = json!("admit");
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
                            "type": format!("{address}#account-home.v2"),
                            "owner": "logins", "config": {"account": "", "admission": levers}
                        }
                    },
                    "agents": if scenario == "agent" {json!({
                        "agent": {"type": format!("{address}#claude-code.v5"), "config": {"login": "login"}}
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
            let rule = "CTR-015";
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
