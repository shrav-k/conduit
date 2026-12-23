//! Process coverage for the HTTP adapter and its scripted implementations.
mod conduitd_support;
mod wait_support;

use conduitd::{Config, Shell, boundary};
use fs2::FileExt;
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    sync::mpsc,
    time::Duration,
};

struct Server(Child);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn state(store: &Path) -> Value {
    conduitd::store_checks::committed_document(store)
}
fn cli(store: &Path, verb: &str, args: &[&str]) -> Value {
    let output = cli_output(store, verb, args);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let replies: Vec<Value> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .filter(|line| verb != "install" || line.starts_with('{'))
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    for reply in &replies {
        assert_ne!(reply["isError"], true, "{reply}");
    }
    replies.last().unwrap().clone()
}
fn cli_output(store: &Path, verb: &str, args: &[&str]) -> Output {
    conduitd_support::command(store, verb, args)
        .env("CONDUIT_CONFIG_DIR", store.parent().unwrap().join("config"))
        .output()
        .unwrap()
}
fn start_server(store: &Path, port: u16) -> Server {
    let mut server = spawn_server(store, Stdio::piped());
    let ready = server_output_event(server.0.stdout.take().unwrap(), |_| true);
    let line = wait_support::receive("server ready line", wait_support::HANG, &ready)
        .expect("cannot read the server ready line")
        .unwrap_or_else(|| {
            panic!(
                "server exited before printing its ready line: {}",
                fs::read_to_string(store.join("serve.stderr")).unwrap()
            )
        });
    assert_eq!(
        serde_json::from_str::<Value>(&line).unwrap(),
        conduitd_support::ready(store, &format!("http://127.0.0.1:{port}/mcp"))
    );
    server
}

fn server_output_event(
    stream: impl Read + Send + 'static,
    matches: fn(&str) -> bool,
) -> mpsc::Receiver<std::io::Result<Option<String>>> {
    let (send, receive) = mpsc::channel();
    std::thread::spawn(move || {
        let mut stream = BufReader::new(stream);
        let event = stream
            .by_ref()
            .lines()
            .find(|line| line.as_ref().is_err() || line.as_ref().is_ok_and(|line| matches(line)))
            .transpose();
        let _ = send.send(event);
        // Keep the child's output open until it exits.
        let _ = std::io::copy(&mut stream, &mut std::io::sink());
    });
    receive
}

fn spawn_server(store: &Path, stdout: Stdio) -> Server {
    let stderr = fs::File::create(store.join("serve.stderr")).unwrap();
    Server(
        server_command(store)
            .stdout(stdout)
            .stderr(stderr)
            .spawn()
            .unwrap(),
    )
}

fn server_command(store: &Path) -> Command {
    conduitd_support::command(store, "serve", &[])
}
fn terminate_server(server: &mut Server) {
    assert!(
        Command::new("kill")
            .args(["-TERM", &server.0.id().to_string()])
            .status()
            .unwrap()
            .success()
    );
    assert!(wait_support::child("server exit", wait_support::HANG, &mut server.0).success());
}
fn stop_server(server: &mut Server, store: &Path, groups: &[i32]) {
    terminate_server(server);
    for &group in groups {
        wait_support::until(
            "run group exit after serve",
            wait_support::HANG,
            Duration::from_millis(20),
            || unsafe { libc::kill(-group, 0) } != 0,
        );
        assert_eq!(
            std::io::Error::last_os_error().raw_os_error(),
            Some(libc::ESRCH)
        );
    }
    assert!(
        state(store)["invocations"]
            .as_array()
            .unwrap()
            .iter()
            .all(|i| i["state"] != "in-progress")
    );
    let output = Command::new(env!("CARGO_BIN_EXE_fixture-installation"))
        .env("CONDUIT_CONFIG_DIR", store.parent().unwrap().join("config"))
        .args(["inspect", "--store"])
        .arg(store)
        .output()
        .unwrap();
    let mut stopped = 0;
    for line in String::from_utf8(output.stdout).unwrap().lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        let Some(past) = row["pastConditions"].as_array() else {
            continue;
        };
        let Some(ended) = past
            .iter()
            .rev()
            .find(|p| p["condition"]["reason"] == "run-running")
        else {
            continue;
        };
        let current = row["result"]["structuredContent"]["status"]["conditions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["type"] == "running")
            .unwrap();
        assert_eq!(current["reason"], "run-stopped");
        assert_eq!(current["status"], "false");
        assert_eq!(ended["endedAt"], current["lastTransitionTime"]);
        assert!(ended["endedAt"].is_string());
        stopped += 1;
    }
    assert_eq!(stopped, groups.len());
}

