mod wait_support;
use serde_json::Value;
use std::path::Path;
use std::process::{Command, Output};

#[test]
fn plan_and_apply_are_unknown_commands() {
    for args in [
        vec!["plan"],
        vec!["apply"],
        vec!["plan", "./project"],
        vec!["apply", "--replace", "shared"],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_conduit"))
            .args(&args)
            .output()
            .unwrap();
        assert!(!output.status.success());
        let error = String::from_utf8(output.stderr).unwrap();
        assert!(error.contains(&format!("unknown command {:?}", args[0])));
        assert!(error.contains("run conduit --help for commands"));
        assert!(!error.contains("unknown argument"));
    }
    let output = Command::new(env!("CARGO_BIN_EXE_conduit"))
        .args(["plan", "--help"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(
        String::from_utf8(output.stderr)
            .unwrap()
            .contains("help for unknown command \"plan\"")
    );
    let output = Command::new(env!("CARGO_BIN_EXE_conduit"))
        .arg("--help")
        .output()
        .unwrap();
    assert!(output.status.success());
    let help = String::from_utf8(output.stdout).unwrap();
    assert!(!help.contains("conduit plan"));
    assert!(!help.contains("conduit apply"));
}

fn command(store: &Path, verb: &str, extra: &[&str]) -> Output {
    let output = Command::new(env!("CARGO_BIN_EXE_conduit"))
        .arg(verb)
        .arg("--store")
        .arg(store)
        .args(extra)
        .output()
        .unwrap();
    if verb == "inspect" {
        let rows: Vec<Value> = String::from_utf8_lossy(&output.stdout)
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert!(!rows.is_empty());
        assert_eq!(
            output.status.success(),
            rows.iter()
                .all(|r| conduitd::author::succeeded(&r["result"]))
        );
        return output;
    }
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

#[test]
fn init_inspect_and_export() {
    let parent = tempfile::tempdir().unwrap();
    let store = parent.path().join("store");
    let first = command(&store, "init", &[]);
    assert_eq!(
        serde_json::from_slice::<Value>(&first.stdout).unwrap()["started"],
        true
    );
    let state: Value =
        serde_json::from_slice(&std::fs::read(store.join("state.json")).unwrap()).unwrap();
    let ids: Vec<_> = state["state"]["objects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["id"].clone())
        .collect();
    let repeated = command(&store, "init", &[]);
    assert_eq!(
        serde_json::from_slice::<Value>(&repeated.stdout).unwrap()["started"],
        false
    );
    let inspection = command(&store, "inspect", &[]);
    let inspection: String = String::from_utf8(inspection.stdout).unwrap();
    let lines: Vec<Value> = inspection
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert!(
        lines
            .iter()
            .any(|v| v["object"]["name"] == "root" && v["result"]["isError"] == false)
    );
    let records = command(&store, "records", &[]);
    let exported: Vec<Value> = String::from_utf8(records.stdout)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let after: Value =
        serde_json::from_slice(&std::fs::read(store.join("state.json")).unwrap()).unwrap();
    assert_eq!(
        exported,
        after["state"]["records"].as_array().unwrap().clone()
    );
    assert_eq!(
        ids,
        after["state"]["objects"].as_array().unwrap()[..8]
            .iter()
            .map(|v| v["id"].clone())
            .collect::<Vec<_>>()
    );
}

#[test]
fn real_npm_register_completes_setup_and_ends_runs_on_exit() {
    if std::env::var_os("CONDUIT_TEST_NPM").is_none() {
        return;
    }
    let parent = tempfile::tempdir().unwrap();
    let store = parent.path().join("store");
    command(&store, "init", &[]);
    let source =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../conformance/fixtures/s1/project");
    let project = parent.path().join("project");
    std::fs::create_dir(&project).unwrap();
    for name in ["shared", "history"] {
        std::fs::create_dir(parent.path().join(name)).unwrap();
    }
    for entry in std::fs::read_dir(source).unwrap() {
        let entry = entry.unwrap();
        let text = std::fs::read_to_string(entry.path())
            .unwrap()
            .replace(
                "/tmp/conduit-s1/shared",
                parent.path().join("shared").to_str().unwrap(),
            )
            .replace(
                "/tmp/conduit-s1/history",
                parent.path().join("history").to_str().unwrap(),
            );
        std::fs::write(project.join(entry.file_name()), text).unwrap();
    }
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let archives: Vec<_> = ["filesystem", "history", "agents"]
        .iter()
        .map(|name| {
            let path = repo.join(format!("conformance/fixtures/s1/archives/{name}.tar.gz"));
            format!(
                "{}#{}",
                path.display(),
                conduit_controller::packages::bytes_digest(&std::fs::read(&path).unwrap())
            )
        })
        .collect();
    let mut extra = vec![project.to_str().unwrap()];
    for archive in &archives {
        extra.extend(["--package", archive]);
    }
    let registration = command(&store, "register", &extra);
    assert!(
        registration.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&registration.stderr)
    );
    let inspected = command(&store, "inspect", &[]);
    let rows: Vec<Value> = String::from_utf8(inspected.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    for name in ["shared", "history"] {
        let row = rows.iter().find(|r| r["object"]["name"] == name).unwrap();
        let current = &row["result"]["structuredContent"]["status"]["conditions"];
        let running = current
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["type"] == "Running")
            .unwrap();
        assert_eq!(running["reason"], "RunStopped");
        assert_eq!(running["status"], "False");
        let past = row["pastConditions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["condition"]["reason"] == "RunRunning")
            .unwrap();
        assert_eq!(past["endedAt"], running["lastTransitionTime"]);
        assert!(past["endedAt"].is_string());
    }
    let state: Value =
        serde_json::from_slice(&std::fs::read(store.join("state.json")).unwrap()).unwrap();
    for name in ["workspace", "shared", "history", "agent-a", "agent-b"] {
        assert!(
            state["state"]["objects"]
                .as_array()
                .unwrap()
                .iter()
                .any(|o| o["name"] == name && o["state"] == "ready")
        );
    }
    assert!(
        state["state"]["invocations"]
            .as_array()
            .unwrap()
            .iter()
            .all(|v| v["state"] != "in-progress")
    );
    assert!(
        !String::from_utf8(registration.stdout)
            .unwrap()
            .contains("\"pending\"")
    );
}

#[test]
fn https_serve_options_fail_before_writing_address_or_roots() {
    let parent = tempfile::tempdir().unwrap();
    let store = parent.path().join("store");
    command(&store, "init", &[]);
    let root = parent.path().join("roots.pem");
    let root_arg = root.to_str().unwrap();
    let cases = [
        (
            vec!["--https-url", "https://controller.example/mcp"],
            "--https-listen",
        ),
        (vec!["--https-listen", "127.0.0.1:3443"], "--https-url"),
        (
            vec![
                "--https-url",
                "https://controller.example/mcp",
                "--https-listen",
                "192.0.2.1:3443",
            ],
            "127.0.0.1 or ::1",
        ),
        (
            vec![
                "--https-url",
                "https://controller.example/mcp",
                "--https-listen",
                "localhost:3443",
            ],
            "--https-listen",
        ),
        (
            vec![
                "--https-url",
                "https://controller.example/mcp",
                "--https-listen",
                "127.0.0.1:0",
            ],
            "nonzero port",
        ),
        (
            vec![
                "--https-url",
                "https://controller.example/mcp",
                "--https-listen",
                "127.0.0.1:3000",
            ],
            "first listener",
        ),
        (
            vec![
                "--https-url",
                "https://controller.example/mcp",
                "--https-listen",
                "[::ffff:127.0.0.1]:3443",
            ],
            "127.0.0.1 or ::1",
        ),
    ];
    for (args, expected) in cases {
        let output = Command::new(env!("CARGO_BIN_EXE_conduit"))
            .env("CONDUIT_CONFIG_DIR", parent.path().join("config"))
            .arg("serve")
            .arg("--store")
            .arg(&store)
            .args(args)
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(expected),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(!store.join("controller-https-url.json").exists());
        assert!(!store.join("controller-https-roots.pem").exists());
    }
    for (content, expected) in [
        (
            "-----BEGIN PRIVATE KEY-----\nAQID\n-----END PRIVATE KEY-----\n",
            "PRIVATE KEY",
        ),
        ("", "at least one"),
        ("stray text", "only CERTIFICATE"),
    ] {
        std::fs::write(&root, content).unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_conduit"))
            .env("CONDUIT_CONFIG_DIR", parent.path().join("config"))
            .arg("serve")
            .arg("--store")
            .arg(&store)
            .args([
                "--https-url",
                "https://controller.example/mcp",
                "--https-listen",
                "127.0.0.1:3443",
                "--https-roots",
                root_arg,
            ])
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains(expected));
        assert!(!store.join("controller-https-url.json").exists());
        assert!(!store.join("controller-https-roots.pem").exists());
    }
    std::fs::write(
        &root,
        "-----BEGIN CERTIFICATE-----\nAQID\n-----END CERTIFICATE-----\n",
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_conduit"))
        .env("CONDUIT_CONFIG_DIR", parent.path().join("config"))
        .arg("serve")
        .arg("--store")
        .arg(&store)
        .args(["--https-roots", root_arg])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("--https-url"));
    for (option, value) in [
        ("--https-url", "https://controller.example/mcp"),
        ("--https-listen", "127.0.0.1:3443"),
        ("--https-roots", root_arg),
    ] {
        for verb in ["init", "register", "tools"] {
            let output = Command::new(env!("CARGO_BIN_EXE_conduit"))
                .arg(verb)
                .arg("--store")
                .arg(&store)
                .args([option, value])
                .output()
                .unwrap();
            assert!(!output.status.success());
            assert!(String::from_utf8_lossy(&output.stderr).contains("unknown argument"));
            assert!(!store.join("controller-https-url.json").exists());
            assert!(!store.join("controller-https-roots.pem").exists());
        }
    }
    // DL13: a persisted audience still requires an explicit listener on every serve.
    let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let config = conduitd::Config {
        controller_https_url: Some("https://controller.example/mcp".into()),
        ..conduitd::Config::for_store(&store).unwrap()
    };
    drop(
        conduitd::Shell::open(
            &store,
            conduitd::boundary::context(&repository).unwrap(),
            config,
        )
        .unwrap(),
    );
    let output = Command::new(env!("CARGO_BIN_EXE_conduit"))
        .env("CONDUIT_CONFIG_DIR", parent.path().join("config"))
        .arg("serve")
        .arg("--store")
        .arg(&store)
        .output()
        .unwrap();
    assert!(!output.status.success());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(error.contains("--https-listen") && error.contains("https://controller.example/mcp"));
    assert!(!store.join("controller-https-roots.pem").exists());
}

#[test]
fn https_refuses_loopback_dns_names_before_writing_address_or_roots() {
    let primary = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let secondary = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let primary_url = format!("http://{}/mcp", primary.local_addr().unwrap());
    let secondary_addr = secondary.local_addr().unwrap().to_string();
    for host in ["localhost.", "sub.localhost", "sub.localhost."] {
        let parent = tempfile::tempdir().unwrap();
        let store = parent.path().join("store");
        command(&store, "init", &["--url", &primary_url]);
        let roots = parent.path().join("roots.pem");
        std::fs::write(
            &roots,
            "-----BEGIN CERTIFICATE-----\nAQID\n-----END CERTIFICATE-----\n",
        )
        .unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_conduit"))
            .env("CONDUIT_CONFIG_DIR", parent.path().join("config"))
            .arg("serve")
            .arg("--store")
            .arg(&store)
            .args([
                "--https-url",
                &format!("https://{host}/mcp"),
                "--https-listen",
                &secondary_addr,
                "--https-roots",
            ])
            .arg(&roots)
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(
            !store.join("controller-https-url.json").exists(),
            "persisted an HTTPS address for {host}"
        );
        assert!(
            !store.join("controller-https-roots.pem").exists(),
            "persisted HTTPS roots for {host}"
        );
        assert!(String::from_utf8_lossy(&output.stderr).contains("must not name localhost"));
    }
}

#[test]
fn serve_management_commands_and_fixed_audience() {
    let parent = tempfile::tempdir().unwrap();
    let store = parent.path().join("store");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let url = format!("http://127.0.0.1:{port}/mcp");
    command(&store, "init", &["--url", &url]);
    let different = Command::new(env!("CARGO_BIN_EXE_conduit"))
        .env("CONDUIT_CONFIG_DIR", parent.path().join("config"))
        .args([
            "serve",
            "--store",
            store.to_str().unwrap(),
            "--url",
            "http://127.0.0.1:1/mcp",
        ])
        .output()
        .unwrap();
    assert!(!different.status.success());
    assert!(String::from_utf8_lossy(&different.stderr).contains("fixed token audience"));
    struct Server(std::process::Child);
    impl Drop for Server {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let mut server = Server(
        Command::new(env!("CARGO_BIN_EXE_conduit"))
            .env("CONDUIT_CONFIG_DIR", parent.path().join("config"))
            .arg("serve")
            .arg("--store")
            .arg(&store)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap(),
    );
    wait_support::until(
        "server port",
        wait_support::HANG,
        std::time::Duration::from_millis(20),
        || {
            if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
                return true;
            }
            assert!(server.0.try_wait().unwrap().is_none(), "server exited");
            false
        },
    );
    let tools = command(&store, "tools", &[]);
    let tools: Value = serde_json::from_slice(&tools.stdout).unwrap();
    assert_eq!(tools["cacheScope"], "private");
    assert!(
        tools["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["name"] == "access.close.v1")
    );
    let result = command(
        &store,
        "call",
        &[
            "management.inspect.v1",
            r#"{"object":{"kind":"Interface","name":"root"}}"#,
        ],
    );
    let result: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(result["isError"], false);
    // Several separate author processes initialize and send requests concurrently.
    // Serial repeats also cover the intermittent sequential failure in the run.
    for _ in 0..2 {
        std::thread::scope(|scope| {
            let threads: Vec<_> = (0..8)
                .map(|i| {
                    let store = &store;
                    scope.spawn(move || {
                        if i % 2 == 0 {
                            command(store, "tools", &[]);
                        } else {
                            command(
                                store,
                                "call",
                                &[
                                    "management.inspect.v1",
                                    r#"{"object":{"kind":"Interface","name":"root"}}"#,
                                ],
                            );
                        }
                    })
                })
                .collect();
            for thread in threads {
                thread.join().unwrap();
            }
        });
    }
    let failed = Command::new(env!("CARGO_BIN_EXE_conduit"))
        .args(["call", "--store"])
        .arg(&store)
        .args([
            "management.inspect.v1",
            r#"{"object":{"kind":"Resource","name":"absent"}}"#,
        ])
        .output()
        .unwrap();
    assert!(!failed.status.success());
    assert!(serde_json::from_slice::<Value>(&failed.stdout).is_ok());
    let tools_by_kind = command(&store, "tools", &["--as", "Interface/root"]);
    assert_eq!(
        serde_json::from_slice::<Value>(&tools_by_kind.stdout).unwrap()["tools"],
        tools["tools"]
    );
    let absent = Command::new(env!("CARGO_BIN_EXE_conduit"))
        .args(["tools", "--store"])
        .arg(&store)
        .args(["--as", "Agent/absent"])
        .output()
        .unwrap();
    assert!(!absent.status.success());
    assert!(String::from_utf8_lossy(&absent.stderr).contains("does not exist"));

    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let context = conduitd::boundary::context(&repo).unwrap();
    let api = conduit_loader::Specification::read(&repo.join("spec"))
        .unwrap()
        .names()
        .api_version
        .clone();
    let core = context.core_package;
    let project = parent.path().join("partial");
    std::fs::create_dir(&project).unwrap();
    std::fs::write(
        project.join("conduit.json"),
        serde_json::json!({"apiVersion":api,"address":"example.org/test/partial"}).to_string(),
    )
    .unwrap();
    let docs = serde_json::json!([
        {"apiVersion":api,"kind":"Type","metadata":{"name":"empty.v1"},"spec":{"family":"Resource","schema":{"type":"object"},"offers":[],"requires":[]}},
        {"apiVersion":api,"kind":"Pool","metadata":{"name":"team-template"},"spec":{"type":format!("{core}#pool.v1")}},
        {"apiVersion":api,"kind":"Pool","metadata":{"name":"team"},"from":"team-template"},
        {"apiVersion":api,"kind":"Conduit","metadata":{"name":"team-inspection"},"spec":{"capability":format!("{core}#pool-management.v1"),"operations":[format!("{core}#inspect.v1")]}},
        {"apiVersion":api,"kind":"Conduit","metadata":{"name":"root-team-inspection"},"from":"team-inspection","consumer":{"kind":"Interface","name":"root"},"target":{"kind":"Pool","name":"team"}},
        {"apiVersion":api,"kind":"Resource","metadata":{"name":"empty-template"},"spec":{"type":"#empty.v1"}},
        {"apiVersion":api,"kind":"Resource","metadata":{"name":"empty"},"from":"empty-template","owner":"team"}
    ]);
    std::fs::write(project.join("documents.json"), docs.to_string()).unwrap();
    let partial = Command::new(env!("CARGO_BIN_EXE_conduit"))
        .args(["submit", "--store"])
        .arg(&store)
        .arg(&project)
        .output()
        .unwrap();
    // FLEET-005 supplies root's setup authority even though the authored path only inspects.
    assert!(partial.status.success());
    let rows: Vec<Value> = String::from_utf8(partial.stdout)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let steps: Vec<_> = rows.iter().filter(|r| r.get("step").is_some()).collect();
    assert_eq!(
        steps.len(),
        4,
        "{rows:?}: {}",
        String::from_utf8_lossy(&partial.stderr)
    );
    assert_eq!(steps[0]["step"], "registration");
    assert_eq!(steps[0]["outcome"], "succeeded");
    assert_eq!(steps[1]["step"], "open Conduit/root-team-inspection");
    assert_eq!(steps[1]["outcome"], "succeeded");
    assert_eq!(steps[2]["step"], "setup Pool/team");
    assert_eq!(steps[2]["outcome"], "succeeded");
    assert_eq!(steps[3]["step"], "setup Resource/empty");
    assert_eq!(steps[3]["outcome"], "succeeded");
    let first_step = rows.iter().position(|r| r.get("step").is_some()).unwrap();
    assert!(rows[first_step..].iter().all(|r| r.get("step").is_some()));
    let no_run_client = Command::new(env!("CARGO_BIN_EXE_conduit"))
        .args(["tools", "--store"])
        .arg(&store)
        .args(["--as", "Resource/empty"])
        .output()
        .unwrap();
    assert!(!no_run_client.status.success());
    assert!(String::from_utf8_lossy(&no_run_client.stderr).contains("object exists"));
    let permission = std::fs::metadata(store.join("client-tokens")).unwrap();
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(permission.permissions().mode() & 0o777, 0o700);
    for file in std::fs::read_dir(store.join("client-tokens")).unwrap() {
        assert_eq!(
            file.unwrap().metadata().unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    let pid = server.0.id().to_string();
    let signal = Command::new("kill").args(["-TERM", &pid]).status().unwrap();
    assert!(signal.success());
    assert!(wait_support::child("server exit", wait_support::HANG, &mut server.0).success());
    let records = command(&store, "records", &[]);
    assert!(
        String::from_utf8(records.stdout)
            .unwrap()
            .contains("request-ended")
    );
}

#[test]
fn help_describes_every_command_without_store_access() {
    let verbs = [
        "init",
        "register",
        "submit",
        "replace",
        "install",
        "retire",
        "unregister",
        "inspect",
        "pending",
        "answer",
        "sign-in",
        "value",
        "records",
        "serve",
        "tools",
        "call",
    ];
    let all = Command::new(env!("CARGO_BIN_EXE_conduit"))
        .arg("--help")
        .output()
        .unwrap();
    assert!(all.status.success());
    for verb in verbs {
        assert!(String::from_utf8_lossy(&all.stdout).contains(&format!("conduit {verb}")));
        let help = Command::new(env!("CARGO_BIN_EXE_conduit"))
            .args([verb, "--help"])
            .output()
            .unwrap();
        assert!(help.status.success());
        assert!(String::from_utf8_lossy(&help.stdout).contains("Example:"));
    }
}

#[test]
fn version_names_the_crate_version_and_the_commit() {
    let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let commit = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(repository)
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .unwrap_or_else(|| "unknown".into());
    let output = Command::new(env!("CARGO_BIN_EXE_conduit"))
        .arg("--version")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stderr.is_empty());
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        format!(
            "conduit {} (commit {})\n",
            env!("CARGO_PKG_VERSION"),
            commit.trim()
        )
    );
}

fn stamp_command(command: &mut Command) -> String {
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "{command:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().into()
}

fn stamp_git(repository: &Path, args: &[&str]) -> String {
    stamp_command(Command::new("git").current_dir(repository).args(args))
}

fn stamp_fixture(repository: &Path) -> (String, String) {
    use std::fs::{create_dir, write};

    write(
        repository.join("Cargo.toml"),
        "[package]\nname = \"stamp-probe\"\nversion = \"0.0.0\"\nedition = \"2024\"\n",
    )
    .unwrap();
    write(repository.join("build.rs"), include_str!("../build.rs")).unwrap();
    create_dir(repository.join("src")).unwrap();
    write(
        repository.join("src/main.rs"),
        "fn main() { println!(\"{}\", env!(\"CLI_GIT_COMMIT\")); }\n",
    )
    .unwrap();

    // Write two commit objects while leaving HEAD and the branches untouched.
    write(repository.join("object"), "").unwrap();
    let tree = stamp_git(repository, &["hash-object", "-w", "-t", "tree", "object"]);
    let commit = |message| {
        let identity = "Stamp Probe <probe@example.invalid> 1000000000 +0000";
        write(
            repository.join("object"),
            format!("tree {tree}\nauthor {identity}\ncommitter {identity}\n\n{message}\n"),
        )
        .unwrap();
        stamp_git(repository, &["hash-object", "-w", "-t", "commit", "object"])
    };
    let commits = (commit("first"), commit("second"));
    std::fs::remove_file(repository.join("object")).unwrap();
    commits
}

fn build_stamp(repository: &Path) -> String {
    stamp_command(Command::new(env!("CARGO")).current_dir(repository).args([
        "build",
        "--offline",
        "--target-dir",
        "target",
    ]));
    stamp_command(&mut Command::new(
        repository
            .join("target/debug/stamp-probe")
            .with_extension(std::env::consts::EXE_EXTENSION),
    ))
}

#[test]
fn version_refreshes_when_an_intermediate_symbolic_ref_changes() {
    let parent = tempfile::tempdir().unwrap();
    let repository = parent.path().join("repository");
    stamp_command(Command::new("git").current_dir(parent.path()).args([
        "init",
        "--quiet",
        "--template=",
        "--object-format=sha1",
        "--initial-branch=entry",
        "--separate-git-dir=git",
        "repository",
    ]));
    let (first, second) = stamp_fixture(&repository);
    stamp_git(&repository, &["update-ref", "refs/heads/first", &first]);
    stamp_git(&repository, &["update-ref", "refs/heads/second", &second]);
    stamp_git(
        &repository,
        &["symbolic-ref", "refs/heads/entry", "refs/heads/bridge"],
    );
    stamp_git(
        &repository,
        &["symbolic-ref", "refs/heads/bridge", "refs/heads/first"],
    );
    assert_eq!(build_stamp(&repository), first);

    stamp_git(
        &repository,
        &["symbolic-ref", "refs/heads/bridge", "refs/heads/second"],
    );
    assert_eq!(stamp_git(&repository, &["rev-parse", "HEAD"]), second);
    assert_eq!(build_stamp(&repository), second);
}

#[test]
fn version_refreshes_when_a_reftable_branch_moves() {
    let repository = tempfile::tempdir().unwrap();
    let repository = repository.path();
    let init = Command::new("git")
        .current_dir(repository)
        .args([
            "init",
            "--quiet",
            "--template=",
            "--object-format=sha1",
            "--initial-branch=entry",
            "--ref-format=reftable",
        ])
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&init.stderr);
    if !init.status.success() && stderr.contains("unknown option") && stderr.contains("ref-format")
    {
        return;
    }
    assert!(init.status.success(), "{stderr}");
    assert_eq!(
        stamp_git(repository, &["rev-parse", "--show-ref-format"]),
        "reftable"
    );
    let (first, second) = stamp_fixture(repository);
    stamp_git(repository, &["update-ref", "refs/heads/entry", &first]);
    assert_eq!(build_stamp(repository), first);

    stamp_git(repository, &["update-ref", "refs/heads/entry", &second]);
    assert_eq!(stamp_git(repository, &["rev-parse", "HEAD"]), second);
    assert_eq!(build_stamp(repository), second);
}

#[test]
fn registration_does_not_install_s1_packages() {
    let parent = tempfile::tempdir().unwrap();
    let store = parent.path().join("store");
    command(&store, "init", &[]);
    let project =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../conformance/fixtures/s1/project");
    let output = Command::new(env!("CARGO_BIN_EXE_conduit"))
        .args(["register", "--store"])
        .arg(&store)
        .arg(project)
        .output()
        .unwrap();
    assert!(!output.status.success());
    let state: Value =
        serde_json::from_slice(&std::fs::read(store.join("state.json")).unwrap()).unwrap();
    for key in ["installed_packages", "preinstalled_snapshots"] {
        assert!(
            state["state"]
                .get(key)
                .is_none_or(|v| v.as_array().unwrap().is_empty())
        );
    }
}

#[test]
fn root_defaults_allow_startup_setup_and_inspection_while_serving() {
    use serde_json::json;
    use std::fs;
    let parent = tempfile::tempdir().unwrap();
    let store = parent.path().join("store");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    command(
        &store,
        "init",
        &["--url", &format!("http://127.0.0.1:{port}/mcp")],
    );
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let api = conduit_loader::Specification::read(&repo.join("spec"))
        .unwrap()
        .names()
        .api_version
        .clone();
    let core = conduitd::boundary::context(&repo).unwrap().core_package;
    let project = parent.path().join("project");
    fs::create_dir(&project).unwrap();
    fs::write(
        project.join("conduit.json"),
        json!({"apiVersion":api,"address":"example.org/test/repair"}).to_string(),
    )
    .unwrap();
    let docs = [
        json!({"apiVersion":api,"kind":"Type","metadata":{"name":"empty.v1"},"spec":{"family":"Resource","schema":{"type":"object"},"offers":[],"requires":[]}}),
        json!({"apiVersion":api,"kind":"Pool","metadata":{"name":"test-pool"},"spec":{"type":format!("{core}#pool.v1")}}),
        json!({"apiVersion":api,"kind":"Pool","metadata":{"name":"workspace"},"from":"test-pool"}),
        json!({"apiVersion":api,"kind":"Resource","metadata":{"name":"empty-resource"},"spec":{"type":"#empty.v1","config":{}}}),
        json!({"apiVersion":api,"kind":"Resource","metadata":{"name":"repair-me"},"from":"empty-resource","owner":"workspace"}),
    ];
    for (i, doc) in docs.iter().enumerate() {
        fs::write(project.join(format!("{i}.json")), doc.to_string()).unwrap();
    }
    let registration = Command::new(env!("CARGO_BIN_EXE_conduit"))
        .arg("register")
        .arg("--store")
        .arg(&store)
        .arg(&project)
        .output()
        .unwrap();
    // FLEET-005: root needs no authored Pool Conduit to set up or inspect its Resource.
    assert!(registration.status.success());
    struct Server(std::process::Child);
    impl Drop for Server {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let stderr = parent.path().join("serve.stderr");
    let mut server = Server(
        Command::new(env!("CARGO_BIN_EXE_conduit"))
            .env("CONDUIT_CONFIG_DIR", parent.path().join("config"))
            .arg("serve")
            .arg("--store")
            .arg(&store)
            .stdout(std::process::Stdio::null())
            .stderr(fs::File::create(&stderr).unwrap())
            .spawn()
            .unwrap(),
    );
    wait_support::until(
        "server port",
        wait_support::HANG,
        std::time::Duration::from_millis(10),
        || {
            if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
                return true;
            }
            assert!(
                server.0.try_wait().unwrap().is_none(),
                "{}",
                fs::read_to_string(&stderr).unwrap()
            );
            false
        },
    );
    let before: Value =
        serde_json::from_slice(&fs::read(store.join("state.json")).unwrap()).unwrap();
    assert!(
        before["state"]["records"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["type"] == "request-ended"
                && r["data"]["operation"] == format!("{core}#set-up.v1")
                && r["data"]["outcome"] == "succeeded")
    );
    let default_name = before["state"]["objects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["kind"] == "Conduit" && o["provenance"]["cause"] == "default")
        .unwrap()["name"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(default_name.starts_with("root-pool-"));
    let read_lines = |output: Output| -> Vec<Value> {
        String::from_utf8(output.stdout)
            .unwrap()
            .lines()
            .map(|s| serde_json::from_str(s).unwrap())
            .collect()
    };
    let inspected = read_lines(command(&store, "inspect", &[]));
    let resource = inspected
        .iter()
        .find(|r| r["object"]["name"] == "repair-me")
        .unwrap();
    assert_eq!(resource["result"]["isError"], false);
    assert_eq!(
        resource["result"]["structuredContent"]["status"]["state"],
        "ready"
    );
    // Registration through call leaves this standalone Conduit registered, not open.
    let closed = json!({"documents":[{"apiVersion":api,"kind":"Conduit","metadata":{"name":"closed-route"},"from":format!("{core}#root-pool"),"consumer":{"kind":"Interface","name":"root"},"target":{"kind":"Pool","name":"workspace"}}]});
    let registered = command(
        &store,
        "call",
        &["management.register.v1", &closed.to_string()],
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&registered.stdout).unwrap()["isError"],
        false
    );
    let assert_inspection = |rows: &[Value]| {
        let resource = rows
            .iter()
            .find(|r| r["object"]["name"] == "repair-me")
            .unwrap();
        assert_eq!(
            resource["result"]["structuredContent"]["status"]["state"],
            "ready"
        );
        let root = rows.iter().find(|r| r["object"]["name"] == "root").unwrap();
        let paths = root["consumedConduits"].as_array().unwrap();
        assert_eq!(paths.len(), 5);
        for target in ["management", "access"] {
            assert!(paths.iter().any(|p| {
                p["target"]["name"] == target
                    && p["open"] == true
                    && p["name"]
                        .as_str()
                        .is_some_and(|n| n.starts_with(&format!("root-{target}-")))
            }));
        }
        for (name, open) in [(default_name.as_str(), true), ("closed-route", false)] {
            assert!(
                paths.iter().any(|p| p["name"] == name
                    && p["open"] == open
                    && p["target"]["id"].is_string()),
                "{paths:?}"
            );
        }
    };
    assert_inspection(&read_lines(command(&store, "inspect", &[])));
    let after: Value =
        serde_json::from_slice(&fs::read(store.join("state.json")).unwrap()).unwrap();
    let root_id = &before["state"]["objects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["name"] == "root")
        .unwrap()["id"];
    let inspections: Vec<_> = after["state"]["records"]
        .as_array()
        .unwrap()
        .iter()
        .skip(before["state"]["records"].as_array().unwrap().len())
        .filter(|r| {
            r["type"] == "invocation-dispatched"
                && r["data"]["operation"] == format!("{core}#inspect.v1")
        })
        .collect();
    assert!(!inspections.is_empty());
    assert!(
        inspections
            .iter()
            .all(|r| r["data"]["caller"] == *root_id && r["data"]["consumer"] == *root_id)
    );
    unsafe {
        libc::kill(server.0.id() as i32, libc::SIGTERM);
    }
    assert!(server.0.wait().unwrap().success());
    assert_inspection(&read_lines(command(&store, "inspect", &[])));
}

#[test]
fn init_accepts_and_preserves_the_trust_domain() {
    let temp = tempfile::tempdir().unwrap();
    let store = temp.path().join("controller");
    command(&store, "init", &["--trust-domain", "cli.example"]);
    assert_eq!(
        std::fs::read_to_string(store.join("controller-id")).unwrap(),
        "spiffe://cli.example/conduit/controller"
    );
    let state: Value =
        serde_json::from_slice(&std::fs::read(store.join("state.json")).unwrap()).unwrap();
    assert_eq!(
        state["state"]["objects"][0]["status"]["trustDomain"],
        "cli.example"
    );
    command(&store, "init", &[]);
    let rejected = Command::new(env!("CARGO_BIN_EXE_conduit"))
        .args(["init", "--store"])
        .arg(&store)
        .args(["--trust-domain", "changed.example"])
        .output()
        .unwrap();
    assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("FST-007"));
    let invalid = Command::new(env!("CARGO_BIN_EXE_conduit"))
        .args(["init", "--store"])
        .arg(temp.path().join("invalid"))
        .args(["--trust-domain", "Invalid"])
        .output()
        .unwrap();
    assert!(!invalid.status.success());
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("FST-007"));
}