#[test]
fn submit_refuses_relative_values_before_sending_registration() {
    let temp = tempfile::tempdir_in(conduitd::store_checks::socket_root()).unwrap();
    let store = temp.path().join("store");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    cli(
        &store,
        "init",
        &["--url", &format!("http://127.0.0.1:{port}/mcp")],
    );
    let mut server = start_server(&store, port);
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let api = conduit_loader::Specification::read(&repo.join("spec"))
        .unwrap()
        .names()
        .api_version
        .clone();
    let core = boundary::context(&repo).unwrap().core_package;
    let project = temp.path().join("project");
    fs::create_dir(&project).unwrap();
    let doc = json!({"apiVersion":api,"kind":"Pool","metadata":{"name":"relative-template"},"spec":{"type":format!("{core}#pool.v1")}});
    let manifest = json!({"apiVersion":api,"address":"example.org/test/relative-submit"});
    let before = state(&store);
    for location in [
        "manifest-fetch",
        "manifest-program",
        "document-fetch",
        "document-program",
    ] {
        let mut manifest = manifest.clone();
        let mut doc = doc.clone();
        match location {
            "manifest-fetch" => {
                manifest["packages"] = json!({"example.org/test/dependency":{"version":"0.1.0","digest":format!("sha256:{}","0".repeat(64)),"fetch":"../dependency.tar.gz"}})
            }
            "manifest-program" => {
                manifest["implementations"] = json!({"local":{"implements":[format!("{core}#retire-hook.v1")],"command":["./program"]}})
            }
            "document-fetch" => doc["spec"]["config"] = json!({"fetch":"./dependency.tar.gz"}),
            "document-program" => doc["spec"]["config"] = json!({"command":["../program"]}),
            _ => unreachable!(),
        }
        fs::write(
            project.join("conduit.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        fs::write(
            project.join("documents.json"),
            serde_json::to_vec(&doc).unwrap(),
        )
        .unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_fixture-installation"))
            .env("CONDUIT_CONFIG_DIR", store.parent().unwrap().join("config"))
            .args(["submit", "--store"])
            .arg(&store)
            .arg(&project)
            .output()
            .unwrap();
        assert!(!output.status.success(), "{location}");
        assert!(
            String::from_utf8_lossy(&output.stderr)
                .contains("a submission through the serving controller takes absolute values only"),
            "{location}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(output.stdout.is_empty(), "{location}");
        assert_eq!(
            state(&store),
            before,
            "{location}: request reached controller"
        );
    }
    for (name, program) in [
        ("absolute-program", "/test/program"),
        ("path-program", "program"),
    ] {
        let mut manifest = manifest.clone();
        let mut doc = doc.clone();
        manifest["address"] = json!(format!("example.org/test/{name}"));
        manifest["implementations"] =
            json!({"local":{"implements":[format!("{core}#retire-hook.v1")],"command":[program]}});
        doc["metadata"]["name"] = json!(name);
        fs::write(
            project.join("conduit.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        fs::write(
            project.join("documents.json"),
            serde_json::to_vec(&doc).unwrap(),
        )
        .unwrap();
        cli(&store, "submit", &[project.to_str().unwrap()]);
        assert!(
            state(&store)["objects"]
                .as_array()
                .unwrap()
                .iter()
                .any(|o| o["name"] == name)
        );
    }
    stop_server(&mut server, &store, &[]);
}

#[test]
fn author_commands_require_serve_and_make_recorded_requests() {
    let temp = tempfile::tempdir_in(conduitd::store_checks::socket_root()).unwrap();
    let store = temp.path().join("store");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    cli(
        &store,
        "init",
        &["--url", &format!("http://127.0.0.1:{port}/mcp")],
    );
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let api = conduit_loader::Specification::read(&repo.join("spec"))
        .unwrap()
        .names()
        .api_version
        .clone();
    let core = boundary::context(&repo).unwrap().core_package;
    let project = temp.path().join("project");
    fs::create_dir(&project).unwrap();
    let mut documents = json!([
        {"apiVersion":api,"kind":"Pool","metadata":{"name":"change-pool"},"spec":{"type":format!("{core}#pool.v1")}},
        {"apiVersion":api,"kind":"Pool","metadata":{"name":"new-pool"},"from":"change-pool"},
        {"apiVersion":api,"kind":"Conduit","metadata":{"name":"new-admin"},"spec":{"protocol":"mcp","operations":[format!("{core}#set-up.v1"),format!("{core}#retire.v1"),format!("{core}#inspect.v1")]}},
        {"apiVersion":api,"kind":"Conduit","metadata":{"name":"new-route"},"from":"new-admin","consumer":{"kind":"Interface","name":"root"},"target":{"kind":"Pool","name":"new-pool"}}
    ]);
    fs::write(
        project.join("documents.json"),
        serde_json::to_vec(&documents).unwrap(),
    )
    .unwrap();
    let archive = repo.join("conformance/fixtures/s1/archives/filesystem-0.2.0.tar.gz");
    let digest = conduit_controller::packages::bytes_digest(&fs::read(&archive).unwrap());
    let package = format!("{}#{digest}", archive.display());
    for (verb, args) in [
        ("install", vec![package.as_str()]),
        ("submit", vec![project.to_str().unwrap()]),
        (
            "replace",
            vec![project.to_str().unwrap(), "Pool/change-pool"],
        ),
        ("retire", vec!["Pool/new-pool"]),
        ("unregister", vec!["Pool/change-pool"]),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_fixture-installation"))
            .env("CONDUIT_CONFIG_DIR", temp.path().join("config"))
            .arg(verb)
            .arg("--store")
            .arg(&store)
            .args(args)
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("conduitd run must hold this store")
        );
    }
    let mut server = start_server(&store, port);
    cli(&store, "install", &[&package]);
    cli(&store, "submit", &[project.to_str().unwrap()]);
    assert!(
        state(&store)["objects"]
            .as_array()
            .unwrap()
            .iter()
            .any(|o| o["name"] == "new-pool" && o["state"] == "ready")
    );
    let prior = state(&store)["objects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["name"] == "change-pool")
        .unwrap()["revision"]
        .clone();
    documents[0]["metadata"]["description"] = json!("changed by author command");
    fs::write(
        project.join("documents.json"),
        serde_json::to_vec(&documents).unwrap(),
    )
    .unwrap();
    let replaced = cli(
        &store,
        "replace",
        &[project.to_str().unwrap(), "Pool/change-pool"],
    );
    assert_ne!(replaced["structuredContent"]["revision"], prior);
    let conflict = Command::new(env!("CARGO_BIN_EXE_fixture-installation"))
        .env("CONDUIT_CONFIG_DIR", store.parent().unwrap().join("config"))
        .args([
            "unregister",
            "--store",
            store.to_str().unwrap(),
            "Pool/new-pool",
        ])
        .output()
        .unwrap();
    assert!(!conflict.status.success());
    assert!(String::from_utf8_lossy(&conflict.stdout).contains("conflict"));
    cli(&store, "unregister", &["Pool/change-pool"]);
    cli(&store, "retire", &["Pool/new-pool"]);
    assert!(
        state(&store)["objects"]
            .as_array()
            .unwrap()
            .iter()
            .all(|o| o["name"] != "new-pool" && o["name"] != "change-pool")
    );
    let current = state(&store);
    for operation in [
        "install.v1",
        // PRP-001 requires both operations for the first project Pool.
        "propose-creation.v1",
        "approve-creation.v1",
        "replace.v1",
        "retire.v1",
        "unregister.v1",
    ] {
        assert!(
            current["records"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["type"] == "invocation-dispatched"
                    && r["data"]["operation"] == format!("{core}#{operation}"))
        );
    }
    stop_server(&mut server, &store, &[]);
}

fn records_store(store: &Path) -> (u16, String) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let address = format!("http://127.0.0.1:{port}/mcp");
    cli(store, "init", &["--url", &address]);
    (port, address)
}

#[test]
fn call_reads_arguments_from_a_file_or_stdin() {
    let temp = tempfile::tempdir_in(conduitd::store_checks::socket_root()).unwrap();
    let store = temp.path().join("store");
    let (port, _) = records_store(&store);
    let mut server = start_server(&store, port);
    let root = state(&store)["objects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|object| object["kind"] == "Interface" && object["name"] == "root")
        .unwrap()["id"]
        .clone();
    let tool = "management.inspect.v1";
    let arguments = r#"{"object":{"kind":"Interface","name":"root"}}"#;
    assert_eq!(
        cli(&store, "call", &[tool, arguments])["structuredContent"]["id"],
        root
    );

    let file = temp.path().join("arguments.json");
    fs::write(&file, format!("{}{arguments}", " ".repeat(64 * 1024))).unwrap();
    let path = file.to_str().unwrap();
    assert_eq!(
        cli(&store, "call", &[tool, "--arguments-file", path])["structuredContent"]["id"],
        root
    );
    let call_stdin = |input: &str| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_fixture-installation"))
            .env("CONDUIT_CONFIG_DIR", store.parent().unwrap().join("config"))
            .args(["call", "--store"])
            .arg(&store)
            .args([tool, "--arguments-file", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    };
    let stdin = call_stdin(arguments);
    assert!(
        stdin.status.success(),
        "{}",
        String::from_utf8_lossy(&stdin.stderr)
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&stdin.stdout).unwrap()["structuredContent"]["id"],
        root
    );

    let decisions = || {
        state(&store)["records"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|record| record["type"] == "access-decision")
            .count()
    };
    let before = decisions();
    let marker = format!("synthetic-{}-{port}", std::process::id());
    let invalid = format!("{{\n  \"case\": {marker}\n}}");
    let refused = |output: Output, source: &str, cause: &str| {
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
        assert!(!stderr.contains(&marker), "stderr exposed input content");
        assert!(
            stderr.contains(source) && stderr.contains(cause),
            "{stderr}"
        );
        assert_eq!(decisions(), before);
    };
    refused(
        cli_output(&store, "call", &[tool, arguments, "--arguments-file", path]),
        path,
        "inline",
    );
    let missing = temp.path().join("missing.json");
    let missing = missing.to_str().unwrap();
    refused(
        cli_output(&store, "call", &[tool, "--arguments-file", missing]),
        missing,
        "read",
    );
    fs::write(&file, &invalid).unwrap();
    refused(
        cli_output(&store, "call", &[tool, "--arguments-file", path]),
        path,
        "line 2, column",
    );
    refused(call_stdin(&invalid), "standard input", "line 2, column");
    terminate_server(&mut server);
}

fn serve_failed_setups(parent: &Path, store: &Path) -> Server {
    let (port, _) = records_store(store);
    let server = start_server(store, port);
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let spec = conduit_loader::Specification::read(&repo.join("spec")).unwrap();
    let api = &spec.names().api_version;
    let core = boundary::context(&repo).unwrap().core_package;
    let hook = format!("{core}#setup-hook.v1");
    let hook = hook.as_str();
    let project = parent.join("project");
    fs::create_dir(&project).unwrap();
    let manifest = json!({
        "apiVersion":api,"address":"example.org/test/setup-views",
        "implementations":{"local":{"implements":[hook],"command":[parent.join("missing-program")]}}
    });
    let documents = json!([
        {"apiVersion":api,"kind":"Type","metadata":{"name":"empty.v1"},"spec":{"family":"Resource","machine":{"kinds":["computer"],"platforms":["darwin/arm64","linux/amd64","linux/arm64"]},"schema":{"type":"object"},"offers":[],"requires":[]}},
        {"apiVersion":api,"kind":"Type","metadata":{"name":"worker.v1"},"spec":{"family":"Agent","machine":{"kinds":["computer"],"platforms":["darwin/arm64","linux/amd64","linux/arm64"]},"schema":{"type":"object"},"offers":[],"requires":[]}},
        {"apiVersion":api,"kind":"Pool","metadata":{"name":"test-pool"},"spec":{"type":format!("{core}#pool.v1")}},
        {"apiVersion":api,"kind":"Pool","metadata":{"name":"workspace"},"from":"test-pool"},
        {"apiVersion":api,"kind":"Fleet","metadata":{"name":"crew"},"from":format!("{core}#fleet")},
        {"apiVersion":api,"kind":"Resource","metadata":{"name":"failing-template"},"spec":{"type":"#empty.v1","config":{},"implementation":{hook:"#local"}}},
        {"apiVersion":api,"kind":"Resource","metadata":{"name":"failing"},"from":"failing-template","machine":"local","owner":"workspace"},
        {"apiVersion":api,"kind":"Agent","metadata":{"name":"worker-template"},"spec":{"type":"#worker.v1","config":{},"implementation":{hook:"#local"}}},
        {"apiVersion":api,"kind":"Agent","metadata":{"name":"worker"},"from":"worker-template","machine":"local","owner":"crew"}
    ]);
    fs::write(project.join("conduit.json"), manifest.to_string()).unwrap();
    fs::write(project.join("documents.json"), documents.to_string()).unwrap();
    let submitted = cli_output(store, "submit", &[project.to_str().unwrap()]);
    let submit_stdout = String::from_utf8_lossy(&submitted.stdout);
    let submit_stderr = String::from_utf8_lossy(&submitted.stderr);
    assert!(
        !submitted.status.success(),
        "submit unexpectedly succeeded\nstdout:\n{submit_stdout}\nstderr:\n{submit_stderr}"
    );
    assert!(
        record_lines(&submitted.stdout).iter().any(|step| {
            step["step"] == "setup Resource/failing"
                && matches!(step["outcome"].as_str(), Some("failed" | "unknown"))
        }),
        "submit omitted the failed Resource setup\nstdout:\n{submit_stdout}\nstderr:\n{submit_stderr}"
    );
    let worker = cli_output(
        store,
        "call",
        &[
            "crew.set-up.v1",
            r#"{"object":{"kind":"Agent","name":"worker"}}"#,
        ],
    );
    let worker_stdout = String::from_utf8_lossy(&worker.stdout);
    let worker_stderr = String::from_utf8_lossy(&worker.stderr);
    assert!(
        !worker.status.success(),
        "Agent setup unexpectedly succeeded\nstdout:\n{worker_stdout}\nstderr:\n{worker_stderr}"
    );
    assert!(
        !worker.stdout.is_empty(),
        "Agent setup omitted its result\nstdout:\n{worker_stdout}\nstderr:\n{worker_stderr}"
    );
    server
}

#[test]
#[should_panic(expected = "server exited before printing its ready line")]
fn failed_setups_fixture_forced_cause() {
    let temp = tempfile::tempdir_in(conduitd::store_checks::socket_root()).unwrap();
    let store = temp.path().join("store");
    let other = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = other.local_addr().unwrap().port();
    let address = format!("http://127.0.0.1:{port}/mcp");
    cli(&store, "init", &["--url", &address]);
    let _server = start_server(&store, port);
}

#[test]
fn pending_agent_lists_that_agents_actions_alone() {
    let temp = tempfile::tempdir_in(conduitd::store_checks::socket_root()).unwrap();
    let store = temp.path().join("store");
    let mut server = serve_failed_setups(temp.path(), &store);
    let full = cli_output(&store, "pending", &[]);
    assert!(
        full.status.success(),
        "{}",
        String::from_utf8_lossy(&full.stderr)
    );
    let lines: Vec<_> = full.stdout.split_inclusive(|byte| *byte == b'\n').collect();
    assert_eq!(lines.len(), 2);
    let agent_line = lines
        .iter()
        .find(|line| {
            let action: Value = serde_json::from_slice(line).unwrap();
            action["subject"]
                .as_array()
                .unwrap()
                .iter()
                .any(|subject| subject["kind"] == "Agent" && subject["name"] == "worker")
        })
        .unwrap();
    let before = state(&store)["records"].as_array().unwrap().len();
    let agent = cli_output(&store, "pending", &["--agent", "worker"]);
    assert!(
        agent.status.success(),
        "{}",
        String::from_utf8_lossy(&agent.stderr)
    );
    assert_eq!(agent.stdout, *agent_line);
    let after = state(&store);
    let tools: Vec<_> = after["records"]
        .as_array()
        .unwrap()
        .iter()
        .skip(before)
        .filter(|record| record["type"] == "access-decision")
        .map(|record| &record["data"]["tool"])
        .collect();
    assert_eq!(tools, [&json!("management.list.v1")]);
    for name in ["failing", "missing"] {
        let rejected = cli_output(&store, "pending", &["--agent", name]);
        let stderr = String::from_utf8_lossy(&rejected.stderr);
        assert!(!rejected.status.success());
        assert!(rejected.stdout.is_empty());
        assert!(
            stderr.contains(name) && stderr.contains("root sees no Agent"),
            "{stderr}"
        );
    }
    let action: Value = serde_json::from_slice(agent_line).unwrap();
    cli(
        &store,
        "answer",
        &[action["id"].as_str().unwrap(), "dismissed"],
    );
    let empty = cli_output(&store, "pending", &["--agent", "worker"]);
    let stderr = String::from_utf8_lossy(&empty.stderr);
    assert!(empty.status.success(), "{stderr}");
    assert!(empty.stdout.is_empty());
    assert!(
        stderr.contains("worker") && stderr.contains("no pending action"),
        "{stderr}"
    );
    terminate_server(&mut server);
}

#[test]
fn inspect_setup_prints_one_line_per_object() {
    let temp = tempfile::tempdir_in(conduitd::store_checks::socket_root()).unwrap();
    let store = temp.path().join("store");
    let mut server = serve_failed_setups(temp.path(), &store);
    for (tool, kind, name) in [
        ("workspace.inspect.v1", "Resource", "failing"),
        ("crew.inspect.v1", "Agent", "worker"),
    ] {
        let args = json!({"object":{"kind":kind,"name":name}}).to_string();
        let reply = cli(&store, "call", &[tool, &args]);
        assert!(
            reply["structuredContent"]["status"]["setup"].is_object(),
            "{kind}/{name} inspection omitted the completed setup"
        );
    }
    let before = state(&store);
    let expected: Vec<_> = before["objects"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|object| {
            matches!(
                object["kind"].as_str(),
                Some("Interface" | "Pool" | "Fleet" | "Resource" | "Agent")
            ) && object.get("spec").is_none()
        })
        .map(|object| json!({"kind":object["kind"],"name":object["name"]}))
        .collect();
    let online = cli_output(&store, "inspect", &["--setup"]);
    assert!(
        online.status.success(),
        "{}",
        String::from_utf8_lossy(&online.stderr)
    );
    let rows = record_lines(&online.stdout);
    assert_eq!(
        rows.iter()
            .map(|row| row["object"].clone())
            .collect::<Vec<_>>(),
        expected
    );
    let after = state(&store);
    assert_eq!(
        after["records"]
            .as_array()
            .unwrap()
            .iter()
            .skip(before["records"].as_array().unwrap().len())
            .filter(|record| record["type"] == "access-decision")
            .count(),
        rows.len()
    );
    let row = |name: &str| {
        rows.iter()
            .find(|row| row["object"]["name"] == name)
            .unwrap()
    };
    let pool = &row("workspace")["setup"];
    assert_eq!(pool["outcome"], "succeeded");
    assert_eq!(pool["notSucceeded"], json!([]));
    for name in ["failing", "worker"] {
        let inspected = row(name);
        assert_eq!(inspected["state"], "registered");
        let setup = &inspected["setup"];
        assert!(
            matches!(setup["outcome"].as_str(), Some("failed" | "unknown")),
            "{setup}"
        );
        assert!(setup["invocation"].is_string());
        assert!(
            setup["notSucceeded"]
                .as_array()
                .unwrap()
                .iter()
                .any(|part| {
                    part["name"] == "run"
                        && matches!(
                            part["outcome"].as_str(),
                            Some("failed" | "unknown" | "unavailable")
                        )
                }),
            "{setup}"
        );
    }
    for row in rows.iter().filter(|row| {
        !["workspace", "crew", "failing", "worker"]
            .iter()
            .any(|name| row["object"]["name"] == *name)
    }) {
        assert_eq!(row.get("setup"), Some(&Value::Null), "{row}");
    }
    terminate_server(&mut server);
    let stopped = cli_output(&store, "inspect", &["--setup"]);
    assert!(
        stopped.status.success(),
        "{}",
        String::from_utf8_lossy(&stopped.stderr)
    );
    assert_eq!(stopped.stdout, online.stdout);
}

#[test]
fn serve_prints_one_ready_line_once_it_answers() {
    let temp = tempfile::tempdir_in(conduitd::store_checks::socket_root()).unwrap();
    let store = temp.path().join("store");
    let (port, address) = records_store(&store);
    let mut server = spawn_server(&store, Stdio::piped());
    let stdout = server.0.stdout.take().unwrap();
    let (line, ready) = mpsc::channel();
    let reader = std::thread::spawn(move || {
        let mut stdout = BufReader::new(stdout);
        let mut first = String::new();
        stdout.read_line(&mut first).unwrap();
        if line.send(first).is_err() {
            return Vec::new();
        }
        let mut rest = Vec::new();
        stdout.read_to_end(&mut rest).unwrap();
        rest
    });
    let line = wait_support::receive("server ready line", wait_support::HANG, &ready);
    assert!(line.ends_with('\n'));
    assert_eq!(
        serde_json::from_str::<Value>(&line).unwrap(),
        conduitd_support::ready(&store, &address)
    );
    let tools = cli_output(&store, "tools", &[]);
    let stderr = String::from_utf8_lossy(&tools.stderr);
    assert!(tools.status.success(), "{stderr}");
    assert!(!stderr.contains("retrying"), "{stderr}");
    terminate_server(&mut server);
    assert!(reader.join().unwrap().is_empty());

    let (read, write) = std::io::pipe().unwrap();
    drop(read);
    let mut broken = Server(
        server_command(&store)
            .stdout(write)
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let diagnostic = server_output_event(broken.0.stderr.take().unwrap(), |line| {
        line.contains("cannot write ready line")
    });
    assert!(
        wait_support::receive("server startup diagnostic", wait_support::HANG, &diagnostic)
            .expect("cannot read the server startup diagnostic")
            .is_some(),
        "server exited without reporting that it cannot write its ready line"
    );
    assert!(cli_output(&store, "tools", &[]).status.success());
    terminate_server(&mut broken);

    let _occupied = std::net::TcpListener::bind(("127.0.0.1", port)).unwrap();
    let failed = cli_output(&store, "serve", &[]);
    assert!(!failed.status.success());
    assert!(failed.stdout.is_empty());
}

fn record_lines(stdout: &[u8]) -> Vec<Value> {
    std::str::from_utf8(stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn complete_records(store: &Path) -> Vec<u8> {
    let output = cli_output(store, "records", &[]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "{}",
        stderr.lines().next().unwrap_or("")
    );
    assert!(output.stderr.is_empty());
    output.stdout
}

// The export itself follows the cut. OPS-037 then adds both stop records.
fn assert_stop_records_appended(before: &[u8], after: &[u8]) {
    assert!(after.starts_with(before), "pre-stop export changed");
    let appended = record_lines(&after[before.len()..]);
    assert_eq!(appended.len(), 3);
    assert_eq!(appended[0]["type"], "export");
    let appended = &appended[1..];
    for record in appended {
        assert_eq!(record["type"], "controller-stop");
        assert!(record["data"].get("caller").is_none());
    }
    assert_eq!(appended[0]["data"]["phase"], "asked");
    assert_eq!(appended[0]["data"]["means"], "SIGTERM");
    assert_eq!(appended[1]["data"]["phase"], "stopped");
    assert_eq!(appended[1]["data"]["cut"], false);
    assert_eq!(appended[0]["data"]["target"], appended[1]["data"]["target"]);
}

#[test]
fn records_while_serving_match_records_after_stop() {
    let temp = tempfile::tempdir_in(conduitd::store_checks::socket_root()).unwrap();
    let store = temp.path().join("store");
    let (port, _) = records_store(&store);
    let mut server = start_server(&store, port);
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let spec = conduit_loader::Specification::read(&repo.join("spec")).unwrap();
    let core = boundary::context(&repo).unwrap().core_package;
    let project = temp.path().join("project");
    fs::create_dir(&project).unwrap();
    fs::write(
        project.join("documents.json"),
        serde_json::to_vec(&json!([
            {"apiVersion":spec.names().api_version,"kind":"Pool","metadata":{"name":"change-pool"},"spec":{"type":format!("{core}#pool.v1")}}
        ]))
        .unwrap(),
    )
    .unwrap();
    cli(&store, "submit", &[project.to_str().unwrap()]);
    let registered = state(&store)["objects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|object| object["name"] == "change-pool")
        .unwrap()["id"]
        .clone();
    cli(&store, "unregister", &["Pool/change-pool"]);
    assert!(
        state(&store)["objects"]
            .as_array()
            .unwrap()
            .iter()
            .all(|object| object["id"] != registered)
    );

    let a = complete_records(&store);
    cli(&store, "inspect", &[]);
    let b = complete_records(&store);
    terminate_server(&mut server);
    let c = complete_records(&store);
    assert!(!a.is_empty());
    assert_eq!(a.last(), Some(&b'\n'));
    assert!(b.starts_with(&a) && b.len() > a.len());
    assert_stop_records_appended(&b, &c);
    assert!(record_lines(&b[a.len()..]).iter().any(|record| {
        record["type"] == "invocation-dispatched"
            && record["data"]["operation"] == format!("{core}#inspect.v1")
    }));
    assert!(record_lines(&b).iter().any(|record| {
        record["type"] == "object-change"
            && record["data"]["target"] == registered
            && record["data"]["action"] == "removed"
    }));
}

#[test]
fn records_while_serving_report_a_gap_as_after_stop() {
    let temp = tempfile::tempdir_in(conduitd::store_checks::socket_root()).unwrap();
    let store = temp.path().join("store");
    let (port, _) = records_store(&store);
    conduitd::store_checks::seed_record_gap(&store);
    let mut server = start_server(&store, port);
    let before = state(&store);
    // The installation fixture signs a challenge with its synthetic hardware
    // claim. An approved cutoff adds its own gap without rewriting the old one.
    let cutoff = chrono::Utc::now().to_rfc3339();
    let arguments = json!({"before":cutoff}).to_string();
    cli(&store, "call", &["management.purge.v1", &arguments]);
    let after = state(&store);
    let invocation = after["invocations"].as_array().unwrap().last().unwrap();
    let approval = &invocation["approvalRecord"];
    assert!(invocation["approvalId"].is_string());
    assert_eq!(approval["approvalId"], invocation["approvalId"]);
    assert_eq!(approval["approvalMode"], "signature");
    assert_eq!(approval["keyClass"], "hardware-claimed");
    let gaps = after["record_gaps"].as_array().unwrap();
    let prior = before["record_gaps"].as_array().unwrap();
    assert_eq!(gaps.len(), prior.len() + 1);
    assert!(gaps.starts_with(prior));
    let gap = gaps.last().unwrap();
    assert_eq!(gap["before"], cutoff);
    assert_eq!(gap["cause"], "purged");
    assert!(!gap["records"].as_array().unwrap().is_empty());
    assert!(after["records"].as_array().unwrap().iter().any(|record| {
        let data = &record["data"];
        data["action"] == "records-purged"
            && data["invocation"] == invocation["id"]
            && data["purged"] == gap["records"]
    }));
    let live = cli_output(&store, "records", &[]);
    assert!(!live.status.success());
    let stderr = String::from_utf8_lossy(&live.stderr);
    assert!(
        stderr.starts_with("records: export has gaps:"),
        "{}",
        stderr.lines().next().unwrap_or("")
    );
    assert!(stderr.contains("\"cause\":\"purged\""));
    assert!(!live.stdout.is_empty());
    terminate_server(&mut server);
    let stopped = cli_output(&store, "records", &[]);
    assert_eq!(live.status.code(), stopped.status.code());
    assert_stop_records_appended(&live.stdout, &stopped.stdout);
    assert!(live.stderr == stopped.stderr, "gap diagnostics differ");
}

#[tokio::test]
async fn records_route_answers_root_alone() {
    use reqwest::{Method, StatusCode};

    let temp = tempfile::tempdir_in(conduitd::store_checks::socket_root()).unwrap();
    let store = temp.path().join("store");
    let (port, _) = records_store(&store);
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let shell = Shell::open_with_role(
        &store,
        boundary::context(&repo).unwrap(),
        Config::for_store(&store).unwrap(),
        Some(&temp.path().join("config")),
    )
    .unwrap();
    let snapshot = shell.state().unwrap();
    let id = |kind, name| {
        snapshot
            .objects
            .iter()
            .find(|object| object["kind"] == kind && object["name"] == name)
            .unwrap()["id"]
            .as_str()
            .unwrap()
    };
    let pool = id("Pool", "core");
    assert!(shell.issue_client_token(id("Interface", "root")).is_err());
    let pool_token = conduitd::client_api::fixture::instance(&shell, pool).unwrap();
    assert!(!store.join("client-tokens").exists());
    drop(shell);

    let _server = start_server(&store, port);
    let root_token = "retired-root-helper".to_owned();
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let url = format!("http://127.0.0.1:{port}/records");
    let record_count = || state(&store)["records"].as_array().unwrap().len();
    let before = record_count();
    let response = client
        .get(&url)
        .bearer_auth(&root_token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(record_count(), before);
    let cut = state(&store)["records"].clone();
    let reply = conduitd_support::command(&store, "records", &[])
        .output()
        .unwrap();
    assert!(reply.status.success());
    assert!(!reply.stdout.is_empty());
    assert_eq!(json!(record_lines(&reply.stdout)), cut);
    assert_eq!(record_count(), before + 1);
    let next = state(&store)["records"].clone();
    assert_eq!(next[before]["type"], "export");
    assert_eq!(json!(record_lines(&complete_records(&store))), next);
    let mut expected = before + 2;
    assert_eq!(record_count(), expected);
    assert_eq!(state(&store)["records"][before + 1]["type"], "export");
    for (method, token, origin, status) in [
        (Method::GET, None, None, StatusCode::UNAUTHORIZED),
        (
            Method::GET,
            Some("forged-token"),
            None,
            StatusCode::UNAUTHORIZED,
        ),
        (
            Method::GET,
            Some(root_token.as_str()),
            Some("http://127.0.0.1:1"),
            StatusCode::FORBIDDEN,
        ),
        (
            Method::POST,
            Some(root_token.as_str()),
            None,
            StatusCode::UNAUTHORIZED,
        ),
        (
            Method::HEAD,
            Some(root_token.as_str()),
            None,
            StatusCode::UNAUTHORIZED,
        ),
        (
            Method::GET,
            Some(pool_token.as_str()),
            None,
            StatusCode::NOT_FOUND,
        ),
    ] {
        let mut request = client.request(method.clone(), &url);
        if let Some(token) = token {
            request = request.bearer_auth(token);
        }
        if let Some(origin) = origin {
            request = request.header("origin", origin);
        }
        let response = request.send().await.unwrap();
        assert_eq!(response.status(), status, "{method} /records");
        assert!(!response.text().await.unwrap().contains("\"records\""));
        // IFC-036 records a fallback 404 for the established Pool.
        // No request may open the old records endpoint.
        if status == StatusCode::NOT_FOUND {
            expected += 2;
            let rows = state(&store);
            assert_eq!(rows["records"][expected - 2]["type"], "access-decision");
            assert_eq!(rows["records"][expected - 2]["data"]["dispatched"], false);
            assert_eq!(rows["records"][expected - 1]["type"], "request-ended");
            assert_eq!(rows["records"][expected - 1]["data"]["ruleId"], "OPS-023");
        }
        assert_eq!(record_count(), expected, "{method} /records");
    }
}

#[test]
fn records_fallback_uses_serving_snapshot_when_disk_is_unreadable() {
    let temp = tempfile::tempdir_in(conduitd::store_checks::socket_root()).unwrap();
    let store = temp.path().join("store");
    // File only: give the CLI a damaged view of the active store.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let address = format!("http://127.0.0.1:{port}/mcp");
    drop(listener);
    let file = conduitd::StoreKind::File.name();
    cli(&store, "init", &["--url", &address, "--store", file]);
    // Start as an existing store that predates publication of the root ID.
    let metadata = store.join("root-client-id");
    if metadata.exists() {
        fs::remove_file(&metadata).unwrap();
    }
    let mut server = start_server(&store, port);
    let expected = complete_records(&store);
    assert!(!expected.is_empty());
    let cut = state(&store)["records"].clone();
    assert_eq!(cut.as_array().unwrap().last().unwrap()["type"], "export");
    // Share the live lease and endpoint. Only the client sees corrupt bytes, so the server
    // can still verify every commit against its real file, including the export itself.
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, symlink};
    let client = temp.path().join("bad");
    fs::DirBuilder::new().mode(0o700).create(&client).unwrap();
    for name in ["writer.lock", "controller-url.json", "fixture.json"] {
        fs::hard_link(store.join(name), client.join(name)).unwrap();
    }
    symlink(store.join("client.sock"), client.join("client.sock")).unwrap();
    fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(client.join(conduitd::store_checks::FILE_STORE))
        .unwrap()
        .write_all(b"invalid JSON")
        .unwrap();
    assert!(
        json!(record_lines(&complete_records(&client))) == cut,
        "live export differs from the serving snapshot"
    );
    // The private endpoint without the admitted fixture reference is insufficient.
    fs::remove_file(client.join("fixture.json")).unwrap();
    let output = cli_output(&client, "records", &[]);
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    assert!(
        String::from_utf8(output.stderr)
            .unwrap()
            .contains("fixture reference is unavailable")
    );
    terminate_server(&mut server);
}

#[test]
fn records_when_held_without_serve_names_the_address() {
    assert_records_names_unanswered_address(false);
}

#[test]
fn records_fallback_names_address_when_root_token_is_unavailable() {
    assert_records_names_unanswered_address(true);
}

fn assert_records_names_unanswered_address(remove_token: bool) {
    let temp = tempfile::tempdir_in(conduitd::store_checks::socket_root()).unwrap();
    let store = temp.path().join("store");
    let socket = tokio::net::TcpSocket::new_v4().unwrap();
    socket.bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let address = format!("http://{}/mcp", socket.local_addr().unwrap());
    cli(&store, "init", &["--url", &address]);
    if remove_token {
        fs::remove_file(store.join("fixture.json")).unwrap();
    }
    let lease = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(store.join("writer.lock"))
        .unwrap();
    FileExt::try_lock_exclusive(&lease).unwrap();
    let output = cli_output(&store, "records", &[]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    assert!(
        stderr.contains(store.join("client.sock").to_str().unwrap())
            && stderr.contains("conduitd run does not answer"),
        "{}",
        stderr.lines().next().unwrap_or("")
    );
    assert!(stderr.contains("another process holds the store"));
}

#[test]
fn pending_and_answer_list_and_dismiss_a_failed_setup() {
    let temp = tempfile::tempdir_in(conduitd::store_checks::socket_root()).unwrap();
    let store = temp.path().join("store");
    let run = |verb: &str, args: &[&str]| {
        conduitd_support::command(&store, verb, args)
            .output()
            .unwrap()
    };
    let replies = |stdout: &[u8], stderr: &str| -> Vec<Value> {
        let stdout = std::str::from_utf8(stdout)
            .unwrap_or_else(|error| panic!("{error}\n{stderr}\n{}", stdout.escape_ascii()));
        stdout
            .lines()
            .map(|line| {
                serde_json::from_str(line)
                    .unwrap_or_else(|error| panic!("{error}\n{stderr}\n{stdout}"))
            })
            .collect()
    };
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let output = run("init", &["--url", &format!("http://127.0.0.1:{port}/mcp")]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let mut server = start_server(&store, port);

    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let spec = conduit_loader::Specification::read(&repo.join("spec")).unwrap();
    let api = &spec.names().api_version;
    let core = boundary::context(&repo).unwrap().core_package;
    let hook = format!("{core}#setup-hook.v1");
    let project = temp.path().join("project");
    fs::create_dir(&project).unwrap();
    let manifest = json!({
        "apiVersion":api,"address":"example.org/test/pending-answer",
        "implementations":{"local":{"implements":[hook],"command":["/test/program"]}}
    });
    let documents = json!([
        {"apiVersion":api,"kind":"Type","metadata":{"name":"empty.v1"},"spec":{"family":"Resource","machine":{"kinds":["computer"],"platforms":["darwin/arm64","linux/amd64","linux/arm64"]},"schema":{"type":"object"},"offers":[],"requires":[]}},
        {"apiVersion":api,"kind":"Pool","metadata":{"name":"test-pool"},"spec":{"type":format!("{core}#pool.v1")}},
        {"apiVersion":api,"kind":"Pool","metadata":{"name":"workspace"},"from":"test-pool"},
        {"apiVersion":api,"kind":"Resource","metadata":{"name":"failing-template"},"spec":{"type":"#empty.v1","config":{},"implementation":{hook:"#local"}}},
        {"apiVersion":api,"kind":"Resource","metadata":{"name":"failing"},"from":"failing-template","machine":"local","owner":"workspace"}
    ]);
    fs::write(project.join("conduit.json"), manifest.to_string()).unwrap();
    fs::write(project.join("documents.json"), documents.to_string()).unwrap();
    let output = run("submit", &[project.to_str().unwrap()]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{stderr}");
    assert!(
        replies(&output.stdout, &stderr).iter().any(|step| {
            step["step"] == "setup Resource/failing"
                && matches!(step["outcome"].as_str(), Some("failed" | "unknown"))
        }),
        "{stderr}"
    );

    let output = run("pending", &[]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    let actions = replies(&output.stdout, &stderr);
    assert_eq!(actions.len(), 1, "{stderr}");
    assert_eq!(actions[0]["kind"], "setup", "{stderr}");
    assert_eq!(actions[0]["subject"][0]["kind"], "Resource", "{stderr}");
    assert_eq!(actions[0]["subject"][0]["name"], "failing", "{stderr}");
    let id = actions[0]["id"]
        .as_str()
        .unwrap_or_else(|| panic!("action ID must be a string\n{stderr}"));
    assert!(!stderr.contains("unanswered"), "{stderr}");

    let inspect_root = [
        "management.inspect.v1",
        r#"{"object":{"kind":"Interface","name":"root"}}"#,
    ];
    let output = run("call", &inspect_root);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(
        stderr.contains("conduit: 1 pending action(s) unanswered at root"),
        "{stderr}"
    );

    let assert_unlisted_answer = |id: &str| {
        let before = state(&store)["records"].as_array().unwrap().len();
        let output = run("answer", &[id, "dismissed"]);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{stderr}");
        assert!(output.stdout.is_empty(), "{stderr}");
        assert!(stderr.contains("nothing was sent"), "{stderr}");
        assert!(
            stderr.contains(&format!("no action {id} is raised at root now")),
            "{stderr}"
        );
        let current = state(&store);
        let tools: Vec<_> = current["records"]
            .as_array()
            .unwrap_or_else(|| panic!("records are missing\n{stderr}"))
            .iter()
            .skip(before)
            .filter(|record| record["type"] == "access-decision")
            .map(|record| &record["data"]["tool"])
            .collect();
        assert_eq!(tools, [&json!("management.list.v1")], "{stderr}");
        stderr.into_owned()
    };
    let stderr = assert_unlisted_answer("00000000-0000-4000-8000-0000000000ff");
    assert!(
        stderr.contains("conduit: 1 pending action(s) unanswered at root"),
        "{stderr}"
    );

    for answer in ["retried", "-dismissed", "--help", "--store"] {
        let before = state(&store)["records"].as_array().unwrap().len();
        let output = run("answer", &[id, answer]);
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            !output.status.success(),
            "answer {answer:?}\n{stderr}\n{stdout}"
        );
        let result = replies(&output.stdout, &stderr);
        assert_eq!(result.len(), 1, "answer {answer:?}\n{stderr}\n{stdout}");
        assert_eq!(
            result[0]["isError"], true,
            "answer {answer:?}\n{stderr}\n{stdout}"
        );
        assert!(
            result[0]["structuredContent"]["diagnostics"][0]["message"]["text"]
                .as_str()
                .is_some_and(|text| text.contains("reports invalid under PND-009")),
            "answer {answer:?}\n{stderr}\n{stdout}"
        );
        let current = state(&store);
        // The fixture requests a preview before trying the operation.
        // Both refusals are recorded. Only the second is a tool request.
        let decisions: Vec<_> = current["records"]
            .as_array()
            .unwrap_or_else(|| panic!("records are missing\n{stderr}"))
            .iter()
            .skip(before)
            .filter(|record| {
                record["type"] == "access-decision"
                    && record["data"]["tool"] != "management.list.v1"
            })
            .map(|record| &record["data"])
            .collect();
        assert_eq!(decisions.len(), 2, "answer {answer:?}\n{stderr}\n{stdout}");
        assert_eq!(decisions[0]["exchange"], "challenge");
        assert_eq!(decisions[0]["decision"], "deny");
        assert_eq!(decisions[0]["dispatched"], false);
        assert!(decisions[0].get("tool").is_none());
        assert_eq!(decisions[1]["tool"], "workspace.answer.v1");
        // The call has access. Preflight reports the invalid answer at
        // request end, after the access check and before dispatch.
        let records = &current["records"].as_array().unwrap()[before..];
        assert!(records.iter().any(|r| {
            r["type"] == "request-ended"
                && r["data"]["reason"] == "invalid"
                && r["data"]["ruleId"] == "PND-009"
        }));
        assert!(!records.iter().any(|r| {
            r["type"] == "invocation-dispatched"
                && r["data"]["operation"] == format!("{core}#answer.v1")
        }));
    }

    let output = run("answer", &[id, "dismissed"]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(!stderr.contains("unanswered"), "{stderr}");
    let result = replies(&output.stdout, &stderr);
    assert_eq!(result.len(), 1, "{stderr}");
    assert_eq!(result[0]["isError"], false, "{stderr}");
    let current = state(&store);
    let pool = current["objects"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|object| object["kind"] == "Pool" && object["name"] == "workspace")
        .unwrap_or_else(|| panic!("workspace Pool is missing\n{stderr}"));
    let records = current["records"]
        .as_array()
        .unwrap_or_else(|| panic!("records are missing\n{stderr}"));
    let answer_operation = format!("{core}#answer.v1");
    let dispatch = records
        .iter()
        .rev()
        .find(|r| {
            r["type"] == "invocation-dispatched" && r["data"]["operation"] == answer_operation
        })
        .unwrap_or_else(|| panic!("answer dispatch is missing\n{stderr}"));
    assert_eq!(dispatch["data"]["target"], pool["id"], "{stderr}");
    assert!(
        records
            .iter()
            .any(|r| r["type"] == "pending-action-answered"
                && r["data"]["pendingAction"] == json!([id])
                && r["data"]["answer"]["answer"]["value"] == "dismissed"),
        "{stderr}"
    );

    let output = run("pending", &[]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(output.stdout.is_empty(), "{stderr}");
    assert!(
        stderr.contains("no pending action is raised at root"),
        "{stderr}"
    );

    let output = run("call", &inspect_root);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(!stderr.contains("unanswered"), "{stderr}");

    let stderr = assert_unlisted_answer(id);
    assert!(!stderr.contains("unanswered"), "{stderr}");
    stop_server(&mut server, &store, &[]);
}

#[test]
fn feed_daemon_audits_without_following_its_own_reads() {
    let temp = tempfile::tempdir_in(conduitd::store_checks::socket_root()).unwrap();
    let store = temp.path().join("store");
    let (port, _) = records_store(&store);
    let mut server = start_server(&store, port);
    let before = state(&store);
    let page = cli(&store, "fixture-history", &[]);
    assert_eq!(page["through"], true);
    assert!(page["events"].as_u64().unwrap() > 0);
    assert_eq!(cli(&store, "fixture-history", &[]), page);
    let after = state(&store);
    assert_eq!(
        after["records"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r["type"] == "feed-read")
            .count(),
        2
    );
    assert_eq!(after["journal"], before["journal"]);
    terminate_server(&mut server);
}

#[test]
fn client_retires_an_idle_fleet_and_reads_the_confirmation() {
    let temp = tempfile::tempdir_in(conduitd::store_checks::socket_root()).unwrap();
    let store = temp.path().join("store");
    let (port, _) = records_store(&store);
    let mut server = start_server(&store, port);
    let docs = json!({"documents":[{"apiVersion":"github.com/shrav-k/conduit/v0","kind":"Fleet",
       "metadata":{"name":"retirement-trial"},"from":"github.com/shrav-k/conduit/core#fleet"}]});
    let registration = cli(
        &store,
        "call",
        &["management.register.v1", &docs.to_string()],
    );
    let id = &registration["structuredContent"]["objects"][0]["id"];
    assert!(id.is_string());
    let request = json!({"object":{"kind":"Fleet","name":"retirement-trial"},"expectedId":id});
    let retired = cli(
        &store,
        "call",
        &["management.retire.v1", &request.to_string()],
    );
    // IFC-067 returns only declared outputs, so read retire.v1's result text by invocation ID.
    assert_eq!(retired["structuredContent"], json!({}));
    let meta = &retired["_meta"];
    assert_eq!(meta["io.github.shrav-k.conduit/outcome"], "succeeded");
    let invocation = meta["io.github.shrav-k.conduit/invocation"]
        .as_str()
        .expect("retirement invocation ID");
    let after = state(&store);
    let retirement = after["invocations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["id"] == invocation)
        .expect("committed retirement");
    assert_eq!(retirement["object"], *id);
    assert_eq!(
        retirement["retained"]["content"][0]["text"],
        "Shutdown confirmed (LIF-035)."
    );
    stop_server(&mut server, &store, &[]);
    assert!(
        !state(&store)["objects"]
            .as_array()
            .unwrap()
            .iter()
            .any(|o| o["id"] == *id)
    );
}
