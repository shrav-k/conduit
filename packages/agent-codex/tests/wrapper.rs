use agent_adapter::{
    ACCOUNT_REPORTED, AccountReport, CLAUDE, CREDENTIAL_STORE, Config, FailedTurn, HOME_NAME,
    HOME_VARIABLE, RETIRED, RETIRED_REFUSAL, SIGNED_OUT, Session, account_arguments, arguments,
    header, logout_arguments, prepare,
};
use agent_adapter::{
    BROWSER_LOGIN, DEVICE_LOGIN, DEVICE_REFUSAL, LOGIN_ENDED, LOGIN_LIMIT, LOGIN_MESSAGE,
    LOGIN_UNKNOWN, LOGIN_URL_DEADLINE, LOGIN_WAITING, REFRESH_BLOCKED, REFRESH_OVERRIDE_VARIABLE,
    RETURN_REFUSAL, REVOKE_OVERRIDE_VARIABLE, STATE_UNKNOWN, SignIn, SignInCall, StatedLogin,
    parse_stated_logins, redirect_url_matches, stated_logins,
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    os::unix::{
        ffi::OsStrExt,
        fs::{DirBuilderExt, PermissionsExt, symlink},
        process::ExitStatusExt,
    },
    path::Path,
    process::{Command, Stdio},
    time::Duration,
};
#[path = "../src/bin/scripted-worker.rs"]
mod scripted;
const RULE: &str = "The codex.v1 client check requires a stable 0.177.x release and, on macOS, OpenAI's Developer ID signature with the codex identifier on the installed file and the running process. Install a supported vendor build (standalone, or npm with one platform payload) and allow process inspection, or bump the range after testing";
fn missing_client(hook: &str) -> String {
    format!(
        "{hook}. client: cannot resolve one native Codex payload. Install a resolvable npm layout or a standalone vendor build. {RULE}"
    )
}
fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_scripted-worker")
}
fn config(parent: &std::path::Path, account_services: bool) -> Config {
    let state = parent.join("state");
    fs::DirBuilder::new().mode(0o700).create(&state).unwrap();
    let cwd = parent.join("work");
    fs::create_dir(&cwd).unwrap();
    let cwd = cwd.canonicalize().unwrap();
    let identity = parent.join("identity");
    fs::create_dir(&identity).unwrap();
    fs::write(identity.join("token"), "synthetic-test-token\n").unwrap();
    let mut env = BTreeMap::from([
        ("PATH".into(), std::env::var("PATH").unwrap()),
        ("HOME".into(), parent.display().to_string()),
        ("CONDUIT_URL".into(), "http://127.0.0.1:1/mcp".into()),
        (
            "CONDUIT_IDENTITY_DIR".into(),
            identity.display().to_string(),
        ),
    ]);
    env.insert("ANTHROPIC_API_KEY".into(), "synthetic-anthropic-key".into());
    env.insert("OPENAI_API_KEY".into(), "synthetic-openai-key".into());
    Config {
        scripted_limits: true,
        scripted_reader: None,
        client_provenance: scripted::fixture,
        program: env!("CARGO_BIN_EXE_scripted-client").into(),
        helper: binary().into(),
        cwd,
        identity,
        env,
        url: "http://127.0.0.1:1/mcp".into(),
        account_services,
        isolation: agent_adapter::Isolation::None,
        model: Some("test-model".into()),
        timeout: Duration::from_secs(10),
        directory: None,
        effort: None,
        instructions: None,
        output_schema: None,
        state_dir: Some(state.canonicalize().unwrap()),
        mode: agent_adapter::Mode::SharedLoginAgent,
        login_directory: None,
        configuration_error: None,
    }
}
fn worker_config(parent: &Path, account_services: bool) -> Config {
    let mut c = config(parent, account_services);
    c.login_directory = Some(history_login(parent));
    c
}

fn login_config(parent: &Path) -> Config {
    let mut c = config(parent, false);
    c.mode = agent_adapter::Mode::LoginResource;
    c
}

fn worker_command(c: &Config) -> tokio::process::Command {
    let mut command = tokio::process::Command::new(binary());
    command
        .arg("--client-program")
        .arg(&c.program)
        .arg("--shared-login")
        .env_clear()
        .envs(&c.env)
        .env("AGENT_LOGIN_DIRECTORY", c.login_directory.as_ref().unwrap())
        .env("CONDUIT_HOME", c.state_dir.as_ref().unwrap())
        .env(
            "AGENT_TURN_DEADLINE_SECONDS",
            c.timeout.as_secs().to_string(),
        )
        .env("AGENT_ACCOUNT_SERVICES", c.account_services.to_string());
    command
}

#[tokio::test]
async fn four_reach_combinations_exact_launch_and_same_conversation() {
    for account in [false, true] {
        for directory in [false, true] {
            let parent = tempfile::tempdir().unwrap();
            let mut c = worker_config(parent.path(), account);
            if directory {
                c.directory = Some(c.cwd.clone());
            }
            prepare(&c).unwrap();
            let mut session = Session::new(c.clone());
            assert!(!c.cwd.join("client-started").exists());
            let mut previous_pid = None;
            for i in 1..=2 {
                let value = session.turn("TEST").await.unwrap();
                let evidence: Value =
                    serde_json::from_str(value["text"].as_str().unwrap()).unwrap();
                assert_eq!(
                    evidence["args"],
                    json!(expected_args(
                        &c,
                        if i == 2 && !CLAUDE {
                            Some("fixture-exact-thread")
                        } else {
                            None
                        }
                    ))
                );
                let mut env = c.env.clone();
                env.remove("ANTHROPIC_API_KEY");
                env.insert(
                    HOME_VARIABLE.into(),
                    c.state_dir
                        .as_ref()
                        .unwrap()
                        .join(HOME_NAME)
                        .display()
                        .to_string(),
                );
                env.remove("OPENAI_API_KEY");
                // macOS may add its own process text encoding; no ambient user values allowed.
                let actual = evidence["environment"].as_object().unwrap();
                for (k, v) in &env {
                    assert_eq!(actual.get(k), Some(&json!(v)));
                }
                assert!(
                    actual
                        .keys()
                        .all(|k| env.contains_key(k) || k == "__CF_USER_TEXT_ENCODING")
                );
                assert_eq!(evidence["cwd"], json!(c.cwd));
                assert_eq!(evidence["number"], i);
                if let Some(pid) = previous_pid {
                    if CLAUDE {
                        assert_eq!(evidence["pid"], pid);
                    } else {
                        assert_ne!(evidence["pid"], pid);
                    }
                }
                previous_pid = Some(evidence["pid"].clone());
                assert_eq!(
                    value["clientTools"]["status"],
                    if i > 1 { "unavailable" } else { "reported" }
                );
                assert_eq!(
                    value["clientTools"]["observations"][0]["names"],
                    json!([format!("mcp__controller__fixture{i}")])
                );
                for secret in [
                    "synthetic-test-token",
                    "synthetic-anthropic-key",
                    "synthetic-openai-key",
                ] {
                    assert!(!value.to_string().contains(secret));
                }
            }
            session.shutdown().await;
            assert_eq!(
                header(&c.identity).unwrap(),
                json!({"Authorization":"Bearer synthetic-test-token"})
            );
            let output = Command::new(binary())
                .arg("--headers-helper")
                .arg("--identity-dir")
                .arg(&c.identity)
                .env_clear()
                .output()
                .unwrap();
            assert!(output.status.success());
            assert_eq!(
                output.stdout,
                b"{\"Authorization\":\"Bearer synthetic-test-token\"}\n"
            );
            assert!(output.stderr.is_empty());
            let env_helper = Command::new(binary())
                .arg("--headers-helper")
                .env_clear()
                .env("CONDUIT_IDENTITY_DIR", &c.identity)
                .output()
                .unwrap();
            assert_eq!(env_helper.stdout, output.stdout);
            assert!(env_helper.stderr.is_empty());
            fs::write(c.identity.join("token"), "rotated-synthetic-token").unwrap();
            assert_eq!(
                header(&c.identity).unwrap(),
                json!({"Authorization":"Bearer rotated-synthetic-token"})
            );
            fs::write(c.identity.join("token"), "bad\nsynthetic-token").unwrap();
            let invalid = Command::new(binary())
                .args(["--headers-helper", "--identity-dir"])
                .arg(&c.identity)
                .output()
                .unwrap();
            assert!(!invalid.status.success());
            assert!(invalid.stdout.is_empty());
            assert!(!String::from_utf8_lossy(&invalid.stderr).contains("synthetic-token"));
            let mut no_model = c.clone();
            no_model.model = None;
            assert!(!arguments(&no_model, None).contains(&"--model".into()));
        }
    }
}
#[tokio::test]
async fn stdio_exposes_turn_and_new_conversation_and_setup_never_launches_client() {
    use rmcp::{ServiceExt, model::CallToolRequestParams};
    let parent = tempfile::tempdir().unwrap();
    let c = worker_config(parent.path(), false);
    let mut child = worker_command(&c)
        .env("AMBIENT_SENTINEL", "synthetic-ambient-secret")
        .current_dir(&c.cwd)
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let service =
        ().serve((child.stdout.take().unwrap(), child.stdin.take().unwrap()))
            .await
            .unwrap();
    let tools = service.list_all_tools().await.unwrap();
    let names: Vec<_> = tools.iter().map(|tool| tool.name.as_ref()).collect();
    assert_eq!(names, ["turn", "retire", "setup", "new-conversation"]);
    assert_eq!(
        serde_json::to_value(tools.last().unwrap()).unwrap()["inputSchema"],
        json!({"type":"object","properties":{},"additionalProperties":false})
    );
    assert!(!c.cwd.join("client-started").exists());
    let invalid =
        serde_json::from_value(json!({"name":"new-conversation","arguments":{"reset":true}}))
            .unwrap();
    assert!(service.call_tool(invalid).await.is_err());
    let call = serde_json::from_value(json!({"name":"new-conversation","arguments":{}})).unwrap();
    let reply = service.call_tool(call).await.unwrap();
    assert_eq!(reply.is_error, Some(false));
    assert_eq!(
        reply.structured_content.unwrap(),
        json!({"conversation":2,"ended":{"turns":0,"failed":false,"survivors":[],"stopConfirmed":true}})
    );
    assert!(!c.cwd.join("client-started").exists());
    let invalid: CallToolRequestParams =
        serde_json::from_value(json!({"name":"other","arguments":{}})).unwrap();
    assert!(service.call_tool(invalid).await.is_err());
    for message in [json!({"message":1}), json!({"message":"TEST","extra":true})] {
        let call = serde_json::from_value(json!({"name":"turn","arguments":message})).unwrap();
        assert!(service.call_tool(call).await.is_err());
    }
    let normal =
        serde_json::from_value(json!({"name":"turn","arguments":{"message":"TEST"}})).unwrap();
    let observed = service.call_tool(normal).await.unwrap();
    assert_eq!(observed.is_error, Some(false));
    let wire = serde_json::to_value(observed).unwrap();
    let launch: Value =
        serde_json::from_str(wire["structuredContent"]["text"].as_str().unwrap()).unwrap();
    for key in [
        "ANTHROPIC_API_KEY",
        "OPENAI_API_KEY",
        "AMBIENT_SENTINEL",
        "AGENT_ACCOUNT_SERVICES",
        "AGENT_LOGIN_DIRECTORY",
    ] {
        assert!(launch["environment"].get(key).is_none());
    }
    let call =
        serde_json::from_value(json!({"name":"turn","arguments":{"message":"ERROR"}})).unwrap();
    assert_eq!(service.call_tool(call).await.unwrap().is_error, Some(true));
    let call =
        serde_json::from_value(json!({"name":"turn","arguments":{"message":"TEST"}})).unwrap();
    assert_eq!(service.call_tool(call).await.unwrap().is_error, Some(true));
    service.cancel().await.unwrap();
    let out = child.wait_with_output().await.unwrap();
    for secret in [
        "synthetic-test-token",
        "synthetic-anthropic-key",
        "synthetic-openai-key",
    ] {
        assert!(!String::from_utf8_lossy(&out.stderr).contains(secret));
    }
}

#[tokio::test]
async fn absent_native_catalog_is_unreported_and_eof_poisons_session() {
    let parent = tempfile::tempdir().unwrap();
    let c = worker_config(parent.path(), false);
    prepare(&c).unwrap();
    let mut session = Session::new(c);
    let reply = session.turn("NO_CATALOG").await.unwrap();
    assert_eq!(
        reply["clientTools"],
        json!({"status":"not_reported","observations":[]})
    );
    assert!(session.turn("EOF").await.is_err());
    assert!(session.turn("TEST").await.is_err());
    session.shutdown().await;
}

#[tokio::test]
async fn stdin_delivers_literal_dash_and_option_like_messages_on_initial_and_resumed_turns() {
    for initial in ["-", "--model unexpected", "--help\nsecond line"] {
        let parent = tempfile::tempdir().unwrap();
        let c = worker_config(parent.path(), false);
        let mut session = Session::new(c);
        for message in [initial, "-", "--help", "-c key=value"] {
            let reply = session.turn(message).await.unwrap();
            let evidence: Value = serde_json::from_str(reply["text"].as_str().unwrap()).unwrap();
            assert_eq!(evidence["message"], message);
            assert_eq!(evidence["args"].as_array().unwrap().last().unwrap(), "-");
            assert!(
                !evidence["args"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|a| a == message && message != "-")
            );
        }
        session.shutdown().await;
    }
}

async fn wait_for(path: &std::path::Path) {
    tokio::time::timeout(Duration::from_secs(10), async {
        while !path.exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
}

fn planted_ps(pids: &[i32], columns: &str) -> std::io::Result<String> {
    let list: Vec<_> = pids.iter().map(i32::to_string).collect();
    let output = Command::new("ps")
        .args(["-o", columns, "-p", &list.join(",")])
        .output()?;
    if !matches!(output.status.code(), Some(0 | 1)) || !output.stderr.is_empty() {
        return Err(std::io::Error::other(
            "ps failed to read the requested fields",
        ));
    }
    String::from_utf8(output.stdout).map_err(std::io::Error::other)
}

struct PlantedTree {
    pids: [i32; 4],
    starts: Vec<(i32, String)>,
}

impl PlantedTree {
    async fn read(path: &Path, case: &str) -> Self {
        let tree: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        let pids = ["client", "background", "session", "doubleFork"].map(|key| {
            let pid = i32::try_from(tree[key].as_i64().unwrap()).unwrap();
            assert!(pid > 1);
            pid
        });
        let [client, background, session, double_fork] = pids;
        eprintln!(
            "{case} tree.json {{\"client\":{client},\"background\":{background},\"session\":{session},\"doubleFork\":{double_fork}}}"
        );
        let mut planted = Self {
            pids,
            starts: Vec::new(),
        };
        let mut missing = Vec::new();
        for pid in pids {
            if let Ok(start) = planted_ps(&[pid], "lstart=")
                && !start.trim().is_empty()
            {
                planted.starts.push((pid, start));
            } else {
                missing.push(pid);
            }
        }
        if !missing.is_empty() {
            let dir = path.parent().unwrap();
            fs::write(dir.join("tree-cleanup"), b"stop").unwrap();
            tokio::time::timeout(Duration::from_secs(1), wait_for(&dir.join("tree-cleaned")))
                .await
                .expect("scripted client did not acknowledge tree cleanup");
            panic!("ps could not register planted PIDs {missing:?}");
        }
        planted
    }

    fn live(&self) -> BTreeMap<i32, (i32, i32)> {
        planted_ps(&self.pids, "pid=,ppid=,pgid=,stat=")
            .unwrap()
            .lines()
            .filter_map(|line| {
                let mut fields = line.split_whitespace();
                let pid = fields.next().unwrap().parse().unwrap();
                let parent = fields.next().unwrap().parse().unwrap();
                let group = fields.next().unwrap().parse().unwrap();
                let state = fields.next().unwrap();
                (!state.starts_with('Z')).then_some((pid, (parent, group)))
            })
            .collect()
    }

    fn assert_shape(&self) {
        let live = self.live();
        assert_eq!(live.len(), self.pids.len());
        let [client, background, session, double_fork] = self.pids;
        let own_group = unsafe { libc::getpgrp() };
        assert_eq!(live[&client].1, client);
        assert_ne!(live[&client].1, own_group);
        assert_eq!(live[&background], (client, client));
        assert_eq!(live[&session], (client, session));
        assert_eq!(live[&double_fork].1, client);
        assert_ne!(live[&double_fork].0, client);
    }

    fn check_report(live: BTreeMap<i32, (i32, i32)>, text: &str, prefix: &str, separator: &str) {
        use agent_adapter::survivor_note;

        assert!(text.starts_with(prefix), "unexpected stop prefix");
        let pids: Vec<_> = live.into_keys().collect();
        let suffix = text.strip_prefix(prefix).unwrap();
        let expected = survivor_note(&pids)
            .map(|note| format!("{separator}{note}"))
            .unwrap_or_default();
        assert!(
            suffix == expected,
            "each live planted PID must be ended or named in the stop report. Live PIDs: {pids:?}"
        );
    }
}

impl Drop for PlantedTree {
    fn drop(&mut self) {
        for (pid, start) in &self.starts {
            if planted_ps(&[*pid], "lstart=").is_ok_and(|current| current == *start) {
                unsafe { libc::kill(*pid, libc::SIGKILL) };
            }
        }
    }
}

#[tokio::test]
async fn v2_client_tree_stop_leaves_no_survivor() {
    use agent_adapter::{KILL_WAIT, STOP_GRACE, WRAPPER, survivor_note};
    use rmcp::{ServiceExt, model::ClientRequest, service::PeerRequestOptions};
    use tokio::{
        io::AsyncReadExt,
        time::{Instant, timeout, timeout_at},
    };

    assert_eq!(survivor_note(&[]), None);
    assert_eq!(
        survivor_note(&[43, 42]).as_deref(),
        Some("client tree: PIDs 42, 43 outlived the stop")
    );
    // Check the observer before planting processes that need it for cleanup.
    let self_pid = i32::try_from(std::process::id()).unwrap();
    let own_start = planted_ps(&[self_pid], "lstart=").unwrap_or_else(|error| {
        panic!("ps is required to observe the scripted client tree: {error}")
    });
    assert!(!own_start.trim().is_empty());
    let start = Instant::now();
    for (case, seconds) in [("deadline", 2), ("cancellation", 60)] {
        let parent = tempfile::tempdir().unwrap();
        let mut c = worker_config(parent.path(), false);
        c.timeout = Duration::from_secs(seconds);
        prepare(&c).unwrap();
        let path = c.cwd.join("tree.json");
        let bound = Instant::now() + c.timeout + STOP_GRACE + KILL_WAIT + Duration::from_secs(3);
        let mut session = Session::new(c);
        let (tree, error) = {
            let mut turn = std::pin::pin!(session.turn("TREE"));
            tokio::select! {
                _ = &mut turn => panic!("turn ended before planting the tree"),
                _ = wait_for(&path) => {}
            }
            let tree = PlantedTree::read(&path, case).await;
            tree.assert_shape();
            let error = if case == "cancellation" {
                None
            } else {
                Some(timeout_at(bound, turn).await.unwrap().unwrap_err())
            };
            (tree, error)
        };
        let error = match error {
            Some(error) => error,
            None => timeout(Duration::from_secs(6), session.cancel())
                .await
                .unwrap(),
        };
        let cause = match case {
            "deadline" => "deadline: no turn boundary within 2 seconds (input turnDeadlineSeconds)",
            "cancellation" => "cancelled",
            _ => unreachable!(),
        };
        let expected = format!("client turn 1 failed: {cause}; session cannot restart implicitly");
        let text = error.to_string();
        eprintln!("{case} result {text}");
        assert_eq!(text, expected);
        let failure = error.downcast_ref::<FailedTurn>().unwrap();
        let stop = &failure.stop;
        let mut report = expected.clone();
        if let Some(note) = stop.note() {
            report.push_str("; ");
            report.push_str(&note);
        }
        let live_map = tree.live();
        let live: Vec<_> = live_map.keys().copied().collect();
        PlantedTree::check_report(live_map, &report, &expected, "; ");
        let fields = failure.fields();
        assert_eq!(fields["failedTurn"]["survivors"], json!(live));
        assert_eq!(fields["failedTurn"]["stopConfirmed"], true);
        eprintln!("{case} planted PIDs {:?}, fields {fields}", tree.pids);
        if case == "deadline" {
            assert!(Instant::now() <= bound);
            let refusal = session.turn("TEST").await.unwrap_err().to_string();
            assert_eq!(
                refusal,
                format!("session failed at turn 1: {cause}; implicit restart refused")
            );
            eprintln!("deadline retry {refusal}");
        }
    }

    let parent = tempfile::tempdir().unwrap();
    let c = worker_config(parent.path(), false);
    prepare(&c).unwrap();
    let mut wrapper = worker_command(&c)
        .env("AGENT_TURN_DEADLINE_SECONDS", "60")
        .current_dir(&c.cwd)
        .process_group(0)
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let service = ()
        .serve((
            wrapper.stdout.take().unwrap(),
            wrapper.stdin.take().unwrap(),
        ))
        .await
        .unwrap();
    let request: ClientRequest = serde_json::from_value(
        json!({"method":"tools/call","params":{"name":"turn","arguments":{"message":"TREE"}}}),
    )
    .unwrap();
    let _active = service
        .send_request_with_option(request, PeerRequestOptions::no_options())
        .await
        .unwrap();
    let path = c.cwd.join("tree.json");
    wait_for(&path).await;
    let tree = PlantedTree::read(&path, "TERM").await;
    tree.assert_shape();
    let pid = i32::try_from(wrapper.id().unwrap()).unwrap();
    assert_eq!(unsafe { libc::kill(-pid, libc::SIGTERM) }, 0);
    let mut stderr = String::new();
    let (status, live) = timeout(Duration::from_secs(10), async {
        let status = wrapper.wait().await.unwrap();
        let live = tree.live();
        wrapper
            .stderr
            .take()
            .unwrap()
            .read_to_string(&mut stderr)
            .await
            .unwrap();
        (status, live)
    })
    .await
    .unwrap();
    assert_eq!(status.code(), Some(143));
    assert!(
        ![
            "synthetic-test-token",
            "synthetic-anthropic-key",
            "synthetic-openai-key",
        ]
        .iter()
        .any(|value| stderr.contains(value)),
        "wrapper stderr contains a fixture secret"
    );
    if live.is_empty() {
        assert!(
            stderr.is_empty(),
            "wrapper emitted an unexpected stderr line"
        );
        eprintln!("TERM exited with status 143, stderr empty");
    } else {
        assert_eq!(stderr.lines().count(), 1);
        let line = stderr.lines().next().unwrap();
        PlantedTree::check_report(live, line, WRAPPER, ": ");
        eprintln!("TERM exited with status 143, stderr {line}");
    }
    eprintln!(
        "v2_client_tree_stop_leaves_no_survivor took {:.2?}",
        start.elapsed()
    );
}

#[tokio::test]
async fn cancellation_skips_queued_work_and_stops_active_work() {
    use rmcp::{ServiceExt, model::*, service::PeerRequestOptions};
    let parent = tempfile::tempdir().unwrap();
    let c = worker_config(parent.path(), false);
    let mut child = worker_command(&c)
        .current_dir(&c.cwd)
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let service =
        ().serve((child.stdout.take().unwrap(), child.stdin.take().unwrap()))
            .await
            .unwrap();
    let request = |message: &str| -> ClientRequest {
        serde_json::from_value(
            json!({"method":"tools/call","params":{"name":"turn","arguments":{"message":message}}}),
        )
        .unwrap()
    };
    let active = service
        .send_request_with_option(request("BLOCK"), PeerRequestOptions::no_options())
        .await
        .unwrap();
    wait_for(&c.cwd.join("blocked")).await;
    let queued = service
        .send_request_with_option(request("QUEUED"), PeerRequestOptions::no_options())
        .await
        .unwrap();
    // Give the server's concurrently dispatched request time to wait on the held lock.
    tokio::time::sleep(Duration::from_millis(100)).await;
    queued
        .cancel(Some("cancel queued turn".into()))
        .await
        .unwrap();
    // A subsequent request is an ordering barrier for receipt of the notification.
    service.list_all_tools().await.unwrap();
    fs::write(c.cwd.join("release"), b"release").unwrap();
    active.await_response().await.unwrap();
    let next: CallToolRequestParams =
        serde_json::from_value(json!({"name":"turn","arguments":{"message":"TEST"}})).unwrap();
    assert_eq!(service.call_tool(next).await.unwrap().is_error, Some(false));
    assert!(!c.cwd.join("queued-launched").exists());

    fs::remove_file(c.cwd.join("blocked")).unwrap();
    fs::remove_file(c.cwd.join("release")).unwrap();
    let active = service
        .send_request_with_option(request("BLOCK"), PeerRequestOptions::no_options())
        .await
        .unwrap();
    wait_for(&c.cwd.join("blocked")).await;
    active
        .cancel(Some("cancel active turn".into()))
        .await
        .unwrap();
    let next: CallToolRequestParams =
        serde_json::from_value(json!({"name":"turn","arguments":{"message":"QUEUED"}})).unwrap();
    let failed = tokio::time::timeout(Duration::from_secs(5), service.call_tool(next))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(failed.is_error, Some(true));
    assert!(
        serde_json::to_string(&failed)
            .unwrap()
            .contains("session failed at turn 3: cancelled; implicit restart refused")
    );
    assert!(!c.cwd.join("queued-launched").exists());
    service.cancel().await.unwrap();
    child.wait().await.unwrap();
}

fn expected_args(c: &Config, thread: Option<&str>) -> Vec<String> {
    let mut a: Vec<String> = [
        "exec",
        "--sandbox",
        "workspace-write",
        "--color",
        "never",
        "--model",
        "test-model",
    ]
    .map(str::to_owned)
    .into();
    a.extend([
        "--cd".into(),
        c.directory.as_ref().unwrap_or(&c.cwd).display().to_string(),
    ]);
    if thread.is_some() {
        a.push("resume".into());
    }
    a.extend(
        [
            "--ignore-user-config",
            "--strict-config",
            "--ignore-rules",
            "--skip-git-repo-check",
            "--json",
        ]
        .map(str::to_owned),
    );
    a.extend([
        if c.account_services {
            "--enable"
        } else {
            "--disable"
        }
        .into(),
        "apps".into(),
    ]);
    let features: &[&str] = if c.directory.is_some() {
        &[
            "browser_use",
            "browser_use_external",
            "in_app_browser",
            "computer_use",
            "multi_agent",
            "multi_agent_v2",
            "multi_agent_v2_dynamic_tools",
            "hooks",
            "plugins",
            "goals",
            "image_generation",
            "memories",
        ]
    } else {
        &[
            "shell_tool",
            "unified_exec",
            "browser_use",
            "browser_use_external",
            "in_app_browser",
            "computer_use",
            "multi_agent",
            "multi_agent_v2",
            "multi_agent_v2_dynamic_tools",
            "hooks",
            "plugins",
            "view_image",
            "goals",
            "image_generation",
            "memories",
        ]
    };
    for feature in features {
        a.extend(["--disable".into(), (*feature).into()]);
    }
    a.extend(["--disable".into(), "use_agent_identity".into()]);
    let expected_helper = format!(
        "'{}' --headers-helper --identity-dir '{}'",
        binary(),
        c.identity.display()
    );
    for s in [
        format!("mcp_servers.controller.url={}", json!(c.url)),
        format!(
            "mcp_servers.controller.http_headers_helper={}",
            json!(expected_helper)
        ),
        "mcp_servers.controller.startup_readiness=\"connection\"".into(),
        "mcp_servers.controller.required=true".into(),
        "mcp_servers.controller.default_tools_approval_mode=\"approve\"".into(),
        "mcp_servers.controller.tool_timeout_sec=10".into(),
        "sandbox_workspace_write.network_access=true".into(),
        "approval_policy=\"never\"".into(),
        "analytics.enabled=false".into(),
        if c.directory.is_some() && c.account_services {
            "web_search=\"live\""
        } else {
            "web_search=\"disabled\""
        }
        .into(),
        "project_doc_max_bytes=0".into(),
        "skills.include_instructions=false".into(),
    ] {
        a.extend(["-c".into(), s]);
    }
    a.extend(["-c".into(), "cli_auth_credentials_store=\"file\"".into()]);
    if let Some(effort) = &c.effort {
        a.extend([
            "-c".into(),
            format!("model_reasoning_effort={}", json!(effort)),
        ]);
    }
    if let Some(t) = thread {
        a.push(t.into());
    }
    a.push("-".into());
    a
}

#[tokio::test]
async fn v2_exact_launch_directories_and_private_files() {
    for account in [false, true] {
        for directory in [false, true] {
            for effort in [false, true] {
                let parent = tempfile::tempdir().unwrap();
                let mut c = worker_config(parent.path(), account);
                c.effort = effort.then(|| "high".into());
                let work = parent.path().join("project");
                fs::create_dir(&work).unwrap();
                if directory {
                    c.directory = Some(work.canonicalize().unwrap());
                }
                if CLAUDE {
                    c.env.insert("MCP_TOOL_TIMEOUT".into(), "10000".into());
                }
                prepare(&c).unwrap();
                let mut session = Session::new(c.clone());
                for turn in 1..=2 {
                    let thread = (turn == 2 && !CLAUDE).then_some("fixture-exact-thread");
                    let expected = expected_args(&c, thread);
                    assert_eq!(arguments(&c, thread), expected);
                    if let Some(i) = expected.iter().position(|s| s == "resume") {
                        for flag in ["--sandbox", "--model", "--cd"] {
                            assert!(expected.iter().position(|s| s == flag).unwrap() < i);
                        }
                    }
                    let reply = session.turn("TEST").await.unwrap();
                    let evidence: Value =
                        serde_json::from_str(reply["text"].as_str().unwrap()).unwrap();
                    assert_eq!(evidence["args"], json!(expected));
                    assert_eq!(
                        evidence["cwd"],
                        json!(c.directory.as_ref().unwrap_or(&c.cwd))
                    );
                    if CLAUDE {
                        assert_eq!(
                            evidence["settings"]["permissions"]["defaultMode"],
                            if directory {
                                "bypassPermissions"
                            } else {
                                "dontAsk"
                            }
                        );
                        assert_eq!(
                            evidence["mcp"]["mcpServers"]["controller"]["timeout"],
                            10000
                        );
                        assert_eq!(evidence["environment"]["MCP_TOOL_TIMEOUT"], "10000");
                        assert!(c.cwd.join("settings.json").exists());
                        assert!(c.cwd.join("mcp.json").exists());
                    } else {
                        assert!(evidence["environment"].get("MCP_TOOL_TIMEOUT").is_none());
                    }
                }
                session.shutdown().await;
                let mut names: Vec<_> = fs::read_dir(&work)
                    .unwrap()
                    .map(|e| e.unwrap().file_name())
                    .collect();
                names.sort();
                assert_eq!(
                    names,
                    if directory {
                        vec![
                            std::ffi::OsString::from("account-reads.jsonl"),
                            "account-requests.jsonl".into(),
                            "client-started".into(),
                            "version-invocations".into(),
                        ]
                    } else {
                        vec![]
                    }
                );
            }
        }
    }
}

async fn assert_failure(c: Config, message: &str, cause: &str, warmup: bool) {
    prepare(&c).unwrap();
    let mut session = Session::new(c.clone());
    if warmup {
        session.turn("TEST").await.unwrap();
    }
    let k = if warmup { 2 } else { 1 };
    let error = session.turn(message).await.unwrap_err();
    let first = error.to_string();
    assert_eq!(
        first,
        format!("client turn {k} failed: {cause}; session cannot restart implicitly")
    );
    let failure = error.downcast_ref::<FailedTurn>().unwrap();
    assert_eq!(failure.turn, k);
    assert_eq!(failure.cause, cause);
    let class = cause.strip_prefix("client failure: ");
    let kind = match cause {
        cause if cause.starts_with("deadline: ") => "deadline",
        "cancelled" => "cancelled",
        _ if class.is_some() => "client-failure",
        cause if cause.starts_with("client exit: ") => "client-exit",
        "EOF before turn boundary" => "eof",
        "no thread" => "no-thread",
        "invalid client output" => "invalid-client-output",
        "resume changed thread" => "resume-changed-thread",
        "client did not start" => "client-did-not-start",
        cause if cause.starts_with("client home (") => "client-home",
        _ => "unclassified",
    };
    let mut fields = failure.fields();
    assert!(!fields.to_string().contains("sentinel-secret"));
    if class == Some("usage-limit") {
        assert_eq!(
            fields["failedTurn"]
                .as_object_mut()
                .unwrap()
                .remove("limitNote")
                .unwrap(),
            "Limit unknown. Codex returned no usage windows."
        );
    }
    assert_eq!(
        fields,
        json!({"failedTurn": {
            "turn": k,
            "cause": kind,
            "class": class,
            "limit": if cause == "client failure: usage-limit" {
                json!({"window":null,"windowMinutes":null,"resetsAt":null})
            } else { Value::Null },
            "clientStarted": cause != "client did not start",
            "survivors": [],
            "stopConfirmed": true,
        }})
    );
    let marker = c.cwd.join("client-started");
    if marker.exists() {
        fs::remove_file(&marker).unwrap();
    }
    let refusal = session.turn("TEST").await.unwrap_err();
    assert!(refusal.downcast_ref::<FailedTurn>().is_none());
    let next = refusal.to_string();
    assert_eq!(
        next,
        format!("session failed at turn {k}: {cause}; implicit restart refused")
    );
    assert!(!marker.exists());
    assert!(!first.contains("sentinel-secret"));
    assert!(!next.contains("sentinel-secret"));
}

#[tokio::test]
async fn fixed_failure_causes_in_both_versions() {
    let mut cases = vec![
        ("EOF", "EOF before turn boundary", false),
        ("ERROR", "client failure: other", false),
        ("EXIT:7", "client exit: status 7", false),
        ("SIGNAL", "client exit: signal 9", false),
        ("INVALID_JSON", "invalid client output", false),
        ("FAIL:QuOtA", "client failure: usage-limit", false),
        ("FAIL:429", "client failure: rate-limit", false),
        ("FAIL:API KEY", "client failure: authentication", false),
        (
            "FAIL:Prompt is too long",
            "client failure: context-window",
            false,
        ),
        (
            "FAIL:stream disconnected before completion",
            "client failure: network",
            false,
        ),
        ("FAIL:Connection error.", "client failure: network", false),
        ("FAIL:Request timed out", "client failure: network", false),
        (
            "FAIL:error sending request for url",
            "client failure: network",
            false,
        ),
        (
            "FAIL:401 connection reset",
            "client failure: authentication",
            false,
        ),
        ("FAIL:unrecognized", "client failure: other", false),
        ("FAIL_NO_TEXT", "client failure: other", false),
        (
            "FAIL:quota 429 unauthorized context window",
            "client failure: usage-limit",
            false,
        ),
        (
            "FAIL:rate_limit credential",
            "client failure: rate-limit",
            false,
        ),
        (
            "FAIL:controller MCP server log in context_length",
            "client failure: authentication",
            false,
        ),
    ];
    if !CLAUDE {
        cases.extend([
            ("NO_THREAD", "no thread", false),
            ("MISSING_THREAD", "invalid client output", false),
            ("CHANGED_THREAD", "resume changed thread", true),
            ("ERROR_FAILED", "client failure: authentication", false),
            ("ERROR_EXIT", "client failure: usage-limit", false),
            ("COMPLETED_EXIT", "client exit: status 4", false),
        ]);
    }
    for (message, cause, warmup) in cases {
        let parent = tempfile::tempdir().unwrap();
        let c = worker_config(parent.path(), false);
        assert_failure(c, message, cause, warmup).await;
    }
    let parent = tempfile::tempdir().unwrap();
    let mut c = worker_config(parent.path(), false);
    c.model = Some("exit-at-start".into());
    assert_failure(c, &"X".repeat(1024 * 1024), "client exit: status 2", false).await;
    let parent = tempfile::tempdir().unwrap();
    let mut c = worker_config(parent.path(), false);
    // Let the version probe succeed, then make exec reject the turn arguments.
    c.model = Some("invalid\0model".into());
    assert_failure(c, "TEST", "client did not start", false).await;
}

#[tokio::test]
async fn deadline_and_retry_events() {
    let parent = tempfile::tempdir().unwrap();
    let mut c = worker_config(parent.path(), false);
    c.timeout = Duration::from_secs(1);
    let cause = "deadline: no turn boundary within 1 seconds (input turnDeadlineSeconds)";
    assert_failure(c, "BLOCK", cause, false).await;
    {
        let parent = tempfile::tempdir().unwrap();
        let c = worker_config(parent.path(), false);
        prepare(&c).unwrap();
        let mut session = Session::new(c);
        assert!(session.turn("ERROR_COMPLETED").await.is_ok());
        assert!(session.turn("TEST").await.is_ok());
        session.shutdown().await;
    }
}

#[tokio::test]
async fn stdio_v2_defaults_and_invalid_configuration_remain_callable() {
    use rmcp::{ClientLifecycleMode, ClientServiceExt, ServiceExt, model::ProtocolVersion};
    for case in [
        "valid",
        "modern",
        "directory",
        "symlink",
        "file",
        "empty-deadline",
        "relative",
        "missing",
        "zero",
        "too-large",
        "fraction",
        "effort",
        "account",
        "state-link",
        "state-unset",
        "state-relative",
        "state-empty",
    ] {
        let parent = tempfile::tempdir().unwrap();
        let c = worker_config(parent.path(), false);
        let mut command = worker_command(&c);
        command
            .env("AGENT_TURN_DEADLINE_SECONDS", "604800")
            .env(HOME_VARIABLE, parent.path().join("elsewhere"))
            .current_dir(&c.cwd)
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let expected = match case {
            "directory" | "symlink" => {
                let work = parent.path().join("project");
                fs::create_dir(&work).unwrap();
                let path = if case == "symlink" {
                    let link = parent.path().join("project-link");
                    std::os::unix::fs::symlink(&work, &link).unwrap();
                    link
                } else {
                    work
                };
                command.env("AGENT_DIRECTORY", path);
                String::new()
            }
            "file" => {
                let path = parent.path().join("file");
                fs::write(&path, "not a directory").unwrap();
                command.env("AGENT_DIRECTORY", &path);
                format!("directory: not an existing directory: {}", path.display())
            }
            "relative" => {
                command.env("AGENT_DIRECTORY", "relative");
                "directory: not an absolute path: relative".into()
            }
            "missing" => {
                let path = parent.path().join("missing");
                command.env("AGENT_DIRECTORY", &path);
                format!("directory: not an existing directory: {}", path.display())
            }
            "zero" | "too-large" | "fraction" | "empty-deadline" => {
                command.env(
                    "AGENT_TURN_DEADLINE_SECONDS",
                    match case {
                        "empty-deadline" => "",
                        "zero" => "0",
                        "fraction" => "1.5",
                        _ => "604801",
                    },
                );
                "turnDeadlineSeconds (AGENT_TURN_DEADLINE_SECONDS): expected whole number from 1 to 604800".into()
            }
            "effort" => {
                command.env("AGENT_EFFORT", "HIGH");
                "effort (AGENT_EFFORT): expected lowercase ASCII letters".into()
            }
            "account" => {
                command.env("AGENT_ACCOUNT_SERVICES", "yes");
                "AGENT_ACCOUNT_SERVICES: expected true or false".into()
            }
            "state-link" => {
                let link = parent.path().join("state-link");
                symlink(c.state_dir.as_ref().unwrap(), &link).unwrap();
                command.env("CONDUIT_HOME", link);
                String::new()
            }
            "state-unset" | "state-empty" => {
                if case == "state-unset" {
                    command.env_remove("CONDUIT_HOME");
                } else {
                    command.env("CONDUIT_HOME", "");
                }
                format!("client home ({HOME_VARIABLE}): CONDUIT_HOME is unset")
            }
            "state-relative" => {
                command.env("CONDUIT_HOME", "state");
                format!("client home ({HOME_VARIABLE}): CONDUIT_HOME is not an absolute path")
            }
            _ => String::new(),
        };
        let mut child = command.spawn().unwrap();
        let transport = (child.stdout.take().unwrap(), child.stdin.take().unwrap());
        let modern = case == "modern";
        let service = if modern {
            let lifecycle = ClientLifecycleMode::Discover {
                preferred_versions: vec![ProtocolVersion::V_2026_07_28],
            };
            ().serve_with_lifecycle(transport, lifecycle).await.unwrap()
        } else {
            ().serve(transport).await.unwrap()
        };
        let tools = service.list_all_tools().await.unwrap();
        let names: Vec<_> = tools.iter().map(|tool| tool.name.as_ref()).collect();
        let expected_names = ["turn", "retire", "setup", "new-conversation"];
        assert_eq!(names, expected_names);
        for _ in 0..2 {
            let call =
                serde_json::from_value(json!({"name":"turn","arguments":{"message":"TEST"}}))
                    .unwrap();
            let reply = service.call_tool(call).await.unwrap();
            assert_eq!(reply.is_error, Some(!expected.is_empty()));
            let reply = serde_json::to_value(reply).unwrap();
            if modern {
                assert_eq!(reply["resultType"], "complete");
            } else {
                assert!(reply.get("resultType").is_none());
            }
            if !expected.is_empty() {
                assert_eq!(
                    reply["content"][0]["text"],
                    format!("invalid configuration: {expected}")
                );
                assert!(!c.cwd.join("client-started").exists());
            } else {
                let evidence: Value =
                    serde_json::from_str(reply["structuredContent"]["text"].as_str().unwrap())
                        .unwrap();
                let has_directory = matches!(case, "directory" | "symlink");
                let expected_cwd = if has_directory {
                    parent.path().join("project").canonicalize().unwrap()
                } else {
                    c.cwd.clone()
                };
                assert_eq!(evidence["cwd"], json!(expected_cwd));
                let home = parent.path().join("state/client-home");
                assert_eq!(
                    evidence["environment"][HOME_VARIABLE],
                    json!(home.canonicalize().unwrap())
                );
                if CLAUDE {
                    assert_eq!(
                        evidence["settings"]["permissions"]["defaultMode"],
                        if has_directory {
                            "bypassPermissions"
                        } else {
                            "dontAsk"
                        }
                    );
                } else {
                    let args = evidence["args"].as_array().unwrap();
                    let cd = args.iter().position(|a| a == "--cd").unwrap();
                    assert_eq!(args[cd + 1], json!(expected_cwd));
                    assert_eq!(args[2], "workspace-write");
                }
                assert!(
                    !evidence["args"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|s| s == "--model" || s == "--effort")
                );
                if CLAUDE {
                    assert_eq!(evidence["environment"]["MCP_TOOL_TIMEOUT"], "604800000");
                    assert_eq!(
                        evidence["mcp"]["mcpServers"]["controller"]["timeout"],
                        604800000
                    );
                }
            }
        }
        if !expected.is_empty() {
            let call =
                serde_json::from_value(json!({"name":"new-conversation","arguments":{}})).unwrap();
            let reply = service.call_tool(call).await.unwrap();
            assert_eq!(reply.is_error, Some(true));
            assert_eq!(
                serde_json::to_value(reply).unwrap()["content"],
                json!([{"type":"text","text":format!("invalid configuration: {expected}")}])
            );
        }
        service.cancel().await.unwrap();
        let output = child.wait_with_output().await.unwrap();
        assert!(output.status.success());
        assert!(output.stderr.is_empty());
    }
}

#[tokio::test]
async fn new_conversation_shares_no_context_without_restart() {
    use rmcp::{ServiceExt, model::CallToolResult};

    let parent = tempfile::tempdir().unwrap();
    let c = worker_config(parent.path(), false);
    let mut command = worker_command(&c);
    command
        .env("AGENT_TURN_DEADLINE_SECONDS", "60")
        .current_dir(&c.cwd)
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().unwrap();
    let pid = child.id().unwrap();
    let transport = (child.stdout.take().unwrap(), child.stdin.take().unwrap());
    let service = ().serve(transport).await.unwrap();
    let mut call = async |name: &str, arguments: Value| {
        let request = serde_json::from_value(json!({"name":name,"arguments":arguments})).unwrap();
        let reply = service.call_tool(request).await;
        assert_eq!(child.id(), Some(pid));
        assert!(child.try_wait().unwrap().is_none());
        reply
    };
    let turn = |reply: CallToolResult| {
        assert_eq!(reply.is_error, Some(false));
        let structured = reply.structured_content.unwrap();
        let evidence: Value = serde_json::from_str(structured["text"].as_str().unwrap()).unwrap();
        eprintln!("worker turn number {}", evidence["number"]);
        (structured, evidence)
    };
    let reset = |reply: CallToolResult, number, failed| {
        let reply = serde_json::to_value(reply).unwrap();
        eprintln!("worker new-conversation: {reply}");
        let expected = json!({
            "conversation":number,
            "ended":{"turns":2,"failed":failed,"survivors":[],"stopConfirmed":true}
        });
        assert_eq!(reply["isError"], false);
        assert_eq!(reply["structuredContent"], expected);
        let content = reply["content"].as_array().unwrap();
        assert_eq!(content.len(), 1);
        assert_eq!(content[0]["type"], "text");
        assert_eq!(
            serde_json::from_str::<Value>(content[0]["text"].as_str().unwrap()).unwrap(),
            expected
        );
    };
    let has_arg = |evidence: &Value, arg: &str| {
        evidence["args"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a == arg)
    };

    let message = || json!({"message":"TEST"});
    let (first, first_evidence) = turn(call("turn", message()).await.unwrap());
    assert_eq!(first_evidence["number"], 1);
    assert!(!has_arg(&first_evidence, "resume"));
    assert_eq!(first["clientTools"]["status"], "reported");

    let (second, second_evidence) = turn(call("turn", message()).await.unwrap());
    assert_eq!(second_evidence["number"], 2);
    assert!(has_arg(&second_evidence, "resume"));
    assert!(has_arg(&second_evidence, "fixture-exact-thread"));
    assert_eq!(second["clientTools"]["status"], "unavailable");

    reset(call("new-conversation", json!({})).await.unwrap(), 2, false);

    let (fresh, fresh_evidence) = turn(call("turn", message()).await.unwrap());
    assert!(!has_arg(&fresh_evidence, "resume"));
    assert!(!has_arg(&fresh_evidence, "fixture-exact-thread"));
    assert_eq!(fresh_evidence["number"], 1);
    assert_eq!(fresh["clientTools"]["status"], "reported");
    assert_eq!(
        fresh["clientTools"]["observations"][0]["freshness"],
        "current"
    );

    let failure = call(
        "turn",
        json!({"message":"FAIL:stream disconnected before completion"}),
    )
    .await
    .unwrap();
    assert_eq!(failure.is_error, Some(true));
    assert_eq!(
        serde_json::to_value(failure).unwrap()["content"][0]["text"],
        "client turn 2 failed: client failure: network; session cannot restart implicitly"
    );
    let refused = call("turn", message()).await.unwrap();
    assert_eq!(refused.is_error, Some(true));
    assert_eq!(
        serde_json::to_value(refused).unwrap()["content"],
        json!([{"type":"text","text":"session failed at turn 2: client failure: network; implicit restart refused"}])
    );
    reset(call("new-conversation", json!({})).await.unwrap(), 3, true);
    let (_, fresh_evidence) = turn(call("turn", message()).await.unwrap());
    assert_eq!(fresh_evidence["number"], 1);
    assert!(!has_arg(&fresh_evidence, "resume"));

    let invalid = call("new-conversation", json!({"reset":true}))
        .await
        .unwrap_err();
    eprintln!("worker invalid new-conversation: {invalid}");
    assert!(invalid.to_string().contains("expected no arguments"));
    let (_, evidence) = turn(call("turn", message()).await.unwrap());
    assert_eq!(evidence["number"], 2);

    service.cancel().await.unwrap();
    let output = child.wait_with_output().await.unwrap();
    assert!(output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    for sentinel in [
        "sentinel-secret",
        "synthetic-test-token",
        "synthetic-anthropic-key",
        "synthetic-openai-key",
    ] {
        assert!(!stderr.contains(sentinel));
    }
}

#[test]
fn v2_new_conversation_reports_survivors() {
    let stop = agent_adapter::StopReport {
        survivors: vec![42, 43],
        unconfirmed: true,
    };
    assert_eq!(
        stop.ended_conversation(2, true),
        json!({"turns":2,"failed":true,"survivors":[42,43],"stopConfirmed":false})
    );
    let survivors = agent_adapter::StopReport {
        survivors: vec![42],
        unconfirmed: false,
    };
    assert_eq!(
        survivors.ended_conversation(1, false),
        json!({"turns":1,"failed":false,"survivors":[42],"stopConfirmed":false})
    );
    let unconfirmed = agent_adapter::StopReport {
        survivors: vec![],
        unconfirmed: true,
    };
    assert_eq!(
        unconfirmed.ended_conversation(0, false),
        json!({"turns":0,"failed":false,"survivors":[],"stopConfirmed":false})
    );
}

#[tokio::test]
async fn v2_failed_turn_fields_reach_the_result() {
    use rmcp::{
        ClientHandler, ClientLifecycleMode, ClientServiceExt, ErrorData, RoleClient, model::*,
        service::RequestContext,
    };
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };

    struct TurnCaller(Arc<AtomicBool>);
    impl ClientHandler for TurnCaller {
        fn get_info(&self) -> ClientConfig {
            let mut config = ClientConfig::default();
            config.capabilities.elicitation = Some(
                ElicitationCapability::new()
                    .with_form(FormElicitationCapability::new())
                    .with_url(UrlElicitationCapability::new()),
            );
            config
        }

        async fn create_elicitation(
            &self,
            _: ElicitRequestParams,
            _: RequestContext<RoleClient>,
        ) -> Result<ElicitResult, ErrorData> {
            self.0.store(true, Ordering::Relaxed);
            Ok(ElicitResult::new(ElicitationAction::Decline))
        }
    }

    let assert_no_client_text = |text: &str| {
        for sentinel in [
            "sentinel-secret",
            "synthetic-test-token",
            "synthetic-anthropic-key",
            "synthetic-openai-key",
        ] {
            assert!(!text.contains(sentinel));
        }
    };
    for (message, class, modern_mcp) in [
        (
            "FAIL:stream disconnected before completion",
            "network",
            true,
        ),
        ("FAIL:401 unauthorized", "authentication", true),
        (
            "FAIL:stream disconnected before completion",
            "network",
            false,
        ),
    ] {
        let parent = tempfile::tempdir().unwrap();
        let c = worker_config(parent.path(), false);
        let mut command = worker_command(&c);
        command
            .env("AGENT_TURN_DEADLINE_SECONDS", "60")
            .current_dir(&c.cwd)
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command.spawn().unwrap();
        let elicited = Arc::new(AtomicBool::new(false));
        let lifecycle = if modern_mcp {
            ClientLifecycleMode::Discover {
                preferred_versions: vec![ProtocolVersion::V_2026_07_28],
            }
        } else {
            ClientLifecycleMode::Initialize
        };
        let service = TurnCaller(elicited.clone())
            .serve_with_lifecycle(
                (child.stdout.take().unwrap(), child.stdin.take().unwrap()),
                lifecycle,
            )
            .await
            .unwrap();
        let messages = [message, "TEST"];
        for (index, message) in messages.iter().enumerate() {
            let call =
                serde_json::from_value(json!({"name":"turn","arguments":{"message":message}}))
                    .unwrap();
            let reply = serde_json::to_value(service.call_tool(call).await.unwrap()).unwrap();
            let reply_text = reply.to_string();
            assert_no_client_text(&reply_text);
            assert!(!reply_text.contains("elicitation"));
            assert_eq!(reply["isError"], true);
            assert!(reply.get("structuredContent").is_none());
            assert!(reply.get("_meta").is_none());
            if modern_mcp {
                assert_eq!(reply["resultType"], "complete");
            } else {
                assert!(reply.get("resultType").is_none());
            }
            let content = reply["content"].as_array().unwrap();
            let first = index == 0;
            let with_fields = first;
            assert_eq!(
                content.len(),
                if with_fields { 2 } else { 1 },
                "worker {class} result block count"
            );
            let expected = if first {
                format!(
                    "client turn 1 failed: client failure: {class}; session cannot restart implicitly"
                )
            } else {
                format!(
                    "session failed at turn 1: client failure: {class}; implicit restart refused"
                )
            };
            assert_eq!(content[0], json!({"type":"text","text":expected}));
            if with_fields {
                assert_eq!(content[1]["type"], "text");
                let fields: Value =
                    serde_json::from_str(content[1]["text"].as_str().unwrap()).unwrap();
                assert_eq!(
                    fields,
                    json!({"failedTurn": {
                        "turn": 1,
                        "cause": "client-failure",
                        "class": class,
                        "limit": if class == "usage-limit" {
                            json!({"window":null,"windowMinutes":null,"resetsAt":null})
                        } else { Value::Null },
                        "clientStarted": true,
                        "survivors": [],
                        "stopConfirmed": true,
                    }})
                );
            }
            for (block, item) in content.iter().enumerate() {
                eprintln!(
                    "worker {class} (modern MCP: {modern_mcp}) call {} block {}: {}",
                    index + 1,
                    block + 1,
                    item["text"].as_str().unwrap()
                );
            }
        }
        service.cancel().await.unwrap();
        let output = child.wait_with_output().await.unwrap();
        assert!(output.status.success());
        assert_no_client_text(&String::from_utf8_lossy(&output.stderr));
        assert!(!elicited.load(Ordering::Relaxed));
    }
}

const DEFAULT_MARKER: &str = "synthetic-marker";
const DEFAULT_DOTENV: &str = "FIXTURE_DOTENV=synthetic";
const AGENT_DOTENV: &str = "OPENAI_API_KEY=synthetic-dotenv-value";
const DOTENV_REFUSAL: &str = "the home holds a .env, which Codex would read into its environment; the wrapper refuses it, since the Agent holds no API key (ruling 83)";
const LOGIN_TOKEN: &str = "synthetic-login-token-canary";
const LOGIN_CLAIM: &str = "synthetic-claim-canary";

fn plant_login(home: &Path) {
    let login = json!({"token": LOGIN_TOKEN, "claims": {"account": LOGIN_CLAIM}});
    fs::write(home.join("fixture-login"), login.to_string()).unwrap();
}

fn assert_no_login_canary(text: &str) {
    assert!(!text.contains(LOGIN_TOKEN));
    assert!(!text.contains(LOGIN_CLAIM));
}

fn recorded_logouts(work: &Path) -> Vec<Value> {
    let log = match fs::read_to_string(work.join("logouts.jsonl")) {
        Ok(log) => log,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
        Err(error) => panic!("cannot read scripted logout log: {error}"),
    };
    assert_no_login_canary(&log);
    log.lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn plant_default_home(parent: &Path) -> std::path::PathBuf {
    let home = parent.join(if CLAUDE { ".claude" } else { ".codex" });
    fs::create_dir(&home).unwrap();
    fs::write(home.join("marker"), DEFAULT_MARKER).unwrap();
    if !CLAUDE {
        fs::write(home.join(".env"), DEFAULT_DOTENV).unwrap();
    }
    home
}

fn entry_names(dir: &Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

fn assert_default_home(home: &Path) {
    assert_eq!(
        fs::read(home.join("marker")).unwrap(),
        DEFAULT_MARKER.as_bytes()
    );
    if CLAUDE {
        assert_eq!(entry_names(home), ["marker"]);
    } else {
        assert_eq!(entry_names(home), [".env", "marker"]);
        assert_eq!(
            fs::read(home.join(".env")).unwrap(),
            DEFAULT_DOTENV.as_bytes()
        );
    }
}

fn assert_client_environment(evidence: &Value, expected: &BTreeMap<String, String>) {
    let mut actual = evidence["environment"].as_object().unwrap().clone();
    actual.remove("__CF_USER_TEXT_ENCODING");
    assert_eq!(Value::Object(actual), json!(expected));
}

async fn assert_home_refusal(
    session: &mut Session,
    turn: usize,
    cause: &str,
    c: &Config,
    default_home: &Path,
) {
    let error = session.turn("HOME").await.unwrap_err().to_string();
    assert_eq!(
        error,
        format!(
            "client turn {turn} failed: client home ({HOME_VARIABLE}): {cause}; session cannot restart implicitly"
        )
    );
    for absent in [&c.env["HOME"], "OPENAI_API_KEY", "synthetic-dotenv-value"] {
        assert!(!error.contains(absent));
    }
    let work = c.directory.as_ref().unwrap_or(&c.cwd);
    assert!(!work.join("client-started").exists());
    assert_default_home(default_home);
}

#[tokio::test]
async fn v2_client_home_in_state_directory_leaves_default_home_untouched() {
    for directory in [false, true] {
        let parent = tempfile::tempdir().unwrap();
        let default_home = plant_default_home(parent.path());
        let mut c = worker_config(parent.path(), false);
        if directory {
            let project = parent.path().join("project");
            fs::create_dir(&project).unwrap();
            c.directory = Some(project.canonicalize().unwrap());
        }
        if CLAUDE {
            c.env.insert("MCP_TOOL_TIMEOUT".into(), "10000".into());
        }
        prepare(&c).unwrap();
        let home = parent.path().join("state/client-home");
        let mut session = Session::new(c.clone());
        for _ in 0..2 {
            let reply = session.turn("HOME").await.unwrap();
            let evidence: Value = serde_json::from_str(reply["text"].as_str().unwrap()).unwrap();
            let canonical_home = home.canonicalize().unwrap();
            assert_eq!(
                evidence["environment"][HOME_VARIABLE],
                json!(canonical_home)
            );
            let mut expected = c.env.clone();
            expected.remove("ANTHROPIC_API_KEY");
            expected.remove("OPENAI_API_KEY");
            expected.insert(
                HOME_VARIABLE.into(),
                canonical_home.to_str().unwrap().into(),
            );
            assert_client_environment(&evidence, &expected);
            assert_eq!(evidence["home"], json!(canonical_home));
            assert_eq!(evidence["dotenv"], json!([]));
            if !CLAUDE {
                assert!(
                    evidence["args"]
                        .as_array()
                        .unwrap()
                        .windows(2)
                        .any(|pair| pair[0] == "-c" && pair[1] == CREDENTIAL_STORE)
                );
            }
        }
        assert_default_home(&default_home);
        assert_eq!(fs::read(home.join("fixture-home-write")).unwrap(), b"2");
        if CLAUDE {
            assert_eq!(entry_names(&home), ["fixture-home-write"]);
        } else {
            let record = home.join("client-versions.jsonl");
            assert_eq!(
                fs::metadata(&record).unwrap().permissions().mode() & 0o777,
                0o600
            );
            let observations = fs::read_to_string(record).unwrap();
            assert_eq!(observations.lines().count(), 2);
            for (i, line) in observations.lines().enumerate() {
                let entry: Value = serde_json::from_str(line).unwrap();
                assert_eq!(
                    entry,
                    json!({"version":"0.177.3","signature":"scripted","index":null,"invocation":null,"turn":i+1})
                );
            }
            assert!(home.join("tmp/arg0-fixture/lock").is_file());
            assert_eq!(
                entry_names(&home),
                [
                    "auth.json",
                    "client-versions.jsonl",
                    "fixture-home-write",
                    "tmp"
                ]
            );
        }
        #[cfg(unix)]
        assert_eq!(
            fs::metadata(&home).unwrap().permissions().mode() & 0o777,
            0o700
        );

        if !CLAUDE {
            let work = c.directory.as_ref().unwrap_or(&c.cwd);
            fs::remove_file(work.join("client-started")).unwrap();
            let dotenv = home.join(".env");
            fs::write(&dotenv, AGENT_DOTENV).unwrap();
            assert_home_refusal(&mut session, 3, DOTENV_REFUSAL, &c, &default_home).await;
            assert_eq!(fs::read(dotenv).unwrap(), AGENT_DOTENV.as_bytes());
            assert_eq!(
                entry_names(&home),
                [
                    ".env",
                    "auth.json",
                    "client-versions.jsonl",
                    "fixture-home-write",
                    "tmp"
                ]
            );
        }
        session.shutdown().await;
    }
}

// The login keeps its own client home. Drive interleaved turns in a separate worker.
fn linked_worker(login: &Config) -> Config {
    let mut worker = login.clone();
    let root = login.state_dir.as_ref().unwrap();
    let state = root.with_file_name("worker");
    fs::DirBuilder::new().mode(0o700).create(&state).unwrap();
    fs::write(
        agent_adapter::client_home(login).unwrap().join("auth.json"),
        [],
    )
    .unwrap();
    worker.mode = agent_adapter::Mode::SharedLoginAgent;
    worker.login_directory = Some(root.clone());
    worker.state_dir = Some(state);
    worker
}

#[tokio::test]
async fn v2_retire_signs_out_and_empties_only_its_home() {
    for named_directory in [false, true] {
        let parent = tempfile::tempdir().unwrap();
        let default_home = plant_default_home(parent.path());
        let mut c = login_config(parent.path());
        if named_directory {
            let project = parent.path().join("project");
            fs::create_dir(&project).unwrap();
            c.directory = Some(project.canonicalize().unwrap());
        }
        if CLAUDE {
            c.env.insert("MCP_TOOL_TIMEOUT".into(), "10000".into());
        }
        prepare(&c).unwrap();
        let work = c.directory.as_ref().unwrap_or(&c.cwd);
        let mut session = Session::new(c.clone());
        let mut worker = Session::new(linked_worker(&c));
        let reply = worker.turn("HOME").await.unwrap();
        assert_no_login_canary(&reply.to_string());
        let home = c.state_dir.as_ref().unwrap().join("codex-home");
        let canonical_home = home.canonicalize().unwrap();
        plant_login(&home);
        fs::create_dir_all(home.join("nested/deeper")).unwrap();
        fs::write(home.join("nested/deeper/file"), b"fixture").unwrap();
        symlink(&default_home, home.join("outside-link")).unwrap();

        let result = session.retire().await.unwrap();
        assert_no_login_canary(&result);
        assert_eq!(result, RETIRED);
        let logs = recorded_logouts(work);
        assert_eq!(logs.len(), 1);
        let log = &logs[0];
        assert_eq!(log["args"], json!(logout_arguments()));
        assert_eq!(log["cwd"], json!(work));
        assert_eq!(log["home"], json!(canonical_home));
        let mut expected_env = c.env.clone();
        expected_env.remove("ANTHROPIC_API_KEY");
        expected_env.remove("OPENAI_API_KEY");
        expected_env.insert(
            HOME_VARIABLE.into(),
            canonical_home.to_str().unwrap().into(),
        );
        assert_client_environment(log, &expected_env);
        // The turn's scratch files belong to the worker, outside the retired login.
        let entries = ["auth.json", "fixture-login", "nested", "outside-link"];
        assert_eq!(log["entries"], json!(entries));
        assert!(entry_names(&home).is_empty());
        assert_eq!(
            fs::metadata(&home).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_default_home(&default_home);

        let result = session.retire().await.unwrap();
        assert_no_login_canary(&result);
        assert_eq!(result, RETIRED);
        let logs = recorded_logouts(work);
        assert_eq!(logs.len(), 2);
        assert_eq!(logs[1]["args"], json!(logout_arguments()));
        assert_eq!(logs[1]["entries"], json!([]));
        assert!(entry_names(&home).is_empty());
        fs::remove_file(work.join("client-started")).unwrap();
        worker.retire().await.unwrap();
        let refusal = worker.turn("TEST").await.unwrap_err().to_string();
        assert_no_login_canary(&refusal);
        assert_eq!(refusal, RETIRED_REFUSAL);
        assert!(!work.join("client-started").exists());
        assert_default_home(&default_home);
        for log in logs {
            eprintln!("logout args={}, entries={}", log["args"], log["entries"]);
        }
    }
}

#[tokio::test]
async fn v2_retire_error_paths_hold_no_canary() {
    for case in [
        "no-client",
        "exit",
        "deadline",
        "empty",
        "outside-link",
        "unset",
        "configuration",
        "configuration-unset",
        "dotenv",
    ] {
        if case == "empty" && unsafe { libc::geteuid() } == 0 {
            eprintln!("empty: skipped under UID 0");
            continue;
        }
        if case == "dotenv" && CLAUDE {
            continue;
        }
        let parent = tempfile::tempdir().unwrap();
        let default_home = plant_default_home(parent.path());
        let mut c = login_config(parent.path());
        prepare(&c).unwrap();
        let home = c.state_dir.as_ref().unwrap().join("codex-home");
        let login_home = if case == "outside-link" {
            parent.path().join("elsewhere")
        } else {
            home.clone()
        };
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&login_home)
            .unwrap();
        plant_login(&login_home);
        if case == "outside-link" {
            symlink(&login_home, &home).unwrap();
        }
        let locked = home.join("locked");
        let logout_exit = c.cwd.join("logout-exit");
        let logout_hang = c.cwd.join("logout-hang");
        let entries_with_login: &[_] = &["fixture-login"];
        let unset = format!("login home ({HOME_VARIABLE}): CONDUIT_HOME is unset");
        let (expected, count, entries): (String, usize, &[_]) = match case {
            "no-client" => {
                c.program = parent.path().join("missing-client");
                (
                    missing_client("client logout did not start"),
                    0,
                    entries_with_login,
                )
            }
            "exit" => {
                fs::write(&logout_exit, b"3").unwrap();
                (
                    "client logout failed: client exit: status 3".into(),
                    1,
                    entries_with_login,
                )
            }
            "deadline" => {
                fs::write(&logout_hang, b"").unwrap();
                (
                    "client logout failed: no exit within 3 seconds".into(),
                    1,
                    entries_with_login,
                )
            }
            "empty" => {
                fs::create_dir(&locked).unwrap();
                fs::write(locked.join("file"), b"fixture").unwrap();
                fs::set_permissions(&locked, fs::Permissions::from_mode(0o500)).unwrap();
                (
                    format!("login home ({HOME_VARIABLE}): cannot empty the home"),
                    1,
                    &["locked"],
                )
            }
            "outside-link" => (
                format!("login home ({HOME_VARIABLE}): the home resolves outside CONDUIT_HOME"),
                0,
                entries_with_login,
            ),
            "unset" => {
                c.state_dir = None;
                (unset, 0, entries_with_login)
            }
            "configuration" => {
                c.configuration_error = Some(
                    "invalid configuration: effort (AGENT_EFFORT): expected lowercase ASCII letters"
                        .into(),
                );
                (RETIRED.into(), 1, &[])
            }
            "configuration-unset" => {
                c.state_dir = None;
                let error = format!("invalid configuration: {unset}");
                c.configuration_error = Some(error.clone());
                (error, 0, entries_with_login)
            }
            "dotenv" => {
                fs::write(home.join(".env"), AGENT_DOTENV).unwrap();
                (
                    format!("login home ({HOME_VARIABLE}): {DOTENV_REFUSAL}"),
                    0,
                    &[".env", "fixture-login"],
                )
            }
            _ => unreachable!(),
        };
        let mut session = Session::new(c.clone());
        let result = if case == "deadline" {
            session.retire_within(Duration::from_secs(3)).await
        } else {
            session.retire().await
        };
        let answer = if case == "configuration" {
            result.unwrap()
        } else {
            result.unwrap_err().to_string()
        };
        assert_no_login_canary(&answer);
        assert_eq!(answer, expected);
        assert_eq!(recorded_logouts(&c.cwd).len(), count);
        assert_eq!(entry_names(&login_home), entries);
        let refused = session.account().await.unwrap_err().to_string();
        assert_no_login_canary(&refused);
        assert_eq!(
            refused,
            if c.state_dir.is_none() {
                c.configuration_error.as_deref().unwrap_or(RETIRED_REFUSAL)
            } else {
                RETIRED_REFUSAL
            }
        );
        assert_default_home(&default_home);
        assert!(!c.cwd.join("client-started").exists());
        eprintln!("{case}: retire={answer:?}, account={refused:?}");

        match case {
            "exit" => fs::remove_file(logout_exit).unwrap(),
            "deadline" => fs::remove_file(logout_hang).unwrap(),
            "empty" => fs::set_permissions(locked, fs::Permissions::from_mode(0o700)).unwrap(),
            _ => continue,
        }
        let retry = session.retire().await.unwrap();
        assert_no_login_canary(&retry);
        assert_eq!(retry, RETIRED);
        assert_eq!(recorded_logouts(&c.cwd).len(), count + 1);
        assert!(entry_names(&home).is_empty());
        assert_default_home(&default_home);
        assert!(!c.cwd.join("client-started").exists());
        eprintln!("{case}: retry={retry:?}");
    }
}

#[tokio::test]
async fn v2_retire_tool_through_the_wrapper() {
    use rmcp::{
        ClientLifecycleMode, ClientServiceExt,
        model::{CallToolRequestParams, ProtocolVersion},
    };
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let call = |name: &str, arguments: Value| -> CallToolRequestParams {
        serde_json::from_value(json!({"name": name, "arguments": arguments})).unwrap()
    };
    for (named, logout_fails) in [(false, false), (true, false), (true, true)] {
        let parent = tempfile::tempdir().unwrap();
        let default_home = plant_default_home(parent.path());
        let c = login_config(parent.path());
        let state = c.state_dir.as_ref().unwrap();
        let home = state.join("codex-home");
        let directory = parent.path().join("project");
        fs::create_dir(&directory).unwrap();
        fs::DirBuilder::new().mode(0o700).create(&home).unwrap();
        plant_login(&home);
        let mut command = tokio::process::Command::new(binary());
        command
            .args([
                "--client-program",
                env!("CARGO_BIN_EXE_scripted-client"),
                "--login-resource",
            ])
            .env_clear()
            .envs(&c.env)
            .env("AGENT_ACCOUNT_SERVICES", "false")
            .env("AGENT_TURN_DEADLINE_SECONDS", "60");
        if named {
            command.env("AGENT_DIRECTORY", &directory);
        }
        let mut child = command
            .env("CONDUIT_HOME", state)
            .env(HOME_VARIABLE, parent.path().join("elsewhere"))
            .current_dir(&c.cwd)
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();

        // Keep the bytes that the MCP transport may skip while parsing.
        let mut stdout = child.stdout.take().unwrap();
        let (mcp_stdout, mut forward) = tokio::io::duplex(4096);
        let raw_stdout = tokio::spawn(async move {
            let mut bytes = Vec::new();
            let mut chunk = [0; 4096];
            loop {
                let n = stdout.read(&mut chunk).await.unwrap();
                if n == 0 {
                    break;
                }
                bytes.extend_from_slice(&chunk[..n]);
                if let Err(error) = forward.write_all(&chunk[..n]).await {
                    assert_eq!(error.kind(), std::io::ErrorKind::BrokenPipe);
                    stdout.read_to_end(&mut bytes).await.unwrap();
                    break;
                }
            }
            bytes
        });
        let transport = (mcp_stdout, child.stdin.take().unwrap());
        let lifecycle = ClientLifecycleMode::Discover {
            preferred_versions: vec![ProtocolVersion::V_2026_07_28],
        };
        let service = ().serve_with_lifecycle(transport, lifecycle).await.unwrap();
        let tools = service.list_all_tools().await.unwrap();
        let names: Vec<_> = tools.iter().map(|tool| tool.name.as_ref()).collect();
        assert_eq!(names, ["retire", "account", "sign-out", "sign-in"]);
        let invalid = service
            .call_tool(call("retire", json!({"extra": true})))
            .await
            .unwrap_err();
        assert_no_login_canary(&invalid.to_string());
        let mut wc = linked_worker(&c);
        if named {
            wc.env
                .insert("AGENT_DIRECTORY".into(), directory.display().to_string());
        }
        let mut worker =
            LoginTestWrapper::start(&wc, Some("--shared-login"), wc.login_directory.as_deref())
                .await;
        let turn = worker.turn("TEST").await;
        let turn = serde_json::to_value(turn).unwrap();
        assert_no_login_canary(&turn.to_string());
        assert_eq!(turn["isError"], false);
        if named {
            assert!(directory.join("client-started").is_file());
            fs::remove_dir_all(&directory).unwrap();
        } else {
            assert!(c.cwd.join("client-started").is_file());
        }
        if logout_fails {
            fs::write(c.cwd.join("logout-exit"), b"3").unwrap();
        }

        let result = service.call_tool(call("retire", json!({}))).await.unwrap();
        let result = serde_json::to_value(result).unwrap();
        assert_no_login_canary(&result.to_string());
        let expected_text = if logout_fails {
            "client logout failed: client exit: status 3"
        } else {
            RETIRED
        };
        assert_eq!(
            result,
            json!({
                "isError": logout_fails, "resultType": "complete",
                "content": [{"type": "text", "text": expected_text}],
            })
        );
        let worker_retire = worker.call("retire", json!({})).await;
        assert_eq!(worker_retire["isError"], false);
        let reset = worker.call("new-conversation", json!({})).await;
        assert_eq!(reset["isError"], true);
        assert_eq!(
            reset["content"],
            json!([{"type":"text","text":"session retired; no new conversation starts"}])
        );
        let turn = worker.turn("TEST").await;
        worker.close().await;
        assert_no_login_canary(&turn.to_string());
        assert_eq!(turn["isError"], true);
        assert_eq!(turn["resultType"], "complete");
        assert_eq!(
            turn["content"],
            json!([{"type": "text", "text": RETIRED_REFUSAL}])
        );
        let logs = recorded_logouts(&c.cwd);
        assert_eq!(logs.len(), 1);
        assert_eq!(logs[0]["args"], json!(logout_arguments()));
        assert_eq!(logs[0]["cwd"], json!(c.cwd));
        assert_eq!(
            logs[0]["environment"][HOME_VARIABLE],
            json!(home.canonicalize().unwrap())
        );
        if logout_fails {
            assert!(home.join("fixture-login").is_file());
        } else {
            assert!(entry_names(&home).is_empty());
        }
        assert_default_home(&default_home);
        assert_eq!(c.cwd.join("client-started").exists(), !named);
        service.cancel().await.unwrap();
        let output = child.wait_with_output().await.unwrap();
        assert!(output.status.success());
        let stdout = raw_stdout.await.unwrap();
        for bytes in [&stdout, &output.stderr] {
            let text = String::from_utf8_lossy(bytes);
            assert_no_login_canary(&text);
            for secret in [
                "synthetic-test-token",
                "synthetic-anthropic-key",
                "synthetic-openai-key",
            ] {
                assert!(!text.contains(secret));
            }
        }
        eprintln!("retire result after directory removal: {result}");
    }
}

const EXPECTED_ACCOUNT: &str = "synthetic-expected-account";
const NO_ACCOUNT: &str = "account hook (account/read): no account: Codex answered with none";

fn chatgpt(email: Value) -> Value {
    json!({
        "account": {"type":"chatgpt", "email":email, "planType":"plus", "workspaceName":null},
        "requiresOpenaiAuth": true,
        "workspaceRouting": null,
    })
}

fn write_account_script(work: &Path, script: Value) {
    fs::write(work.join("account-script.json"), script.to_string()).unwrap();
}

fn account_log(work: &Path, filename: &str) -> Vec<Value> {
    let log = match fs::read_to_string(work.join(filename)) {
        Ok(log) => log,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
        Err(error) => panic!("cannot read scripted account log: {error}"),
    };
    assert_hook_text(&log);
    log.lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn assert_hook_text(text: &str) {
    assert_no_login_canary(text);
    assert!(!text.contains("sentinel"));
}

fn hook_environment(c: &Config, home: &Path) -> BTreeMap<String, String> {
    let mut expected = c.env.clone();
    expected.remove("ANTHROPIC_API_KEY");
    expected.remove("OPENAI_API_KEY");
    expected.insert(
        HOME_VARIABLE.into(),
        home.canonicalize().unwrap().to_str().unwrap().into(),
    );
    expected
}

fn assert_account_client_gone(read: &Value) {
    let pid = i32::try_from(read["pid"].as_i64().unwrap()).unwrap();
    assert!(pid > 0);
    assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
}

/// The scripted app-server's child in a new session is gone; it is reaped by its new parent.
fn assert_detached_child_gone(work: &Path, case: &str) {
    let pid: i32 = fs::read_to_string(work.join("account-detached"))
        .unwrap()
        .parse()
        .unwrap();
    assert!(pid > 0);
    for _ in 0..200 {
        if unsafe { libc::kill(pid, 0) } == -1 {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    unsafe { libc::kill(pid, libc::SIGKILL) };
    panic!("{case}: the app-server's child in a new session outlived the account hook");
}

async fn assert_resumed_turn(session: &mut Session) {
    let reply = session.turn("TEST").await.unwrap();
    assert_hook_text(&reply.to_string());
    let evidence: Value = serde_json::from_str(reply["text"].as_str().unwrap()).unwrap();
    let args = evidence["args"].as_array().unwrap();
    assert!(args.iter().any(|arg| arg == "resume"));
    assert_eq!(args[args.len() - 2], "fixture-exact-thread");
}

#[tokio::test]
async fn v2_account_hook_reads_codex_in_its_own_home() {
    for named_directory in [false, true] {
        let parent = tempfile::tempdir().unwrap();
        let default_home = plant_default_home(parent.path());
        let mut c = login_config(parent.path());
        if named_directory {
            let project = parent.path().join("project");
            fs::create_dir(&project).unwrap();
            c.directory = Some(project.canonicalize().unwrap());
        }
        prepare(&c).unwrap();
        let home = c.state_dir.as_ref().unwrap().join("codex-home");
        fs::DirBuilder::new().mode(0o700).create(&home).unwrap();
        plant_login(&home);
        fs::write(home.join("auth.json"), []).unwrap();
        let login = fs::read(home.join("fixture-login")).unwrap();
        let work = c.directory.as_ref().unwrap_or(&c.cwd);
        let script = json!({"notify":true,"answer":chatgpt(json!(EXPECTED_ACCOUNT))});
        let mut session = Session::new(c.clone());
        let expected = AccountReport {
            account: Some(EXPECTED_ACCOUNT.into()),
            text: ACCOUNT_REPORTED.into(),
        };

        write_account_script(work, script.clone());
        let report = session.account().await.unwrap();
        assert_hook_text(&format!("{report:?}"));
        assert_eq!(report, expected);
        eprintln!("{report:?}");
        assert_eq!(
            account_log(work, "account-requests.jsonl"),
            [
                json!({"id":1,"method":"initialize","params":{"clientInfo":{"name":"agent-codex","version":env!("CARGO_PKG_VERSION")},"capabilities":{"experimentalApi":false}}}),
                json!({"method":"initialized"}),
                json!({"id":2,"method":"account/read","params":{"refreshToken":false}}),
            ]
        );
        let reads = account_log(work, "account-reads.jsonl");
        assert_eq!(reads.len(), 1);
        assert_eq!(reads[0]["args"], json!(account_arguments()));
        assert_eq!(
            reads[0]["args"],
            json!([
                "app-server",
                "--stdio",
                "-c",
                "cli_auth_credentials_store=\"file\""
            ])
        );
        assert_eq!(reads[0]["home"], json!(home.canonicalize().unwrap()));
        let mut expected_environment = hook_environment(&c, &home);
        expected_environment.insert(REFRESH_OVERRIDE_VARIABLE.into(), REFRESH_BLOCKED.into());
        assert_client_environment(&reads[0], &expected_environment);
        assert_eq!(reads[0]["cwd"], json!(work));
        assert_eq!(reads[0]["entries"], json!(["auth.json", "fixture-login"]));
        assert_account_client_gone(&reads[0]);
        assert_eq!(
            fs::metadata(&home).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(entry_names(&home), ["auth.json", "fixture-login", "tmp"]);
        assert_eq!(fs::read(home.join("fixture-login")).unwrap(), login);
        assert_default_home(&default_home);
        assert!(!work.join("client-started").exists());

        write_account_script(work, script.clone());
        let report = session.account().await.unwrap();
        assert_hook_text(&format!("{report:?}"));
        assert_eq!(report, expected);
        eprintln!("{report:?}");
        let reads = account_log(work, "account-reads.jsonl");
        assert_eq!(reads.len(), 2);
        assert_eq!(
            reads[1]["entries"],
            json!(["auth.json", "fixture-login", "tmp"])
        );
        assert_account_client_gone(&reads[1]);

        let other = parent.path().join("other");
        fs::create_dir(&other).unwrap();
        fs::write(other.join("logout-hang"), b"").unwrap();
        let other_home = parent.path().join("other-home");
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&other_home)
            .unwrap();
        plant_login(&other_home);
        let expected_env = hook_environment(&c, &other_home);
        let mut child = tokio::process::Command::new(&c.program)
            .args(logout_arguments())
            .env_clear()
            .envs(&expected_env)
            .current_dir(&other)
            .process_group(0)
            .kill_on_drop(true)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let pid = child.id().unwrap() as i32;
        assert!(session.tree().record_group(pid));
        tokio::time::timeout(Duration::from_secs(10), async {
            while !fs::read(other.join("logouts.jsonl")).is_ok_and(|log| log.ends_with(b"\n")) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        let logouts = recorded_logouts(&other);
        assert_eq!(logouts.len(), 1);
        assert_client_environment(&logouts[0], &expected_env);

        write_account_script(work, script.clone());
        let report = session.account().await.unwrap();
        assert_hook_text(&format!("{report:?}"));
        assert_eq!(report, expected);
        eprintln!("{report:?}");
        let reads = account_log(work, "account-reads.jsonl");
        assert_eq!(reads.len(), 3);
        assert_account_client_gone(&reads[2]);
        assert_eq!(unsafe { libc::kill(pid, 0) }, 0);
        assert!(child.try_wait().unwrap().is_none());
        assert!(other_home.join("fixture-login").is_file());
        assert_eq!(unsafe { libc::kill(-pid, libc::SIGKILL) }, 0);
        assert_eq!(child.wait().await.unwrap().signal(), Some(libc::SIGKILL));
        assert!(!work.join("client-started").exists());
        let mut worker = Session::new(linked_worker(&c));
        assert_hook_text(&worker.turn("TEST").await.unwrap().to_string());

        write_account_script(work, script);
        let report = session.account().await.unwrap();
        assert_hook_text(&format!("{report:?}"));
        assert_eq!(report, expected);
        eprintln!("between turns: {report:?}");
        assert_resumed_turn(&mut worker).await;
        assert_default_home(&default_home);
    }
}

#[tokio::test]
async fn v2_account_hook_reports_no_account_without_a_chatgpt_email() {
    let parent = tempfile::tempdir().unwrap();
    let default_home = plant_default_home(parent.path());
    let c = login_config(parent.path());
    prepare(&c).unwrap();
    let mut session = Session::new(c.clone());
    for (answer, cause) in [
        (
            json!({"account":null,"requiresOpenaiAuth":true}),
            "Codex answered with none",
        ),
        (
            json!({"account":null,"requiresOpenaiAuth":false}),
            "Codex answered with none",
        ),
        (
            json!({"account":{"type":"apiKey"},"requiresOpenaiAuth":true}),
            "the login is not a ChatGPT login",
        ),
        (
            json!({"account":{"type":"amazonBedrock","usesCodexManagedCredentials":false},"requiresOpenaiAuth":true}),
            "the login is not a ChatGPT login",
        ),
        (chatgpt(Value::Null), "the ChatGPT login names no email"),
        (chatgpt(json!("")), "the ChatGPT login names no email"),
    ] {
        write_account_script(&c.cwd, json!({"notify":true,"answer":answer}));
        let report = session.account().await.unwrap();
        assert_hook_text(&report.text);
        assert_eq!(
            report,
            AccountReport {
                account: None,
                text: format!("account hook (account/read): no account: {cause}")
            }
        );
        eprintln!("{}", report.text);
    }
    let reads = account_log(&c.cwd, "account-reads.jsonl");
    assert_eq!(reads.len(), 6);
    assert_eq!(reads[0]["entries"], json!([]));
    let home = c.state_dir.as_ref().unwrap().join("codex-home");
    assert_eq!(
        fs::metadata(&home).unwrap().permissions().mode() & 0o777,
        0o700
    );
    assert_default_home(&default_home);
}

#[tokio::test]
async fn v2_account_hook_error_paths_hold_no_canary() {
    let unset = format!("login home ({HOME_VARIABLE}): CONDUIT_HOME is unset");
    let configuration_unset = format!("invalid configuration: {unset}");
    let dotenv = format!("login home ({HOME_VARIABLE}): {DOTENV_REFUSAL}");
    let outside = format!("login home ({HOME_VARIABLE}): the home resolves outside CONDUIT_HOME");
    for (case, changes, expected, reads) in [
        (
            "no-client",
            json!({}),
            missing_client("account hook (start): client did not start").as_str(),
            0,
        ),
        (
            "loop-client",
            json!({}),
            missing_client("account hook (start): client did not start").as_str(),
            0,
        ),
        (
            "no-client-directory",
            json!({}),
            "account hook (start): client did not start: the client directory is gone",
            0,
        ),
        (
            "initialize-exit",
            json!({"initialize":"exit:3"}),
            "account hook (initialize): client exit: status 3",
            1,
        ),
        (
            "initialize-error",
            json!({"initialize":"error"}),
            "account hook (initialize): error answer, code -32600",
            1,
        ),
        (
            "initialize-hang",
            json!({"initialize":"hang"}),
            "account hook (initialize): no answer within 3 seconds",
            1,
        ),
        (
            "read-eof",
            json!({"read":"eof"}),
            "account hook (account/read): EOF before answer",
            1,
        ),
        (
            "read-error",
            json!({"read":"error"}),
            "account hook (account/read): error answer, code -32600",
            1,
        ),
        (
            "read-invalid",
            json!({"read":"invalid"}),
            "account hook (account/read): invalid answer",
            1,
        ),
        (
            "read-wrong-id",
            json!({"read":"wrong-id"}),
            "account hook (account/read): invalid answer",
            1,
        ),
        (
            "read-shape",
            json!({"answer":{"account":{"type":"chatgpt","planType":"plus"},"requiresOpenaiAuth":true}}),
            "account hook (account/read): invalid answer",
            1,
        ),
        (
            "read-hang",
            json!({"read":"hang"}),
            "account hook (account/read): no answer within 3 seconds",
            1,
        ),
        (
            "shared-deadline",
            json!({"delayMs":{"initialize":2000,"read":2000}}),
            "account hook (account/read): no answer within 3 seconds",
            1,
        ),
        (
            "detached-eof",
            json!({"detach":true,"exitOnEof":true}),
            NO_ACCOUNT,
            1,
        ),
        (
            "detached-exit",
            json!({"detach":true,"read":"eof-exit"}),
            "account hook (account/read): client exit: status 0",
            1,
        ),
        ("dotenv", json!({}), &dotenv, 0),
        ("outside-link", json!({}), &outside, 0),
        ("unset", json!({}), &unset, 0),
        ("configuration-unset", json!({}), &configuration_unset, 0),
        ("configuration", json!({}), NO_ACCOUNT, 1),
        ("retired", json!({}), RETIRED_REFUSAL, 0),
    ] {
        let parent = tempfile::tempdir().unwrap();
        let default_home = plant_default_home(parent.path());
        let mut c = login_config(parent.path());
        prepare(&c).unwrap();
        let home = c.state_dir.as_ref().unwrap().join("codex-home");
        let login_home = if case == "outside-link" {
            let elsewhere = parent.path().join("elsewhere");
            symlink(&elsewhere, &home).unwrap();
            elsewhere
        } else {
            home.clone()
        };
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&login_home)
            .unwrap();
        plant_login(&login_home);
        let login_path = login_home.join("fixture-login");
        let login = fs::read(&login_path).unwrap();
        let mut script = json!({"notify":true});
        script
            .as_object_mut()
            .unwrap()
            .extend(changes.as_object().unwrap().clone());
        write_account_script(&c.cwd, script);
        match case {
            "loop-client" => {
                c.program = parent.path().join("loop-client");
                symlink(&c.program, &c.program).unwrap();
            }
            "no-client" => c.program = parent.path().join("missing-client"),
            "no-client-directory" => c.directory = Some(parent.path().join("missing-directory")),
            "dotenv" => fs::write(home.join(".env"), AGENT_DOTENV).unwrap(),
            "unset" => c.state_dir = None,
            "configuration-unset" => {
                c.state_dir = None;
                c.configuration_error = Some(configuration_unset.clone());
            }
            "configuration" => c.configuration_error = Some(
                "invalid configuration: effort (AGENT_EFFORT): expected lowercase ASCII letters"
                    .into(),
            ),
            _ => {}
        }
        let mut session = Session::new(c.clone());
        if case == "retired" {
            let text = session.retire().await.unwrap();
            assert_hook_text(&text);
            assert_eq!(text, RETIRED);
        }
        let result = if matches!(case, "initialize-hang" | "read-hang" | "shared-deadline") {
            session.account_within(Duration::from_secs(3)).await
        } else {
            session.account().await
        };
        let text = if matches!(case, "configuration" | "detached-eof") {
            let report = result.unwrap();
            assert_eq!(
                report,
                AccountReport {
                    account: None,
                    text: expected.into()
                }
            );
            report.text
        } else {
            result.unwrap_err().to_string()
        };
        assert_hook_text(&text);
        assert_eq!(text, expected, "{case}");
        eprintln!("{case}: {text}");
        let logged = account_log(&c.cwd, "account-reads.jsonl");
        assert_eq!(logged.len(), reads, "{case}");
        for read in &logged {
            assert_account_client_gone(read);
        }
        if case.starts_with("detached") {
            if case == "detached-eof" {
                assert!(
                    !c.cwd.join("account-eof").exists(),
                    "detached-eof: the hook closed the app-server's input before its stop"
                );
            }
            assert_detached_child_gone(&c.cwd, case);
        }
        if case == "retired" {
            assert!(entry_names(&home).is_empty());
        } else {
            assert_eq!(fs::read(login_path).unwrap(), login);
        }
        assert_default_home(&default_home);
        assert!(!c.cwd.join("client-started").exists());
    }
}

#[tokio::test]
async fn v2_sign_out_hook_signs_out_and_keeps_the_home() {
    for case in ["success", "exit", "deadline", "dotenv", "retired"] {
        let parent = tempfile::tempdir().unwrap();
        let default_home = plant_default_home(parent.path());
        let c = login_config(parent.path());
        prepare(&c).unwrap();
        let home = c.state_dir.as_ref().unwrap().join("codex-home");
        fs::DirBuilder::new().mode(0o700).create(&home).unwrap();
        fs::create_dir(home.join("nested")).unwrap();
        fs::write(home.join("nested/file"), b"kept").unwrap();
        plant_login(&home);
        let login_path = home.join("fixture-login");
        let login = fs::read(&login_path).unwrap();
        let mut session = Session::new(c.clone());
        let dotenv = format!("login home ({HOME_VARIABLE}): {DOTENV_REFUSAL}");
        let expected = match case {
            "success" => SIGNED_OUT,
            "exit" => {
                fs::write(c.cwd.join("logout-exit"), b"3").unwrap();
                "client logout failed: client exit: status 3"
            }
            "deadline" => {
                fs::write(c.cwd.join("logout-hang"), b"").unwrap();
                "client logout failed: no exit within 3 seconds"
            }
            "dotenv" => {
                fs::write(home.join(".env"), AGENT_DOTENV).unwrap();
                &dotenv
            }
            "retired" => {
                let text = session.retire().await.unwrap();
                assert_hook_text(&text);
                assert_eq!(text, RETIRED);
                RETIRED_REFUSAL
            }
            _ => unreachable!(),
        };
        let result = if case == "deadline" {
            session.sign_out_within(Duration::from_secs(3)).await
        } else {
            session.sign_out().await
        };
        let text = if case == "success" {
            result.unwrap()
        } else {
            result.unwrap_err().to_string()
        };
        assert_hook_text(&text);
        assert_eq!(text, expected, "{case}");
        eprintln!("{case}: {text}");
        let logouts = recorded_logouts(&c.cwd);
        assert_eq!(logouts.len(), usize::from(case != "dotenv"));
        if let Some(logout) = logouts.first() {
            assert_hook_text(&logout.to_string());
            assert_eq!(logout["args"], json!(logout_arguments()));
            assert_eq!(logout["cwd"], json!(c.cwd));
            assert_eq!(logout["entries"], json!(["fixture-login", "nested"]));
            assert_client_environment(logout, &hook_environment(&c, &home));
        }
        if case == "retired" {
            assert!(entry_names(&home).is_empty());
        } else if case != "success" {
            assert_eq!(fs::read(&login_path).unwrap(), login);
        }
        if case == "exit" {
            fs::remove_file(c.cwd.join("logout-exit")).unwrap();
            let text = session.sign_out().await.unwrap();
            assert_hook_text(&text);
            assert_eq!(text, SIGNED_OUT);
            eprintln!("{case} retry: {text}");
            assert_eq!(recorded_logouts(&c.cwd).len(), 2);
        }
        if matches!(case, "success" | "exit") {
            assert_eq!(entry_names(&home), ["nested"]);
            assert_eq!(fs::read(home.join("nested/file")).unwrap(), b"kept");
            assert_eq!(
                fs::metadata(&home).unwrap().permissions().mode() & 0o777,
                0o700
            );
        }
        assert_default_home(&default_home);
        assert!(!c.cwd.join("client-started").exists());
        if case == "success" {
            let mut worker = Session::new(linked_worker(&c));
            assert_hook_text(&worker.turn("TEST").await.unwrap().to_string());
            assert!(c.cwd.join("client-started").is_file());

            plant_login(&home);
            let text = session.sign_out().await.unwrap();
            assert_hook_text(&text);
            assert_eq!(text, SIGNED_OUT);
            eprintln!("between turns: {text}");
            assert_eq!(entry_names(&home), ["auth.json", "nested"]);
            assert_eq!(recorded_logouts(&c.cwd).len(), 2);
            assert_resumed_turn(&mut worker).await;
            assert_default_home(&default_home);
        }
    }
}

#[tokio::test]
async fn v2_account_and_sign_out_tools_through_the_wrapper() {
    use rmcp::{
        ClientLifecycleMode, ClientServiceExt,
        model::{CallToolRequestParams, ProtocolVersion},
    };

    let call = |name: &str, arguments: Value| -> CallToolRequestParams {
        serde_json::from_value(json!({"name":name,"arguments":arguments})).unwrap()
    };
    let parent = tempfile::tempdir().unwrap();
    let default_home = plant_default_home(parent.path());
    let c = login_config(parent.path());
    let mut command = tokio::process::Command::new(binary());
    command
        .args([
            "--client-program",
            env!("CARGO_BIN_EXE_scripted-client"),
            "--login-resource",
        ])
        .env_clear()
        .envs(&c.env)
        .env("AGENT_ACCOUNT_SERVICES", "false")
        .current_dir(&c.cwd)
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let state = c.state_dir.as_ref().unwrap();
    let home = state.join("codex-home");
    fs::DirBuilder::new().mode(0o700).create(&home).unwrap();
    plant_login(&home);
    fs::write(home.join("auth.json"), []).unwrap();
    command
        .env("AGENT_TURN_DEADLINE_SECONDS", "60")
        .env("CONDUIT_HOME", state)
        .env(HOME_VARIABLE, parent.path().join("elsewhere"));
    let mut child = command.spawn().unwrap();
    let transport = (child.stdout.take().unwrap(), child.stdin.take().unwrap());
    let service = {
        let lifecycle = ClientLifecycleMode::Discover {
            preferred_versions: vec![ProtocolVersion::V_2026_07_28],
        };
        ().serve_with_lifecycle(transport, lifecycle).await.unwrap()
    };
    let tools = service.list_all_tools().await.unwrap();
    let names: Vec<_> = tools.iter().map(|tool| tool.name.as_ref()).collect();
    let expected_names = ["retire", "account", "sign-out", "sign-in"];
    assert_eq!(names, expected_names);
    for name in ["account", "sign-out"] {
        let arguments = json!({"extra":true});
        let error = service.call_tool(call(name, arguments)).await.unwrap_err();
        assert_hook_text(&error.to_string());
    }

    for (script, text, content) in [
        (
            json!({"notify":true,"answer":chatgpt(json!(EXPECTED_ACCOUNT))}),
            ACCOUNT_REPORTED,
            Some(json!({"modelAccount":EXPECTED_ACCOUNT})),
        ),
        (
            json!({"notify":true}),
            NO_ACCOUNT,
            Some(json!({"modelAccount":null})),
        ),
        (
            json!({"notify":true,"read":"error"}),
            "account hook (account/read): error answer, code -32600",
            None,
        ),
    ] {
        write_account_script(&c.cwd, script);
        let result = service.call_tool(call("account", json!({}))).await.unwrap();
        let result = serde_json::to_value(result).unwrap();
        assert_hook_text(&result.to_string());
        let mut expected = json!({"isError":content.is_none(),"resultType":"complete","content":[{"type":"text","text":text}]});
        if let Some(content) = content {
            expected["structuredContent"] = content;
        }
        assert_eq!(result, expected);
        eprintln!("{result}");
    }
    let result = service
        .call_tool(call("sign-out", json!({})))
        .await
        .unwrap();
    let result = serde_json::to_value(result).unwrap();
    assert_hook_text(&result.to_string());
    assert_eq!(
        result,
        json!({"isError":false,"resultType":"complete","content":[{"type":"text","text":SIGNED_OUT}]})
    );
    let reads = account_log(&c.cwd, "account-reads.jsonl");
    let logouts = recorded_logouts(&c.cwd);
    assert_eq!(reads.len(), 3);
    assert_eq!(logouts.len(), 1);
    let canonical_home = json!(home.canonicalize().unwrap());
    for log in reads.iter().chain(&logouts) {
        assert_eq!(log["environment"][HOME_VARIABLE], canonical_home);
    }
    assert!(!home.join("fixture-login").exists());
    assert_default_home(&default_home);
    service.cancel().await.unwrap();
    let output = child.wait_with_output().await.unwrap();
    assert!(output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_hook_text(&stderr);
    for synthetic in [
        "synthetic-test-token",
        "synthetic-anthropic-key",
        "synthetic-openai-key",
    ] {
        assert!(!stderr.contains(synthetic));
    }
}

#[tokio::test]
async fn v2_client_home_refusals_start_no_client() {
    for (case, cause) in [
        ("unset", "CONDUIT_HOME is unset"),
        ("missing", "CONDUIT_HOME is not an existing directory"),
        ("file", "the home is not a directory"),
        ("default-link", "the home resolves outside CONDUIT_HOME"),
        ("outside-link", "the home resolves outside CONDUIT_HOME"),
        ("dangling-link", "the home is not a directory"),
        (
            "non-unicode",
            "the canonical home path is not valid Unicode",
        ),
        ("replaced", "the home resolves outside CONDUIT_HOME"),
        ("dotenv-file", DOTENV_REFUSAL),
        ("dotenv-link", DOTENV_REFUSAL),
    ] {
        if CLAUDE && matches!(case, "non-unicode" | "replaced" | "dotenv-link") {
            continue;
        }
        let parent = tempfile::tempdir().unwrap();
        let default_home = plant_default_home(parent.path());
        let mut c = worker_config(parent.path(), false);
        let home = c.state_dir.as_ref().unwrap().join(HOME_NAME);
        let dotenv = home.join(".env");
        match case {
            "unset" => c.state_dir = None,
            "missing" => c.state_dir = Some(parent.path().join("missing")),
            "file" => fs::write(&home, "regular file").unwrap(),
            "default-link" => symlink(&default_home, &home).unwrap(),
            "outside-link" => {
                let elsewhere = parent.path().join("elsewhere");
                fs::create_dir(&elsewhere).unwrap();
                symlink(elsewhere, &home).unwrap();
            }
            "dangling-link" => symlink(parent.path().join("missing"), &home).unwrap(),
            "non-unicode" => {
                let name = std::ffi::OsStr::from_bytes(b"non-unicode-\xff");
                let target = home.with_file_name(name);
                if let Err(error) = fs::create_dir(&target) {
                    // macOS can reject non-Unicode names with EPERM, EINVAL, or EILSEQ.
                    if cfg!(target_os = "macos")
                        && matches!(error.raw_os_error(), Some(1 | 22 | 92))
                    {
                        eprintln!(
                            "non-Unicode client home case skipped: filesystem rejected the test name"
                        );
                        continue;
                    }
                    panic!("could not create non-Unicode test directory: {error}");
                }
                symlink(target, &home).unwrap();
                assert!(home.canonicalize().unwrap().to_str().is_none());
            }
            "dotenv-file" | "dotenv-link" => {
                fs::create_dir(&home).unwrap();
                if case == "dotenv-file" {
                    fs::write(&dotenv, AGENT_DOTENV).unwrap();
                } else {
                    symlink(home.join("missing"), &dotenv).unwrap();
                }
            }
            "replaced" => {}
            _ => unreachable!(),
        }
        prepare(&c).unwrap();
        let mut session = Session::new(c.clone());
        if CLAUDE && case == "dotenv-file" {
            let reply = session.turn("HOME").await.unwrap();
            let evidence: Value = serde_json::from_str(reply["text"].as_str().unwrap()).unwrap();
            assert_eq!(evidence["home"], json!(home.canonicalize().unwrap()));
            assert_eq!(evidence["dotenv"], json!([]));
            assert_default_home(&default_home);
        } else {
            let turn = if case == "replaced" {
                session.turn("HOME").await.unwrap();
                fs::remove_file(c.cwd.join("client-started")).unwrap();
                fs::rename(&home, home.with_file_name("previous-home")).unwrap();
                symlink(&default_home, &home).unwrap();
                2
            } else {
                1
            };
            assert_home_refusal(&mut session, turn, cause, &c, &default_home).await;
        }
        if case == "dotenv-file" {
            assert_eq!(fs::read(dotenv).unwrap(), AGENT_DOTENV.as_bytes());
        } else if case == "dotenv-link" {
            assert_eq!(fs::read_link(dotenv).unwrap(), home.join("missing"));
        }
        session.shutdown().await;
    }
}

static LOGIN_PORT: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn browser_login() -> StatedLogin {
    stated_logins()
        .into_iter()
        .find(|login| login.name == BROWSER_LOGIN)
        .unwrap()
}

fn login_redirect(login: &StatedLogin, port: u16) -> String {
    format!(
        "http://{}:{port}{}",
        login.host.as_deref().unwrap(),
        login.path.as_deref().unwrap(),
    )
}

fn login_url(login: &StatedLogin, redirect: &str) -> reqwest::Url {
    let mut url = reqwest::Url::parse(&login.authorization).unwrap();
    url.query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", &login.client_id)
        .append_pair("redirect_uri", redirect)
        .append_pair(
            "code_challenge",
            "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQ",
        )
        .append_pair("code_challenge_method", "S256")
        .append_pair("state", "fixture-state-0123456789abcdef");
    url
}

fn assert_login_text(text: &str) {
    assert_hook_text(text);
    assert!(!text.contains("canary.invalid"));
}

fn write_login_script(work: &Path, script: Value) {
    fs::write(work.join("login-script.json"), script.to_string()).unwrap();
}

fn login_pid(log: &Value) -> i32 {
    let pid = i32::try_from(log["pid"].as_i64().unwrap()).unwrap();
    assert!(pid > 0);
    pid
}

async fn wait_for_login_exit(pid: i32) {
    tokio::time::timeout(Duration::from_secs(2), async {
        while unsafe { libc::kill(pid, 0) } != -1 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the scripted login outlived its stop");
}

fn retry_login(state: &str) -> SignInCall {
    SignInCall {
        request_state: Some(state.into()),
        ..Default::default()
    }
}

async fn poll_login(session: &mut Session, state: &str, work: &Path) -> anyhow::Result<SignIn> {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            write_login_script(work, json!({}));
            let result = session.sign_in(retry_login(state)).await;
            assert_login_text(&format!("{result:?}"));
            if !matches!(&result, Ok(SignIn::Text(text)) if text == LOGIN_WAITING) {
                return result;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("the login retry never reported an exit")
}

async fn assert_browser_start(session: &mut Session, work: &Path, call: SignInCall) -> String {
    write_login_script(work, json!({}));
    let result = session.sign_in(call).await.expect("browser sign-in failed");
    assert_login_text(&format!("{result:?}"));
    let SignIn::Url { url, request_state } = result else {
        panic!("expected a URL request");
    };
    let login = browser_login();
    let expected = login_url(&login, &login_redirect(&login, login.ports[0]));
    assert!(
        url == expected.as_str(),
        "relayed URL differs from the scripted login"
    );
    assert!(request_state.starts_with("agent-codex-login-"));
    eprintln!("browser login returned URL and request state");
    request_state
}

#[tokio::test]
async fn v2_stated_logins_match_the_type() {
    let _port = LOGIN_PORT.lock().await;
    let logins = stated_logins();
    assert_eq!(logins.len(), 2);
    let browser = &logins[0];
    let device = &logins[1];
    assert_eq!(browser.name, BROWSER_LOGIN);
    assert_eq!(browser.kind, "redirect");
    assert_eq!(browser.carried, Some(false));
    assert_eq!(browser.ports.len(), 2);
    assert!(browser.host.is_some() && browser.path.is_some() && browser.issuer.is_some());
    assert_eq!(device.name, DEVICE_LOGIN);
    assert_eq!(device.kind, "device");
    assert!(device.host.is_none() && device.path.is_none() && device.issuer.is_none());
    assert!(device.ports.is_empty() && device.carried.is_none());
    for login in &logins {
        assert!(login.authorization.starts_with("https://") && !login.client_id.is_empty());
    }
    let contracts = include_str!("../contracts.yaml");
    let [first, second] = browser.ports.as_slice() else {
        unreachable!();
    };
    let declaration = format!("ports: [{first}, {second}]");
    assert!(parse_stated_logins(contracts).is_some());
    let obsolete = contracts.replacen("modelAccount: /modelAccount", "modelAccount: /account", 1);
    assert!(parse_stated_logins(&obsolete).is_none());
    for malformed in [
        "ports: []".into(),
        format!("ports: [{first}]"),
        format!("ports: [{first}, {second}, {first}]"),
        format!("ports: [{first}, other]"),
    ] {
        assert!(parse_stated_logins(&contracts.replacen(&declaration, &malformed, 1)).is_none());
    }
    let host = browser.host.as_deref().unwrap();
    let stated_host = format!("host: {host}, ports: [");
    assert!(contracts.contains(&stated_host));
    for malformed in [
        "host: , ports: [".into(),
        format!("host: {host}, extra: x, ports: ["),
    ] {
        assert!(parse_stated_logins(&contracts.replacen(&stated_host, &malformed, 1)).is_none());
    }

    let redirect = login_redirect(browser, browser.ports[0]);
    let url = login_url(browser, &redirect);
    assert!(redirect_url_matches(browser, url.as_str()));
    let fallback = login_url(browser, &login_redirect(browser, browser.ports[1]));
    assert!(redirect_url_matches(browser, fallback.as_str()));
    assert!(!redirect_url_matches(device, url.as_str()));

    let mut cli_url = url.clone();
    cli_url
        .query_pairs_mut()
        .append_pair(
            "scope",
            "openid profile email offline_access api.connectors.read api.connectors.invoke",
        )
        .append_pair("id_token_add_organizations", "true")
        .append_pair("codex_cli_simplified_flow", "true")
        .append_pair("originator", "codex_cli_rs");
    assert!(redirect_url_matches(browser, cli_url.as_str()));

    let reject = |text: &str| assert!(!redirect_url_matches(browser, text));
    reject(&url.as_str().replacen("https://", "http://", 1));
    reject(&format!("{url}#x"));
    reject(
        &url.as_str()
            .replacen("https://", &format!("https://user{}", char::from(0x40)), 1),
    );
    reject(
        &url.as_str()
            .replacen("https://", &format!("https://{}", char::from(0x40)), 1),
    );
    for separators in ["/\\", "\\/", "//\\", "/\\/"] {
        let prefix = format!("https:{separators}{}", char::from(0x40));
        reject(&url.as_str().replacen("https://", &prefix, 1));
    }
    // A normalized path can also conceal text that would survive in the relayed original.
    reject(&format!(
        "{}/sentinel/..{}?{}",
        url.origin().ascii_serialization(),
        url.path(),
        url.query().unwrap()
    ));
    let mut other_path = url.clone();
    other_path.set_path(&format!("{}x", url.path()));
    reject(other_path.as_str());

    let changed = |name: &str, value: &str| {
        let mut changed = url.clone();
        changed
            .query_pairs_mut()
            .clear()
            .extend_pairs(url.query_pairs().map(|(key, old)| {
                let value = if key == name { value.into() } else { old };
                (key, value)
            }));
        reject(changed.as_str());
    };
    for (name, value) in [
        ("client_id", "other-client"),
        ("response_type", "token"),
        ("code_challenge_method", "plain"),
        (
            "code_challenge",
            "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOP",
        ),
        (
            "code_challenge",
            "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOP+",
        ),
        ("state", "123456789012345678901"),
        ("state", "fixture-state-0123456789abcde/"),
    ] {
        changed(name, value);
    }
    reject(&format!("{url}&state=another-fixture-state-abcdef"));
    for (name, value) in [
        ("access_token", "sentinel-token"),
        ("login_hint", "sentinel-person"),
        ("scope", "openid sentinel-claim"),
        ("originator", "sentinel-caller"),
        ("id_token_add_organizations", "sentinel-value"),
        ("codex_cli_simplified_flow", "sentinel-value"),
    ] {
        let mut with_extra = url.clone();
        with_extra.query_pairs_mut().append_pair(name, value);
        reject(with_extra.as_str());
    }
    for changed_redirect in [
        redirect.replacen(browser.host.as_deref().unwrap(), "elsewhere.invalid", 1),
        login_redirect(browser, browser.ports[0] + 1),
        format!("{redirect}x"),
        format!("{redirect}?x=1"),
        format!("{redirect}#x"),
        redirect.replacen("http://", "https://", 1),
        redirect.replacen("http://", &format!("http://user{}", char::from(0x40)), 1),
    ] {
        changed("redirect_uri", &changed_redirect);
    }
    for separators in ["//", "/\\", "\\/", "//\\", "/\\/"] {
        let prefix = format!("http:{separators}{}", char::from(0x40));
        changed("redirect_uri", &redirect.replacen("http://", &prefix, 1));
    }
    reject(
        "https://canary.invalid/authorize?client_id=sentinel-canary&state=sentinel-canary-state",
    );
    eprintln!("both stated ports passed the URL check and every altered URL was refused");
}

#[tokio::test]
async fn v2_sign_in_hook_starts_the_browser_login() {
    let _port = LOGIN_PORT.lock().await;
    for named_directory in [false, true] {
        let parent = tempfile::tempdir().unwrap();
        let default_home = plant_default_home(parent.path());
        let mut c = login_config(parent.path());
        if named_directory {
            let project = parent.path().join("project");
            fs::create_dir(&project).unwrap();
            c.directory = Some(project.canonicalize().unwrap());
        }
        prepare(&c).unwrap();
        let work = c.directory.as_ref().unwrap_or(&c.cwd);
        let home = c.state_dir.as_ref().unwrap().join("codex-home");
        fs::DirBuilder::new().mode(0o700).create(&home).unwrap();
        plant_login(&home);
        let mut session = Session::new(c.clone());

        let first = assert_browser_start(&mut session, work, SignInCall::default()).await;
        let log = account_log(work, "logins.jsonl");
        assert_eq!(log.len(), 1);
        assert_eq!(
            log[0]["args"],
            json!(["login", "-c", "cli_auth_credentials_store=\"file\""])
        );
        assert_client_environment(&log[0], &hook_environment(&c, &home));
        assert_eq!(log[0]["home"], json!(home.canonicalize().unwrap()));
        assert_eq!(log[0]["cwd"], json!(work));
        assert_eq!(log[0]["entries"], json!(["fixture-login"]));
        let pid = login_pid(&log[0]);
        assert_eq!(unsafe { libc::kill(pid, 0) }, 0);

        write_login_script(work, json!({}));
        let SignIn::Text(waiting) = session.sign_in(retry_login(&first)).await.unwrap() else {
            panic!("expected a waiting text");
        };
        assert_login_text(&waiting);
        assert_eq!(waiting, LOGIN_WAITING);
        eprintln!("{waiting}");

        let second = assert_browser_start(&mut session, work, SignInCall::default()).await;
        assert_ne!(first, second);
        wait_for_login_exit(pid).await;
        write_login_script(work, json!({}));
        let stale = session
            .sign_in(retry_login(&first))
            .await
            .unwrap_err()
            .to_string();
        assert_login_text(&stale);
        assert_eq!(stale, STATE_UNKNOWN);
        eprintln!("{stale}");

        let asked = SignInCall {
            login: Some(json!({"name":"browser"})),
            ..Default::default()
        };
        let third = assert_browser_start(&mut session, work, asked).await;
        assert_ne!(second, third);
        let log = account_log(work, "logins.jsonl");
        assert_eq!(log.len(), 3);
        wait_for_login_exit(login_pid(&log[1])).await;
        let detached = if named_directory {
            fs::write(work.join("login-detach"), "").unwrap();
            let marker = work.join("login-detached");
            wait_for(&marker).await;
            let pid: i32 = fs::read_to_string(marker).unwrap().parse().unwrap();
            assert!(pid > 1);
            assert_eq!(unsafe { libc::getpgid(pid) }, pid);
            // Allow the tracker to sample the descendant while its parent is still alive.
            tokio::time::sleep(Duration::from_millis(600)).await;
            Some(pid)
        } else {
            None
        };
        fs::write(work.join("login-finish"), "").unwrap();
        wait_for_login_exit(login_pid(&log[2])).await;
        let ended = poll_login(&mut session, &third, work).await.unwrap();
        assert_eq!(ended, SignIn::Text(LOGIN_ENDED.into()));
        eprintln!("{LOGIN_ENDED}");
        if let Some(pid) = detached {
            wait_for_login_exit(pid).await;
            eprintln!("login cleanup stopped the descendant started after URL relay");
            fs::remove_file(work.join("login-detach")).unwrap();
        }
        // A sign-in refused before its client starts keeps the ended login's outcome.
        let listener =
            std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, browser_login().ports[0]))
                .unwrap();
        let refused = session
            .sign_in(SignInCall::default())
            .await
            .unwrap_err()
            .to_string();
        drop(listener);
        assert!(refused.contains("LGN-004"), "{refused}");
        let kept = poll_login(&mut session, &third, work).await.unwrap();
        assert_eq!(kept, SignIn::Text(LOGIN_ENDED.into()));
        eprintln!("an ended login kept its outcome through a refused sign-in");
        assert_eq!(
            fs::read(home.join("fixture-login")).unwrap(),
            b"fixture-signed-in"
        );
        assert_default_home(&default_home);
        assert!(!work.join("client-started").exists());

        fs::remove_file(work.join("login-finish")).unwrap();
        fs::write(work.join("login-exit"), "3").unwrap();
        let fourth = assert_browser_start(&mut session, work, SignInCall::default()).await;
        fs::write(work.join("login-finish"), "").unwrap();
        let error = poll_login(&mut session, &fourth, work)
            .await
            .unwrap_err()
            .to_string();
        assert_login_text(&error);
        assert_eq!(
            error,
            "sign-in hook (browser): the browser login ended: client exit: status 3"
        );
        eprintln!("{error}");

        let mut worker = Session::new(linked_worker(&c));
        let reply = worker.turn("TEST").await.unwrap();
        assert_login_text(&reply.to_string());
        eprintln!("turn succeeded after the login exited");
        session.shutdown().await;
    }
}

#[tokio::test]
async fn v2_sign_in_hook_refusals_hold_no_canary() {
    let _port = LOGIN_PORT.lock().await;
    let port = browser_login().ports[0];
    let port_error = format!(
        "sign-in hook (browser): LGN-004: the client cannot bind its login port {port} on this machine's loopback: it is in use or not available"
    );
    let dotenv = format!("login home (CODEX_HOME): {DOTENV_REFUSAL}");
    let deadline_text = "sign-in hook (browser): no login URL within 3 seconds";
    for (case, expected, count) in [
        ("device", DEVICE_REFUSAL, 0),
        ("unknown", LOGIN_UNKNOWN, 0),
        ("malformed", LOGIN_UNKNOWN, 0),
        ("return", RETURN_REFUSAL, 0),
        ("stale-state", STATE_UNKNOWN, 0),
        ("port", &port_error, 0),
        (
            "exit",
            "sign-in hook (browser): no login URL: client exit: status 3",
            1,
        ),
        ("hang", deadline_text, 1),
        ("canary-only", deadline_text, 1),
        (
            "no-client",
            missing_client("sign-in hook (start): client did not start").as_str(),
            0,
        ),
        (
            "no-client-directory",
            "sign-in hook (start): client did not start: the client directory is gone",
            0,
        ),
        ("dotenv", &dotenv, 0),
        ("unset", "login home (CODEX_HOME): CONDUIT_HOME is unset", 0),
        ("retired", RETIRED_REFUSAL, 0),
    ] {
        let parent = tempfile::tempdir().unwrap();
        let default_home = plant_default_home(parent.path());
        let mut c = login_config(parent.path());
        prepare(&c).unwrap();
        let home = c.state_dir.as_ref().unwrap().join("codex-home");
        fs::DirBuilder::new().mode(0o700).create(&home).unwrap();
        plant_login(&home);
        let login_path = home.join("fixture-login");
        let original = fs::read(&login_path).unwrap();

        let mut call = SignInCall::default();
        let mut script = json!({});
        let mut listener = None;
        match case {
            "device" => call.login = Some(json!({"name":"device"})),
            "unknown" => call.login = Some(json!({"name":"other"})),
            "malformed" => call.login = Some(json!("browser")),
            "return" => call.returned = true,
            "stale-state" => call = retry_login("agent-codex-login-1-1"),
            "port" => {
                listener = Some(
                    std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port)).unwrap(),
                )
            }
            "exit" => script = json!({"behavior":"exit:3"}),
            "hang" | "canary-only" => script = json!({"behavior":case}),
            "no-client" => c.program = parent.path().join("missing-client"),
            "no-client-directory" => c.directory = Some(parent.path().join("missing-directory")),
            "dotenv" => fs::write(home.join(".env"), AGENT_DOTENV).unwrap(),
            "unset" => c.state_dir = None,
            _ => {}
        }
        write_login_script(&c.cwd, script);
        let mut session = Session::new(c.clone());
        if case == "retired" {
            let retired = session.retire().await.unwrap();
            assert_login_text(&retired);
            assert_eq!(retired, RETIRED);
        }
        let result = if matches!(case, "hang" | "canary-only") {
            session.sign_in_within(call, Duration::from_secs(3)).await
        } else {
            session.sign_in(call).await
        };
        drop(listener);
        let error = result.expect_err("expected a sign-in refusal").to_string();
        assert_login_text(&error);
        if matches!(case, "return" | "stale-state") {
            assert_eq!(error, expected, "{case}");
        } else {
            assert!(error.contains("LGN-004"), "{case}");
            if expected.contains("LGN-004") {
                assert_eq!(error, expected, "{case}");
            } else {
                assert_eq!(error, format!("{expected} (LGN-004)"), "{case}");
            }
        }
        eprintln!("{case}: {error}");

        let log = account_log(&c.cwd, "logins.jsonl");
        assert_eq!(log.len(), count, "{case}");
        for entry in &log {
            assert_account_client_gone(entry);
        }
        if case == "retired" {
            assert!(entry_names(&home).is_empty());
        } else {
            assert!(fs::read(login_path).unwrap() == original);
        }
        assert_default_home(&default_home);
        assert!(!c.cwd.join("client-started").exists());
    }
}

#[test]
fn v2_sign_in_login_limit_fits_the_controller_wait() {
    assert!(LOGIN_LIMIT <= Duration::from_secs(600));
}

#[tokio::test]
async fn v2_sign_in_retry_after_retirement_keeps_its_text() {
    let parent = tempfile::tempdir().unwrap();
    let c = login_config(parent.path());
    prepare(&c).unwrap();
    let mut session = Session::new(c);
    assert_eq!(session.retire().await.unwrap(), RETIRED);
    let retry = session
        .sign_in(retry_login("agent-codex-login-1-1"))
        .await
        .unwrap_err()
        .to_string();
    assert_eq!(retry, RETIRED_REFUSAL);
    let returned = session
        .sign_in(SignInCall {
            returned: true,
            ..Default::default()
        })
        .await
        .unwrap_err()
        .to_string();
    assert_eq!(returned, RETIRED_REFUSAL);
}

#[tokio::test]
async fn v2_sign_in_alone_adds_pnd_010_to_shared_refusals() {
    for refused_configuration in [true, false] {
        let parent = tempfile::tempdir().unwrap();
        let mut c = login_config(parent.path());
        let expected = if refused_configuration {
            let error = format!(
                "invalid configuration: login home ({HOME_VARIABLE}): CONDUIT_HOME is unset"
            );
            c.state_dir = None;
            c.configuration_error = Some(error.clone());
            error
        } else {
            let outside = parent.path().join("outside");
            fs::create_dir(&outside).unwrap();
            symlink(&outside, c.state_dir.as_ref().unwrap().join("codex-home")).unwrap();
            format!("login home ({HOME_VARIABLE}): the home resolves outside CONDUIT_HOME")
        };
        let mut wc = c.clone();
        wc.mode = agent_adapter::Mode::SharedLoginAgent;
        wc.login_directory = Some(history_login(parent.path()));
        let mut session = Session::new(c);
        let sign_in = session
            .sign_in(SignInCall::default())
            .await
            .unwrap_err()
            .to_string();
        assert_eq!(sign_in, format!("{expected} (LGN-004)"));
        assert_eq!(session.account().await.unwrap_err().to_string(), expected);

        let expected = expected.replace("login home", "client home");
        if refused_configuration {
            wc.configuration_error = Some(expected.clone());
        } else {
            symlink(
                parent.path().join("outside"),
                wc.state_dir.as_ref().unwrap().join(HOME_NAME),
            )
            .unwrap();
        }
        let error = Session::new(wc).turn("HOME").await.unwrap_err();
        if refused_configuration {
            assert_eq!(error.to_string(), expected);
        } else {
            let failure = error.downcast_ref::<FailedTurn>().unwrap();
            assert_eq!(failure.cause, expected);
            assert!(!error.to_string().contains("LGN-004"));
        }
    }
}

#[tokio::test]
async fn v2_sign_in_tool_through_the_wrapper() {
    use rmcp::{
        ClientLifecycleMode, ClientServiceExt,
        model::{CallToolRequestParams, CallToolResponse, ProtocolVersion},
    };
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    let _port = LOGIN_PORT.lock().await;
    let call = |arguments: Value| -> CallToolRequestParams {
        serde_json::from_value(json!({"name":"sign-in","arguments":arguments})).unwrap()
    };
    for failure_probes in [false, true] {
        let parent = tempfile::tempdir().unwrap();
        let default_home = plant_default_home(parent.path());
        let c = login_config(parent.path());
        prepare(&c).unwrap();
        let mut command = tokio::process::Command::new(binary());
        command
            .args([
                "--client-program",
                env!("CARGO_BIN_EXE_scripted-client"),
                "--login-resource",
            ])
            .env_clear()
            .envs(&c.env)
            .env("AGENT_ACCOUNT_SERVICES", "false")
            .current_dir(&c.cwd)
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let state = c.state_dir.as_ref().unwrap();
        let home = state.join("codex-home");
        fs::DirBuilder::new().mode(0o700).create(&home).unwrap();
        plant_login(&home);
        command
            .env("AGENT_TURN_DEADLINE_SECONDS", "60")
            .env("CONDUIT_HOME", state)
            .env(HOME_VARIABLE, parent.path().join("elsewhere"));
        let mut child = command.spawn().unwrap();
        let mut stdout = BufReader::new(child.stdout.take().unwrap());
        let (reader, mut relay) = tokio::io::duplex(8192);
        let capture = tokio::spawn(async move {
            let mut wire = Vec::new();
            loop {
                let offset = wire.len();
                if stdout.read_until(b'\n', &mut wire).await.unwrap() == 0 {
                    return wire;
                }
                // Keep draining stdout after the rmcp client disconnects.
                let _ = relay.write_all(&wire[offset..]).await;
            }
        });
        let transport = (reader, child.stdin.take().unwrap());
        let service = {
            let lifecycle = ClientLifecycleMode::Discover {
                preferred_versions: vec![ProtocolVersion::V_2026_07_28],
            };
            ().serve_with_lifecycle(transport, lifecycle).await.unwrap()
        };
        let tools = service.list_all_tools().await.unwrap();
        let names: Vec<_> = tools.iter().map(|tool| tool.name.as_ref()).collect();
        let expected = ["retire", "account", "sign-out", "sign-in"];
        assert_eq!(names, expected);

        write_login_script(&c.cwd, json!({}));
        let invalid = json!({"extra":true});
        let error = service
            .call_tool_once(call(invalid))
            .await
            .unwrap_err()
            .to_string();
        assert_login_text(&error);
        eprintln!("{error}");
        let mut pid = None;
        let mut expected_input = None;
        if failure_probes {
            for (behavior, text) in [
                (
                    "exit:3",
                    "sign-in hook (browser): no login URL: client exit: status 3 (LGN-004)"
                        .to_owned(),
                ),
                (
                    "canary-only",
                    format!(
                        "sign-in hook (browser): no login URL within {} seconds (LGN-004)",
                        LOGIN_URL_DEADLINE.as_secs()
                    ),
                ),
            ] {
                write_login_script(&c.cwd, json!({"behavior":behavior}));
                let response = tokio::time::timeout(
                    LOGIN_URL_DEADLINE + Duration::from_secs(10),
                    service.call_tool_once(call(json!({}))),
                )
                .await
                .unwrap()
                .unwrap();
                let CallToolResponse::Complete(result) = response else {
                    panic!("expected a complete sign-in failure");
                };
                let result = serde_json::to_value(result).unwrap();
                assert_login_text(&result.to_string());
                assert_eq!(
                    result,
                    json!({"isError":true,"resultType":"complete","content":[{"type":"text","text":text}]})
                );
                eprintln!("{text}");
            }
            let log = account_log(&c.cwd, "logins.jsonl");
            assert_eq!(log.len(), 2);
            for login in &log {
                wait_for_login_exit(login_pid(login)).await;
            }
        } else {
            write_login_script(&c.cwd, json!({}));
            let CallToolResponse::InputRequired(result) =
                service.call_tool_once(call(json!({}))).await.unwrap()
            else {
                panic!("sign-in did not require URL input");
            };
            let result = serde_json::to_value(result).unwrap();
            let wire = result.to_string();
            assert_login_text(&wire);
            let state = result["requestState"].as_str().unwrap();
            assert!(state.starts_with("agent-codex-login-"));
            let login = browser_login();
            let url = login_url(&login, &login_redirect(&login, login.ports[0]));
            expected_input = Some(json!({
                "resultType":"input_required",
                "inputRequests":{"sign-in":{"method":"elicitation/create","params":{
                    "mode":"url","message":LOGIN_MESSAGE,"url":url.as_str(),"elicitationId":"sign-in"
                }}},
                "requestState":state,
            }));
            eprintln!("sign-in returned input_required with URL and request state");
            let calls = [
                (
                    call(json!({})).with_request_state(state),
                    false,
                    LOGIN_WAITING,
                ),
                (
                    serde_json::from_value(json!({
                        "name":"sign-in","arguments":{},"_meta":{
                            "io.github.shrav-k.conduit/signInLogin":{"name":"device"}
                        }
                    }))
                    .unwrap(),
                    true,
                    DEVICE_REFUSAL,
                ),
                (
                    serde_json::from_value(json!({
                        "name":"sign-in","arguments":{},"_meta":{
                            "io.github.shrav-k.conduit/signInReturn":{
                                "value":"http://sentinel-return.invalid/?code=sentinel-code"
                            }
                        }
                    }))
                    .unwrap(),
                    true,
                    RETURN_REFUSAL,
                ),
            ];
            for (request, is_error, text) in calls {
                write_login_script(&c.cwd, json!({}));
                let CallToolResponse::Complete(result) =
                    service.call_tool_once(request).await.unwrap()
                else {
                    panic!("expected a complete sign-in response");
                };
                let result = serde_json::to_value(result).unwrap();
                assert_login_text(&result.to_string());
                assert_eq!(
                    result,
                    json!({"isError":is_error,"resultType":"complete","content":[{"type":"text","text":text}]})
                );
                eprintln!("{result}");
            }
            let log = account_log(&c.cwd, "logins.jsonl");
            assert_eq!(log.len(), 1);
            pid = Some(login_pid(&log[0]));
        }

        service.cancel().await.unwrap();
        let output = child.wait_with_output().await.unwrap();
        assert!(output.status.success());
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_login_text(&stderr);
        let wire = String::from_utf8(capture.await.unwrap()).unwrap();
        assert_login_text(&wire);
        let results: Vec<Value> = wire
            .lines()
            .map(|line| {
                serde_json::from_str::<Value>(line)
                    .unwrap_or_else(|_| panic!("invalid JSON-RPC output"))
            })
            .map(|mut message| message["result"].take())
            .collect();
        let mut inputs = results
            .iter()
            .filter(|result| result["resultType"] == "input_required");
        assert!(
            inputs.next() == expected_input.as_ref(),
            "unexpected raw input-required result"
        );
        assert!(inputs.next().is_none(), "extra input-required result");
        // The complete sign-in replies, as written, hold no member but these three.
        let completes: Vec<_> = results
            .iter()
            .filter(|result| {
                result["resultType"] == "complete"
                    && result["content"][0]["text"]
                        .as_str()
                        .is_some_and(|text| text.starts_with("sign-in hook"))
            })
            .collect();
        let expected_completes = if failure_probes { 2 } else { 3 };
        assert_eq!(completes.len(), expected_completes);
        for result in completes {
            let keys: Vec<_> = result
                .as_object()
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect();
            assert_eq!(keys, ["content", "isError", "resultType"], "{result}");
        }
        for canary in [
            "synthetic-test-token",
            "synthetic-anthropic-key",
            "synthetic-openai-key",
        ] {
            assert!(!stderr.contains(canary));
            assert!(!wire.contains(canary));
        }
        if let Some(pid) = pid {
            wait_for_login_exit(pid).await;
        }
        assert_default_home(&default_home);
        assert_no_return_canary_in_files(parent.path());
    }
}

fn assert_no_return_canary_in_files(dir: &Path) {
    for entry in fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let kind = entry.file_type().unwrap();
        if kind.is_dir() {
            assert_no_return_canary_in_files(&entry.path());
        } else if kind.is_file() {
            let bytes = fs::read(entry.path()).unwrap();
            for canary in [b"sentinel-return".as_slice(), b"sentinel-code"] {
                assert!(!bytes.windows(canary.len()).any(|window| window == canary));
            }
        }
    }
}

#[tokio::test]
async fn v2_refresh_override_reaches_only_the_account_check() {
    let _port = LOGIN_PORT.lock().await;
    let parent = tempfile::tempdir().unwrap();
    let default_home = plant_default_home(parent.path());
    let mut c = login_config(parent.path());
    c.env.insert(
        REFRESH_OVERRIDE_VARIABLE.into(),
        "http://template-refresh.invalid/oauth/token".into(),
    );
    c.env.insert(
        REVOKE_OVERRIDE_VARIABLE.into(),
        "http://template-revoke.invalid/oauth/revoke".into(),
    );
    prepare(&c).unwrap();
    let home = c.state_dir.as_ref().unwrap().join("codex-home");
    fs::DirBuilder::new().mode(0o700).create(&home).unwrap();
    plant_login(&home);
    fs::write(home.join("auth.json"), []).unwrap();
    let mut session = Session::new(c.clone());

    let worker_config = linked_worker(&c);
    let mut worker = Session::new(worker_config.clone());
    let launched = worker.turn("HOME").await.unwrap();
    let turn: Value = serde_json::from_str(launched["text"].as_str().unwrap()).unwrap();
    write_account_script(&c.cwd, json!({"answer":chatgpt(json!(EXPECTED_ACCOUNT))}));
    let account = session.account().await.unwrap();
    assert_eq!(account.account.as_deref(), Some(EXPECTED_ACCOUNT));
    assert_login_text(&account.text);
    let request_state = assert_browser_start(&mut session, &c.cwd, SignInCall::default()).await;
    let sign_out = session.sign_out().await.unwrap();
    assert_eq!(sign_out, SIGNED_OUT);
    assert_login_text(&sign_out);
    let retired = session.retire().await.unwrap();
    assert_eq!(retired, RETIRED);
    assert_login_text(&retired);
    assert_default_home(&default_home);

    let logins = account_log(&c.cwd, "logins.jsonl");
    let logouts = recorded_logouts(&c.cwd);
    let reads = account_log(&c.cwd, "account-reads.jsonl");
    assert_eq!(logins.len(), 1);
    assert_eq!(logouts.len(), 2);
    assert_eq!(reads.len(), 2);
    let mut expected = hook_environment(&c, &home);
    expected.remove(REFRESH_OVERRIDE_VARIABLE);
    expected.remove(REVOKE_OVERRIDE_VARIABLE);
    let mut account_environment = expected.clone();
    account_environment.insert(REFRESH_OVERRIDE_VARIABLE.into(), REFRESH_BLOCKED.into());
    let mut worker_expected = expected.clone();
    worker_expected.insert(
        HOME_VARIABLE.into(),
        worker_config
            .state_dir
            .unwrap()
            .join(HOME_NAME)
            .display()
            .to_string(),
    );
    let mut closing_environment = worker_expected.clone();
    closing_environment.insert(REFRESH_OVERRIDE_VARIABLE.into(), REFRESH_BLOCKED.into());
    for (name, evidence, expected) in [
        ("turn", &turn, &worker_expected),
        ("sign-in", &logins[0], &expected),
        ("sign-out", &logouts[0], &expected),
        ("retire", &logouts[1], &expected),
        ("closing usage", &reads[0], &closing_environment),
        ("account", &reads[1], &account_environment),
    ] {
        let wire = evidence.to_string();
        assert_login_text(&wire);
        assert!(
            !wire.contains("template-refresh"),
            "{name}: template refresh override reached the child environment"
        );
        assert!(
            !wire.contains("template-revoke"),
            "{name}: template revoke override reached the child environment"
        );
        assert_client_environment(evidence, expected);
        let refresh = evidence["environment"]
            .get(REFRESH_OVERRIDE_VARIABLE)
            .is_some();
        let revoke = evidence["environment"]
            .get(REVOKE_OVERRIDE_VARIABLE)
            .is_some();
        eprintln!("{name} held refresh override {refresh} and revoke override {revoke}");
    }
    assert!(request_state.starts_with("agent-codex-login-"));
    wait_for_login_exit(login_pid(&logins[0])).await;
}

struct LoginTestWrapper {
    child: tokio::process::Child,
    input: tokio::process::ChildStdin,
    output: tokio::io::Lines<tokio::io::BufReader<tokio::process::ChildStdout>>,
    next_id: u64,
}

impl LoginTestWrapper {
    async fn start(c: &Config, mode: Option<&str>, directory: Option<&Path>) -> Self {
        Self::start_with_program(c, mode, directory, Some(&c.program)).await
    }

    async fn start_with_program(
        c: &Config,
        mode: Option<&str>,
        directory: Option<&Path>,
        program: Option<&Path>,
    ) -> Self {
        Self::start_with_args(c, mode, directory, program).await
    }

    async fn start_with_args<'a>(
        c: &Config,
        args: impl IntoIterator<Item = &'a str>,
        directory: Option<&Path>,
        program: Option<&Path>,
    ) -> Self {
        Self::start_with_binary(c, args, directory, program, binary()).await
    }
    async fn start_with_binary<'a>(
        c: &Config,
        args: impl IntoIterator<Item = &'a str>,
        directory: Option<&Path>,
        program: Option<&Path>,
        executable: &str,
    ) -> Self {
        use tokio::io::AsyncBufReadExt;
        let mut child = tokio::process::Command::new(executable)
            .args(
                program
                    .into_iter()
                    .flat_map(|path| [std::ffi::OsStr::new("--client-program"), path.as_os_str()]),
            )
            .args(args)
            .env_clear()
            .envs(&c.env)
            .env("AGENT_ACCOUNT_SERVICES", "false")
            .env(
                "AGENT_TURN_DEADLINE_SECONDS",
                c.timeout.as_secs().to_string(),
            )
            .envs(c.model.as_deref().map(|model| ("AGENT_MODEL", model)))
            .env("CONDUIT_HOME", c.state_dir.as_ref().unwrap())
            .envs(directory.map(|dir| ("AGENT_LOGIN_DIRECTORY", dir)))
            .current_dir(&c.cwd)
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let input = child.stdin.take().unwrap();
        let output = tokio::io::BufReader::new(child.stdout.take().unwrap()).lines();
        let mut wrapper = Self {
            child,
            input,
            output,
            next_id: 1,
        };
        let reply = wrapper.request("server/discover", json!({})).await;
        assert!(
            reply["result"]["supportedVersions"]
                .as_array()
                .is_some_and(|versions| versions.iter().any(|version| version == "2026-07-28")),
            "wrapper discovery did not offer 2026-07-28"
        );
        wrapper
    }

    async fn send(&mut self, message: Value) {
        use tokio::io::AsyncWriteExt;
        self.input
            .write_all(format!("{message}\n").as_bytes())
            .await
            .unwrap();
    }

    async fn begin_request(&mut self, method: &str, mut params: Value) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        params["_meta"]["io.modelcontextprotocol/protocolVersion"] = json!("2026-07-28");
        params["_meta"]["io.modelcontextprotocol/clientCapabilities"] = json!({});
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))
            .await;
        id
    }

    async fn reply_to(&mut self, id: u64) -> Value {
        tokio::time::timeout(Duration::from_secs(30), async {
            loop {
                let line = self
                    .output
                    .next_line()
                    .await
                    .unwrap()
                    .expect("wrapper closed without a reply");
                let reply: Value = serde_json::from_str(&line).unwrap();
                if reply["id"] == id {
                    return reply;
                }
            }
        })
        .await
        .expect("wrapper reply timed out")
    }

    async fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.begin_request(method, params).await;
        self.reply_to(id).await
    }

    async fn call(&mut self, name: &str, arguments: Value) -> Value {
        let mut reply = self
            .request("tools/call", json!({"name": name, "arguments": arguments}))
            .await;
        assert!(
            reply.get("result").is_some(),
            "{name} returned no result (error code {})",
            reply["error"]["code"]
        );
        reply["result"].take()
    }

    async fn turn(&mut self, message: &str) -> Value {
        self.call("turn", json!({"message": message})).await
    }

    async fn close(self) {
        let Self {
            mut child, input, ..
        } = self;
        drop(input);
        assert!(child.wait().await.unwrap().success());
    }
}

fn login_test_config(parent: &Path) -> Config {
    let c = config(parent, false);
    fs::write(c.cwd.join("scripted-login"), []).unwrap();
    c
}

fn login_test_home(root: &Path) -> std::path::PathBuf {
    let home = root.join("codex-home");
    fs::create_dir_all(&home).unwrap();
    home.canonicalize().unwrap()
}

#[tokio::test]
async fn login_resource_hooks_keep_their_own_home() {
    let _port = LOGIN_PORT.lock().await;
    let parent = tempfile::tempdir().unwrap();
    let c = config(parent.path(), false);
    let state = c.state_dir.as_ref().unwrap();
    let home = state.join("codex-home");
    let mut wrapper = LoginTestWrapper::start(&c, Some("--login-resource"), None).await;
    let tools = wrapper.request("tools/list", json!({})).await;
    let mut names: Vec<_> = tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|value| value["name"].as_str().unwrap())
        .collect();
    names.sort_unstable();
    assert_eq!(names, ["account", "retire", "sign-in", "sign-out"]);

    write_login_script(&c.cwd, json!({}));
    let reply = wrapper.call("sign-in", json!({})).await;
    assert_eq!(reply["resultType"], "input_required");
    assert_eq!(
        fs::metadata(&home).unwrap().permissions().mode() & 0o777,
        0o700
    );
    assert!(!state.join(HOME_NAME).exists());
    let login_log = account_log(&c.cwd, "logins.jsonl");
    assert!(login_log[0]["home"] == json!(home));
    assert_eq!(
        login_log[0]["args"],
        json!(agent_adapter::login_arguments())
    );

    write_account_script(&c.cwd, json!({"answer": chatgpt(json!("fixture-account"))}));
    let missing = wrapper.call("account", json!({})).await;
    assert_eq!(missing["isError"], true);
    assert_eq!(
        missing["content"][0]["text"],
        "login home (CODEX_HOME): the login is not kept in auth.json, so a managed setting may have chosen another store; no Agent can share it"
    );
    fs::write(home.join("auth.json"), []).unwrap();
    let connected = wrapper.call("account", json!({})).await;
    assert_eq!(connected["isError"], false);
    assert_eq!(
        connected["structuredContent"]["modelAccount"],
        "fixture-account"
    );
    let reads = account_log(&c.cwd, "account-reads.jsonl");
    assert_eq!(reads.len(), 2);
    for read in reads {
        assert!(read["home"] == json!(home));
        assert!(read["environment"][REFRESH_OVERRIDE_VARIABLE] == REFRESH_BLOCKED);
    }
    let requests = account_log(&c.cwd, "account-requests.jsonl");
    assert_eq!(
        requests
            .iter()
            .filter(|request| request["method"] == "account/read"
                && request["params"] == json!({"refreshToken": false}))
            .count(),
        2
    );

    let out = wrapper.call("sign-out", json!({})).await;
    assert_eq!(
        out["content"][0]["text"],
        "client signed out of the login Resource; revocation at the vendor is unconfirmed"
    );
    let retired = wrapper.call("retire", json!({})).await;
    assert_eq!(retired["isError"], false);
    assert!(entry_names(&home).is_empty());
    let logouts = recorded_logouts(&c.cwd);
    assert_eq!(logouts.len(), 2);
    assert!(logouts.iter().all(|logout| logout["home"] == json!(home)));
    wrapper.close().await;
}

#[tokio::test]
async fn v3_links_auth_json_and_refuses_others() {
    let parent = tempfile::tempdir().unwrap();
    let c = login_test_config(parent.path());
    let login = parent.path().join("login");
    fs::create_dir(&login).unwrap();
    let mut wrapper = LoginTestWrapper::start(&c, Some("--shared-login"), Some(&login)).await;
    let missing_home = "login home (AGENT_LOGIN_DIRECTORY): codex-home is not an existing directory; set up or sign in the login Resource first";
    let setup = wrapper.call("setup", json!({})).await;
    assert_eq!(setup["content"][0]["text"], missing_home);
    let launch = wrapper.turn("OK").await;
    assert!(
        launch["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains(missing_home)
    );
    let failed: Value =
        serde_json::from_str(launch["content"][1]["text"].as_str().unwrap()).unwrap();
    assert_eq!(failed["failedTurn"]["cause"], "login-home");
    assert!(!c.cwd.join("client-started").exists());
    wrapper.call("new-conversation", json!({})).await;

    let target = login_test_home(&login).join("auth.json");
    let home = c.state_dir.as_ref().unwrap().join(HOME_NAME);
    let auth = home.join("auth.json");
    let setup = wrapper.call("setup", json!({})).await;
    assert_eq!(
        setup["content"][0]["text"],
        "auth.json linked to the login Resource's file"
    );
    assert_eq!(fs::read_link(&auth).unwrap(), target);
    assert!(!auth.exists());
    assert!(!c.cwd.join("client-started").exists());

    fs::write(&target, "resource fixture bytes").unwrap();
    fs::remove_file(&auth).unwrap();
    fs::write(&auth, "agent fixture bytes").unwrap();
    for tool in ["setup", "turn"] {
        let reply = if tool == "turn" {
            wrapper.turn("OK").await
        } else {
            wrapper.call(tool, json!({})).await
        };
        assert_eq!(reply["isError"], true);
        assert!(reply["content"][0]["text"].as_str().unwrap().contains(
            "client home (CODEX_HOME): auth.json is a file, not the login Resource's link; the wrapper replaces no login"
        ));
        assert!(fs::read(&auth).unwrap() == b"agent fixture bytes");
        assert!(fs::read(&target).unwrap() == b"resource fixture bytes");
        if tool == "turn" {
            wrapper.call("new-conversation", json!({})).await;
        }
    }
    fs::remove_file(&auth).unwrap();
    let other = home.join("other");
    fs::write(&other, "other fixture bytes").unwrap();
    symlink(&other, &auth).unwrap();
    for tool in ["setup", "turn"] {
        let reply = if tool == "turn" {
            wrapper.turn("OK").await
        } else {
            wrapper.call(tool, json!({})).await
        };
        assert_eq!(reply["isError"], true);
        assert!(reply["content"][0]["text"].as_str().unwrap().contains(
            "client home (CODEX_HOME): auth.json links somewhere other than the login Resource's file"
        ));
        assert_eq!(fs::read_link(&auth).unwrap(), other);
        assert!(fs::read(&target).unwrap() == b"resource fixture bytes");
        assert!(fs::read(&other).unwrap() == b"other fixture bytes");
        assert!(!c.cwd.join("client-started").exists());
        if tool == "turn" {
            wrapper.call("new-conversation", json!({})).await;
        }
    }
    fs::remove_file(&auth).unwrap();
    let terminal_dot = target.join(".");
    symlink(&terminal_dot, &auth).unwrap();
    let setup = wrapper.call("setup", json!({})).await;
    assert_eq!(setup["isError"], true, "setup accepted auth.json/.");
    assert!(setup["content"][0]["text"].as_str().unwrap().contains(
        "client home (CODEX_HOME): auth.json links somewhere other than the login Resource's file"
    ));
    assert_eq!(
        fs::read_link(&auth).unwrap().as_os_str(),
        terminal_dot.as_os_str()
    );
    assert!(!c.cwd.join("client-started").exists());

    fs::remove_file(&auth).unwrap();
    let reply = wrapper.turn("OK").await;
    assert_eq!(reply["isError"], false);
    assert_eq!(fs::read_link(&auth).unwrap(), target);
    let args = fs::read_to_string(c.cwd.join("argv.txt")).unwrap();
    let lines: Vec<_> = args.lines().collect();
    assert_eq!(
        lines[lines.iter().rposition(|line| *line == "--disable").unwrap() + 1],
        "use_agent_identity"
    );
    assert!(lines.contains(&"--strict-config"));
    wrapper.close().await;
}

#[tokio::test]
async fn v3_retire_never_logs_out_its_login_resource() {
    let parent = tempfile::tempdir().unwrap();
    let c = login_test_config(parent.path());
    let login = parent.path().join("login");
    let target = login_test_home(&login).join("auth.json");
    fs::write(&target, "resource fixture bytes").unwrap();
    let modified = fs::metadata(&target).unwrap().modified().unwrap();
    let mut wrapper = LoginTestWrapper::start(&c, Some("--shared-login"), Some(&login)).await;
    assert_eq!(wrapper.turn("OK").await["isError"], false);
    let home = c.state_dir.as_ref().unwrap().join(HOME_NAME);
    fs::write(home.join("history"), "agent fixture bytes").unwrap();
    let result = wrapper.call("retire", json!({})).await;
    assert_eq!(
        result["content"][0]["text"],
        "client stopped and its home emptied; the login was left to its login Resource"
    );
    assert!(entry_names(&home).is_empty());
    assert!(!c.cwd.join("unexpected-logout").exists());
    assert!(fs::read(&target).unwrap() == b"resource fixture bytes");
    assert!(fs::metadata(&target).unwrap().modified().unwrap() == modified);
    let next = wrapper.turn("OK").await;
    assert_eq!(next["isError"], true);
    assert!(
        next["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains(RETIRED_REFUSAL)
    );
    let sign_out = wrapper
        .request("tools/call", json!({"name": "sign-out", "arguments": {}}))
        .await;
    assert_eq!(sign_out["error"]["code"], -32602);
    wrapper.close().await;
}

#[tokio::test]
async fn v3_lapsed_login_is_reported_as_the_resources() {
    let parent = tempfile::tempdir().unwrap();
    let c = login_test_config(parent.path());
    let login = parent.path().join("login");
    let target = login_test_home(&login).join("auth.json");
    let mut wrapper = LoginTestWrapper::start(&c, Some("--shared-login"), Some(&login)).await;
    let lapse = json!({"resultType":"input_required","inputRequests":{"sign-in":{
        "method":"elicitation/create","params":{
            "mode":"url","message":"The login Resource's Codex login is missing or has lapsed.",
            "url":"https://learn.chatgpt.com/docs/auth"
        }
    }}});
    assert_eq!(wrapper.turn("OK").await, lapse);
    assert!(!c.cwd.join("client-started").exists());
    fs::write(&target, []).unwrap();
    assert_eq!(wrapper.turn("OK").await["isError"], false);
    for cause in [
        "login expired",
        "log in again",
        "log in context_length",
        "credential unavailable",
        "refresh token expired",
        "refresh_token expired",
        "sign in again",
        "signed in to another account",
        "PREFIX:refresh token expired",
    ] {
        assert_eq!(wrapper.turn(cause).await, lapse);
        let refused = wrapper.turn("OK").await;
        assert!(
            refused["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("implicit restart refused")
        );
        assert_eq!(
            wrapper.call("new-conversation", json!({})).await["isError"],
            false
        );
    }
    for (cause, class) in [
        ("usage limit", "usage-limit"),
        ("401", "authentication"),
        ("controller MCP server returned 401", "authentication"),
        (
            "controller MCP server returned 401: missing credentials",
            "authentication",
        ),
        (
            "PREFIX:MCP server controller returned 401: missing credentials",
            "authentication",
        ),
        (
            "MCP client for 'controller' failed to start: 401 missing credentials",
            "authentication",
        ),
    ] {
        let reply = wrapper.turn(cause).await;
        assert!(
            reply.get("inputRequests").is_none(),
            "unexpected login action for {cause}"
        );
        assert_eq!(reply["isError"], true);
        let text = reply["content"][1]["text"].as_str().unwrap();
        let result: Value = serde_json::from_str(text).unwrap();
        assert_eq!(result["failedTurn"]["class"], class);
        wrapper.call("new-conversation", json!({})).await;
    }
    wrapper.close().await;
}

#[tokio::test]
async fn v3_agents_share_only_the_login_file() {
    let parent = tempfile::tempdir().unwrap();
    let login = parent.path().join("login");
    let target = login_test_home(&login).join("auth.json");
    fs::write(&target, "old fixture bytes").unwrap();
    let mut configs = Vec::new();
    for name in ["first", "second"] {
        let dir = parent.path().join(name);
        fs::create_dir(&dir).unwrap();
        configs.push(login_test_config(&dir));
    }
    let mut first =
        LoginTestWrapper::start(&configs[0], Some("--shared-login"), Some(&login)).await;
    let mut second =
        LoginTestWrapper::start(&configs[1], Some("--shared-login"), Some(&login)).await;
    for (wrapper, c, marker) in [
        (&mut first, &configs[0], "first"),
        (&mut second, &configs[1], "second"),
    ] {
        assert_eq!(wrapper.call("setup", json!({})).await["isError"], false);
        let home = c.state_dir.as_ref().unwrap().join(HOME_NAME);
        fs::write(home.join("history"), marker).unwrap();
        assert_eq!(fs::read_link(home.join("auth.json")).unwrap(), target);
    }
    assert_eq!(first.turn("SHARE").await["isError"], false);
    assert_eq!(second.turn("OK").await["isError"], false);
    for (c, marker) in configs.iter().zip(["first", "second"]) {
        let home = c.state_dir.as_ref().unwrap().join(HOME_NAME);
        let auth = home.join("auth.json");
        assert_eq!(fs::read_link(&auth).unwrap(), target);
        assert!(fs::read(auth).unwrap() == b"new fixture bytes");
        assert_eq!(fs::read_to_string(home.join("history")).unwrap(), marker);
    }
    assert_eq!(entry_names(target.parent().unwrap()), ["auth.json"]);
    first.close().await;
    second.close().await;
}

async fn scripted_turn(wrapper: &mut LoginTestWrapper, fixture: Value) -> Value {
    wrapper.turn(&format!("ORDER-260:{fixture}")).await
}

const USAGE_MEMBER: &str = "io.github.shrav-k.conduit/usage";

fn distinct_outer_homes(c: &mut Config) {
    for (key, name) in [("HOME", "outer-home"), ("CODEX_HOME", "outer-codex-home")] {
        let sentinel = c.cwd.join(name);
        fs::create_dir(&sentinel).unwrap();
        c.env.insert(key.into(), sentinel.to_str().unwrap().into());
    }
}

fn expect_version_home(c: &Config, home: &Path) {
    fs::write(
        c.cwd.join("expected-version-home"),
        home.as_os_str().as_bytes(),
    )
    .unwrap();
    fs::write(c.cwd.join("exec-version"), "@managed-home").unwrap();
}

fn install_script(path: &Path, script: &str) {
    let next = path.with_extension("next");
    fs::write(&next, script).unwrap();
    fs::set_permissions(&next, fs::Permissions::from_mode(0o700)).unwrap();
    fs::rename(next, path).unwrap();
}

#[tokio::test]
async fn a_late_pin_refusal_leaves_the_same_thread_retryable() {
    for change in ["replace", "disappear"] {
        let parent = tempfile::tempdir().unwrap();
        let mut c = worker_config(parent.path(), false);
        let fixture = c.program.clone();
        c.program = c.cwd.join("codex");
        let install = || {
            fs::copy(&fixture, &c.program).unwrap();
        };
        symlink(&fixture, c.cwd.join("fixture")).unwrap();
        install();
        let mut session = Session::new(c.clone());
        let history = session.enable_history();
        let message = |n| {
            format!(
                "ORDER-260:{}",
                json!({"launch":true,"usage":{"input_tokens":n,"output_tokens":n}})
            )
        };
        session
            .serve_turn(&message(10), None, None, std::future::pending())
            .await
            .unwrap();
        let started = c.cwd.join("client-started");
        fs::remove_file(&started).unwrap();
        let prior = fs::read(history_location(&c)).unwrap();
        let temporary = history_location(&c).with_file_name(".history.jsonl.tmp");

        // The first cancellation poll after verification is a deterministic
        // barrier. Replace the canonical file while the resume is staged.
        let mut changed = false;
        let never_cancel = std::future::poll_fn(|_| {
            if !changed {
                assert!(temporary.exists());
                assert!(fs::read(history_location(&c)).unwrap() == prior);
                match change {
                    "replace" => install_script(
                        &c.program,
                        r#"#!/bin/sh
if [ "$1" = --version ]; then echo 'codex-cli 0.178.0'; exit 0; fi
: > unverified-start
exec ./fixture "$@"
"#,
                    ),
                    "disappear" => fs::remove_file(&c.program).unwrap(),
                    _ => unreachable!(),
                }
                changed = true;
            }
            std::task::Poll::Pending
        });
        let error = session
            .serve_turn(&message(20), None, None, never_cancel)
            .await
            .unwrap_err();
        assert!(changed);
        assert!(!error.is::<FailedTurn>());
        let diagnostic = error.to_string();
        assert!(diagnostic.contains("0.177.x") && diagnostic.contains("codex.v1 client check"));
        assert!(!started.exists() && !c.cwd.join("unverified-start").exists());
        assert!(!temporary.exists());
        assert!(fs::read(history_location(&c)).unwrap() == prior);
        assert_eq!(history.page(0, 20).unwrap()["latest"], 1);

        install();
        let retry = session
            .serve_turn(&message(30), None, None, std::future::pending())
            .await
            .unwrap();
        let args = retry["structured"]["args"].as_array().unwrap();
        assert!(args.iter().any(|arg| arg == "resume"));
        assert_eq!(args[args.len() - 2], "fixture-exact-thread");
        assert_eq!(
            retry["_meta"][USAGE_MEMBER]["models"]["test-model"]["input"],
            20
        );
        assert_eq!(history.page(0, 20).unwrap()["latest"], 2);
        let ended = session.new_conversation().await.unwrap();
        assert_eq!(ended["ended"]["turns"], 2);
        assert_eq!(ended["ended"]["failed"], false);
    }
}

#[tokio::test]
async fn resume_rechecks_the_client_before_recording_or_launching() {
    let parent = tempfile::tempdir().unwrap();
    let c = worker_config(parent.path(), false);
    let mut wrapper = history_wrapper(&c, c.login_directory.as_deref().unwrap()).await;
    assert_eq!(wrapper.call("setup", json!({})).await["isError"], false);
    assert_eq!(
        scripted_turn(&mut wrapper, json!({})).await["isError"],
        false
    );
    let started = c.cwd.join("client-started");
    fs::remove_file(&started).unwrap();
    fs::write(c.cwd.join("exec-version"), "codex-cli 0.178.0\n").unwrap();
    let reply = scripted_turn(
        &mut wrapper,
        json!({"usage":{"input_tokens":10,"output_tokens":2}}),
    )
    .await;
    assert_eq!(reply["isError"], true);
    assert!(
        reply["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("outside the tested range")
    );
    assert!(!started.exists());
    assert_eq!(history_page(&mut wrapper, json!({})).await["latest"], 1);
    fs::write(c.cwd.join("exec-version"), "codex-cli 0.177.3\n").unwrap();
    assert_eq!(
        scripted_turn(&mut wrapper, json!({})).await["isError"],
        false
    );
    assert_eq!(history_page(&mut wrapper, json!({})).await["latest"], 2);
    wrapper.close().await;
}

#[tokio::test]
async fn failed_repeat_setup_cannot_authorize_an_unpinned_turn() {
    let parent = tempfile::tempdir().unwrap();
    let c = worker_config(parent.path(), false);
    let mut wrapper = history_wrapper(&c, c.login_directory.as_deref().unwrap()).await;
    assert_eq!(wrapper.call("setup", json!({})).await["isError"], false);
    fs::write(c.cwd.join("exec-version"), "codex-cli 0.178.0\n").unwrap();
    let refused = wrapper.call("setup", json!({})).await;
    assert_eq!(refused["isError"], true);
    assert!(
        refused["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("outside the tested range")
    );
    let reply = scripted_turn(&mut wrapper, json!({})).await;
    assert_eq!(reply["isError"], true);
    assert_eq!(reply["content"], refused["content"]);
    assert!(!c.cwd.join("client-started").exists());
    assert!(!history_location(&c).exists());
    // Even a lapsed login would normally be recorded. The pin refusal comes first.
    fs::remove_file(
        c.login_directory
            .as_ref()
            .unwrap()
            .join("codex-home/auth.json"),
    )
    .unwrap();
    let lapsed = scripted_turn(&mut wrapper, json!({})).await;
    assert_eq!(lapsed["content"], refused["content"]);
    assert!(!history_location(&c).exists());
    wrapper.close().await;
}

#[tokio::test]
async fn relative_and_empty_path_entries_never_start_a_working_directory_client() {
    if rerun_isolated("relative_and_empty_path_entries_never_start_a_working_directory_client") {
        return;
    }
    for entry in [".", "", "bin"] {
        let parent = tempfile::tempdir().unwrap();
        let mut c = worker_config(parent.path(), false);
        c.directory = Some(c.cwd.clone());
        let bin = c.cwd.join(entry);
        fs::create_dir_all(&bin).unwrap();
        symlink(&c.program, bin.join("codex")).unwrap();
        c.program = "codex".into();
        c.env.insert("PATH".into(), entry.into());
        let mut session = Session::new(c.clone());
        session.enable_history();
        let observer = ForkObserver::start();
        for error in [
            session.setup_shared_login().await.unwrap_err(),
            session.turn("TEST").await.unwrap_err(),
        ] {
            assert_eq!(
                error.to_string(),
                format!("client: codex not found on PATH. {RULE}")
            );
        }
        observer.assert_fork(false);
        assert!(!c.cwd.join("version-invocations").exists());
        assert!(!c.cwd.join("client-started").exists());
        assert!(!history_location(&c).exists());
    }
}

#[tokio::test]
async fn a_turn_launches_the_checked_executable_even_if_path_search_would_change() {
    let parent = tempfile::tempdir().unwrap();
    let mut c = worker_config(parent.path(), false);
    let earlier = c.cwd.join("first");
    let later = c.cwd.join("second");
    fs::create_dir(&earlier).unwrap();
    fs::create_dir(&later).unwrap();
    c.env.insert(
        "PATH".into(),
        std::env::join_paths([&earlier, &later])
            .unwrap()
            .into_string()
            .unwrap(),
    );
    // The probe installs a new earlier PATH match before the first launch.
    symlink(&c.program, later.join("codex")).unwrap();
    let unverified = earlier.join("unverified");
    fs::write(
        &unverified,
        r#"#!/bin/sh
if [ "$1" = --version ]; then
    echo 'codex-cli 0.178.0'
else
    : > wrong-client-started
fi
"#,
    )
    .unwrap();
    fs::set_permissions(&unverified, fs::Permissions::from_mode(0o700)).unwrap();
    // The explicit program flag resolves relative to the work folder, bypassing PATH.
    let mut wrapper = LoginTestWrapper::start_with_args(
        &c,
        ["--shared-login", "--history"],
        c.login_directory.as_deref(),
        None,
    )
    .await;
    assert_eq!(
        scripted_turn(&mut wrapper, json!({})).await["isError"],
        false
    );
    assert!(earlier.join("codex").exists());
    let second = scripted_turn(&mut wrapper, json!({})).await;
    assert_eq!(second["isError"], true);
    assert!(
        second["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("codex.v1 client check")
    );
    assert!(!c.cwd.join("wrong-client-started").exists());
    assert_eq!(history_page(&mut wrapper, json!({})).await["latest"], 1);
    wrapper.close().await;
}

#[tokio::test]
async fn codex_turns_report_their_usage() {
    let parent = tempfile::tempdir().unwrap();
    let mut c = worker_config(parent.path(), false);
    distinct_outer_homes(&mut c);
    expect_version_home(&c, &c.state_dir.as_ref().unwrap().join(HOME_NAME));
    c.model = Some("example-model".into());
    let mut wrapper =
        LoginTestWrapper::start(&c, Some("--shared-login"), c.login_directory.as_deref()).await;
    let totals = json!({"input_tokens":24763, "cached_input_tokens":24448, "output_tokens":82, "reasoning_output_tokens":16});
    let usage = |counts| {
        json!({"client":{"name":"codex","version":"0.177.3"},
                               "models":{"example-model":counts}})
    };
    fs::write(
        c.cwd.join("usage-limits.json"),
        json!({"answer":guard_answer(42)}).to_string(),
    )
    .unwrap();
    let first = usage(json!({"input":24763,"cachedInput":24448,"output":82,"reasoning":16}));
    let reply = scripted_turn(&mut wrapper, json!({"usage":totals})).await;
    assert_eq!(
        reply["_meta"][USAGE_MEMBER], first,
        "first turn has no reported usage"
    );
    assert!(reply["structuredContent"].get("_meta").is_none());
    assert_eq!(
        reply["_meta"][LIMITS_MEMBER]["windows"][0]["usedPercent"],
        42.0
    );
    assert_eq!(reply["_meta"][LIMITS_MEMBER]["client"], first["client"]);
    let next_totals = json!({"input_tokens":24863,"cached_input_tokens":24508,"output_tokens":92,"reasoning_output_tokens":19});
    let reply = scripted_turn(&mut wrapper, json!({"usage":next_totals})).await;
    assert_eq!(
        reply["_meta"][USAGE_MEMBER],
        usage(json!({"input":100,"cachedInput":60,"output":10,"reasoning":3}))
    );

    for fixture in [
        json!({}),
        json!({"usage":{"input_tokens":0,"output_tokens":0}}),
        json!({"usage":next_totals}),
        json!({"usage":totals}),
        json!({"error":"scripted failure"}),
    ] {
        let reply = scripted_turn(&mut wrapper, fixture).await;
        assert!(reply["_meta"].get(USAGE_MEMBER).is_none());
    }
    assert_eq!(
        wrapper.call("new-conversation", json!({})).await["isError"],
        false
    );
    let reply = scripted_turn(
        &mut wrapper,
        json!({"usage":{"input_tokens":7,"output_tokens":2}}),
    )
    .await;
    assert_eq!(
        reply["_meta"][USAGE_MEMBER],
        usage(json!({"input":7,"output":2}))
    );
    wrapper.close().await;
    assert_eq!(
        fs::read_to_string(c.cwd.join("version-invocations")).unwrap(),
        "version\n".repeat(8),
        "one probe of the bound payload per turn, including resumes"
    );

    for unread in [false, true] {
        let parent = tempfile::tempdir().unwrap();
        let mut c = worker_config(parent.path(), false);
        c.model = unread.then(|| "example-model".into());
        if unread {
            fs::write(c.cwd.join("exec-version"), "unreadable version\n").unwrap();
        }
        let mut wrapper =
            LoginTestWrapper::start(&c, Some("--shared-login"), c.login_directory.as_deref()).await;
        let reply = scripted_turn(&mut wrapper, json!({"usage":totals})).await;
        assert_eq!(reply["isError"], unread);
        if unread {
            assert!(
                reply["content"][0]["text"]
                    .as_str()
                    .unwrap()
                    .contains("codex.v1 client check")
            );
            assert!(!c.cwd.join("client-started").exists());
        }
        assert!(reply["_meta"].get(USAGE_MEMBER).is_none());
        wrapper.close().await;
    }
}

fn scripted_failed_turn(reply: &Value) -> Value {
    assert_eq!(reply["isError"], true);
    serde_json::from_str::<Value>(reply["content"][1]["text"].as_str().unwrap())
        .unwrap()["failedTurn"].clone()
}

#[tokio::test]
async fn usage_limit_reports_the_codex_window_and_reset() {
    let parent = tempfile::tempdir().unwrap();
    let mut c = worker_config(parent.path(), false);
    c.timeout = Duration::from_secs(1);
    let mut wrapper =
        LoginTestWrapper::start(&c, Some("--shared-login"), c.login_directory.as_deref()).await;
    let at_reset = 1730948100;
    let window = |percent, minutes, reset: Value| {
        json!({
            "usedPercent": percent, "windowDurationMins": minutes, "resetsAt": reset
        })
    };
    let at_limit = |minutes, reset: Value| window(100, minutes, reset);
    let expected =
        |minutes, reset: Value| json!({"window":null,"windowMinutes":minutes,"resetsAt":reset});
    let reset = json!("2024-11-07T02:55:00Z");
    let later = json!("2024-11-07T03:55:00Z");
    let unknown = json!({"window":null,"windowMinutes":null,"resetsAt":null});
    for (script, limit) in [
        (
            json!({"answer":{"rateLimits":{"primary": at_limit(300, json!(at_reset))}}}),
            expected(300, reset.clone()),
        ),
        (
            json!({"answer":{"rateLimits":{"primary": at_limit(300, json!(at_reset)), "secondary": at_limit(1440, json!(at_reset + 3600))}}}),
            expected(1440, later.clone()),
        ),
        (
            json!({"answer":{"rateLimits":{"primary": at_limit(300, json!(at_reset))}, "rateLimitsByLimitId":{"model":{"primary":at_limit(60,json!(at_reset + 3600))}}}}),
            expected(60, later),
        ),
        (
            json!({"answer":{"rateLimits":{"primary":window(65,300,json!(at_reset)), "secondary":window(25,1440,json!(at_reset + 3600)), "rateLimitReachedType":"reached"}}}),
            expected(300, reset),
        ),
        (
            json!({"answer":{"rateLimits":{"primary":at_limit(300,Value::Null)}}}),
            expected(300, Value::Null),
        ),
        (
            json!({"answer":{"rateLimits":{"primary":window(60,300,json!(at_reset))}}}),
            unknown.clone(),
        ),
        (json!({"answer":{}}), unknown.clone()),
        (
            json!({"answer":{"rateLimits":{"primary":at_limit(0,Value::Null)}}}),
            unknown.clone(),
        ),
        (
            json!({"answer":{"rateLimits":{"primary":window(40,300,Value::Null),"rateLimitReachedType":false}}}),
            unknown.clone(),
        ),
        (
            json!({"answer":{"rateLimits":{"primary":window(40,300,Value::Null),"rateLimitReachedType":""}}}),
            unknown.clone(),
        ),
        (
            json!({"answer":{"rateLimits":{"primary":window(40,300,Value::Null),"rateLimitReachedType":"not_reached"}}}),
            unknown.clone(),
        ),
        (
            json!({"answer":{"rateLimits":{"primary":window(40,300,Value::Null),"rateLimitReachedType":"rate_limit_reached"}}}),
            expected(300, Value::Null),
        ),
        (
            json!({"answer":{"rateLimits":{"primary":{"usedPercent":100}}}}),
            unknown.clone(),
        ),
        (json!({"error":true}), unknown.clone()),
        (
            json!({"delayMillis":2000, "answer":{"rateLimits":{"primary":at_limit(300,json!(at_reset))}}}),
            unknown,
        ),
    ] {
        fs::write(c.cwd.join("usage-limits.json"), script.to_string()).unwrap();
        let reply = scripted_turn(&mut wrapper, json!({"error":"usage limit"})).await;
        let failed = scripted_failed_turn(&reply);
        assert_eq!(failed["class"], "usage-limit");
        assert_eq!(failed["limit"], limit, "wrong usage limit window or reset");
        let reason = if script["error"] == true {
            Some("could not complete the limit read")
        } else if script["delayMillis"].is_number() {
            Some("deadline expired")
        } else if limit["windowMinutes"].is_number() {
            None
        } else if script["answer"]["rateLimits"].is_null() {
            Some("returned no usage windows")
        } else if script["answer"]["rateLimits"]["primary"]["usedPercent"] == 100 {
            Some("without a usable duration")
        } else {
            Some("no exhausted window")
        };
        if let Some(reason) = reason {
            assert!(
                failed["limitNote"].as_str().unwrap().contains(reason),
                "{reason}"
            );
        } else {
            assert!(failed.get("limitNote").is_none());
        }
        let read = c.cwd.join("rate-limit-read");
        let observed: Value = serde_json::from_slice(&fs::read(&read).unwrap()).unwrap();
        assert_eq!(observed["refreshBlocked"], true);
        fs::remove_file(read).unwrap();
        assert_eq!(
            wrapper.call("new-conversation", json!({})).await["isError"],
            false
        );
    }
    let reply = scripted_turn(&mut wrapper, json!({"error":"network"})).await;
    assert_eq!(
        scripted_failed_turn(&reply).get("limit"),
        Some(&Value::Null)
    );
    assert!(c.cwd.join("rate-limit-read").exists());
    wrapper.close().await;
}

#[tokio::test]
async fn v4_maps_instructions_and_output_schema() {
    let parent = tempfile::tempdir().unwrap();
    let mut c = worker_config(parent.path(), false);
    let login = parent.path().join("login");
    fs::write(login_test_home(&login).join("auth.json"), []).unwrap();
    let instructions = "Use a \"quoted\" response.\nKeep the report short.";
    let schema =
        "{\n  \"type\": \"object\", \"properties\": {\"answer\": {\"type\": \"string\"}}\n}\n";
    c.env
        .insert("AGENT_INSTRUCTIONS".into(), instructions.into());
    c.env.insert("AGENT_OUTPUT_SCHEMA".into(), schema.into());
    let mut wrapper = LoginTestWrapper::start(&c, Some("--shared-login"), Some(&login)).await;
    for resumed in [false, true] {
        let reply = scripted_turn(&mut wrapper, json!({"launch":true})).await;
        assert_eq!(reply["isError"], false);
        let evidence: Value =
            serde_json::from_str(reply["structuredContent"]["text"].as_str().unwrap()).unwrap();
        let args = evidence["args"].as_array().unwrap();
        assert_eq!(args.iter().any(|arg| arg == "resume"), resumed);
        let instruction = json!(format!("developer_instructions={}", json!(instructions)));
        assert!(
            args.windows(2)
                .any(|pair| pair == [json!("-c"), instruction.clone()]),
            "developer instructions flag missing"
        );
        let schema_at = args
            .iter()
            .position(|arg| arg == "--output-schema")
            .unwrap();
        assert_eq!(args[schema_at + 1], json!(c.cwd.join("output-schema.json")));
        assert_eq!(evidence["schema"], schema);
        assert_eq!(reply["structuredContent"]["structured"], evidence);
    }
    let reply = scripted_turn(&mut wrapper, json!({"text":"[1, 2]"})).await;
    assert!(reply["structuredContent"].get("structured").is_none());
    wrapper.close().await;

    let started = c.cwd.join("client-started");
    fs::remove_file(&started).unwrap();
    c.env
        .insert("AGENT_OUTPUT_SCHEMA".into(), r#"{"type":"array"}"#.into());
    let mut wrapper = LoginTestWrapper::start(&c, Some("--shared-login"), Some(&login)).await;
    let invalid = scripted_turn(&mut wrapper, json!({})).await;
    assert_eq!(invalid["isError"], true);
    assert_eq!(
        invalid["content"][0]["text"],
        "invalid configuration: outputSchema (AGENT_OUTPUT_SCHEMA): expected the JSON text of a schema whose type is object"
    );
    assert!(!started.exists());
    wrapper.close().await;

    {
        let args = arguments(&c, Some("fixture-exact-thread"));
        assert!(
            args.windows(2)
                .any(|pair| pair == ["--disable", "memories"])
        );
        assert!(
            args.windows(2)
                .any(|pair| pair == ["-c", "skills.include_instructions=false"])
        );
        assert!(
            !args
                .iter()
                .any(|arg| arg.starts_with("developer_instructions=") || arg == "--output-schema")
        );
    }
}

#[tokio::test]
async fn resumed_usage_omits_new_optional_counters() {
    let parent = tempfile::tempdir().unwrap();
    let mut c = worker_config(parent.path(), false);
    c.model = Some("example-model".into());
    let mut wrapper =
        LoginTestWrapper::start(&c, Some("--shared-login"), c.login_directory.as_deref()).await;
    for (report, expected) in [
        (
            json!({"input_tokens":30,"output_tokens":5}),
            json!({"input":30,"output":5}),
        ),
        (
            json!({"input_tokens":40,"output_tokens":8,"cached_input_tokens":20,"reasoning_output_tokens":4}),
            json!({"input":10,"output":3}),
        ),
        (
            json!({"input_tokens":45,"output_tokens":10,"cached_input_tokens":23,"reasoning_output_tokens":5}),
            json!({"input":5,"output":2,"cachedInput":3,"reasoning":1}),
        ),
    ] {
        let reply = scripted_turn(&mut wrapper, json!({"usage":report})).await;
        assert_eq!(
            reply["_meta"][USAGE_MEMBER]["models"]["example-model"], expected,
            "resumed usage included an optional counter with no earlier value"
        );
    }
    wrapper.close().await;
}

#[tokio::test]
async fn rate_limit_reply_has_one_deadline_and_reaps_the_probe() {
    for eof in [true, false] {
        let parent = tempfile::tempdir().unwrap();
        let mut c = worker_config(parent.path(), false);
        c.timeout = Duration::from_secs(1);
        fs::write(c.cwd.join("usage-limits.json"), json!({
            "eof":eof, "delayExit":true,
            "answer":{"rateLimits":{"primary":{"usedPercent":100,"windowDurationMins":300,"resetsAt":1730948100}}}
        }).to_string()).unwrap();
        let mut wrapper =
            LoginTestWrapper::start(&c, Some("--shared-login"), c.login_directory.as_deref()).await;
        let started = tokio::time::Instant::now();
        let reply = scripted_turn(&mut wrapper, json!({"error":"usage limit"})).await;
        assert!(
            started.elapsed() < Duration::from_millis(1800),
            "the probe delayed the turn reply past its deadline"
        );
        let expected = if eof {
            json!(null)
        } else {
            json!("2024-11-07T02:55:00Z")
        };
        assert_eq!(scripted_failed_turn(&reply)["limit"]["resetsAt"], expected);
        let probe: Value =
            serde_json::from_slice(&fs::read(c.cwd.join("rate-limit-read")).unwrap()).unwrap();
        let pid = i32::try_from(probe["pid"].as_i64().unwrap()).unwrap();
        tokio::time::timeout(Duration::from_secs(5), async {
            while unsafe { libc::kill(pid, 0) } == 0 {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("rate-limit probe left a process running");
        wrapper.close().await;
    }
}

#[tokio::test]
async fn v4_role_bindings_fit_the_linux_exec_string_limit() {
    const ARG_LIMIT: usize = 131_072;
    const MAX_INSTRUCTIONS: usize = 21_841;
    const MAX_SCHEMA: usize = 32_762;
    let schema = |characters| {
        let prefix = r#"{"type":"object","description":""#;
        let description = "🙂".repeat(characters - prefix.len() - 2);
        format!("{prefix}{description}\"}}")
    };

    for glyph in ['🙂', '\u{1f}'] {
        let parent = tempfile::tempdir().unwrap();
        let mut c = config(parent.path(), false);
        let login = parent.path().join("login");
        fs::write(login_test_home(&login).join("auth.json"), []).unwrap();
        let instructions = glyph.to_string().repeat(MAX_INSTRUCTIONS);
        let document = schema(MAX_SCHEMA);
        assert_eq!(document.chars().count(), MAX_SCHEMA);
        assert!("AGENT_INSTRUCTIONS=".len() + instructions.len() < ARG_LIMIT);
        assert!("AGENT_OUTPUT_SCHEMA=".len() + document.len() < ARG_LIMIT);
        c.env.insert("AGENT_INSTRUCTIONS".into(), instructions);
        c.env.insert("AGENT_OUTPUT_SCHEMA".into(), document);
        let mut wrapper = LoginTestWrapper::start(&c, Some("--shared-login"), Some(&login)).await;
        let reply = scripted_turn(&mut wrapper, json!({"launch":true})).await;
        assert_eq!(reply["isError"], false);
        let args = reply["structuredContent"]["structured"]["args"]
            .as_array()
            .unwrap();
        let instructions_arg = args
            .iter()
            .filter_map(Value::as_str)
            .find(|arg| arg.starts_with("developer_instructions="))
            .unwrap();
        assert!(
            instructions_arg.len() < ARG_LIMIT,
            "escaped instructions exceed the exec string limit"
        );
        if glyph == '\u{1f}' {
            assert_eq!(instructions_arg.len() + 1, ARG_LIMIT);
        }
        wrapper.close().await;
    }

    for (name, value, field, limit) in [
        (
            "AGENT_INSTRUCTIONS",
            "\u{1f}".repeat(MAX_INSTRUCTIONS + 1),
            "instructions",
            MAX_INSTRUCTIONS,
        ),
        (
            "AGENT_OUTPUT_SCHEMA",
            schema(MAX_SCHEMA + 1),
            "outputSchema",
            MAX_SCHEMA,
        ),
    ] {
        let parent = tempfile::tempdir().unwrap();
        let mut c = config(parent.path(), false);
        let login = parent.path().join("login");
        fs::write(login_test_home(&login).join("auth.json"), []).unwrap();
        c.env.insert(name.into(), value);
        let mut wrapper = LoginTestWrapper::start(&c, Some("--shared-login"), Some(&login)).await;
        let reply = scripted_turn(&mut wrapper, json!({})).await;
        let expected =
            format!("invalid configuration: {field} ({name}): expected 1 to {limit} characters");
        assert!(
            reply["content"][0]["text"] == expected,
            "{field} above its transport bound was not refused at configuration"
        );
        assert!(!c.cwd.join("client-started").exists());
        wrapper.close().await;
    }
}

#[tokio::test]
async fn setup_reports_and_checks_the_client() {
    const CLIENT: &str = "codex";
    let cases = [
        ("0.177.3", 0, true),
        ("0.177.4", 0, true),
        ("0.177.0", 0, true),
        ("0.177.123", 0, true),
        ("0.176.99", 0, false),
        ("0.178.0", 0, false),
        ("0.177.3+test", 0, false),
        ("0.177.3 extra text", 1, false),
        ("0.177.2", 0, true),
        ("0.177.3-alpha.1", 0, false),
        ("01.1.1", 1, false),
        ("0.177.3-alpha.01", 1, false),
        ("not-semver", 1, false),
        ("@exit", 1, false),
        ("@silent", 1, false),
        ("@oversize", 1, false),
        ("0.177.3", 2, true),
        ("0.177.3", 3, false),
    ];
    for (version, kind, succeeds) in cases {
        let parent = tempfile::tempdir().unwrap();
        let mut c = config(parent.path(), false);
        let search = c.cwd.join("path");
        fs::create_dir(&search).unwrap();
        c.env.insert("PATH".into(), search.to_str().unwrap().into());
        let login = parent.path().join("login");
        login_test_home(&login);
        let path = match kind {
            2 | 3 => search.join(CLIENT),
            _ => c.cwd.join("client-link"),
        };
        if kind != 3 {
            symlink(&c.program, &path).unwrap();
        }
        let stdout = if version.starts_with('@') {
            version.to_owned()
        } else {
            format!("codex-cli {version}\n")
        };
        fs::write(c.cwd.join("exec-version"), stdout).unwrap();
        let explicit = (kind < 2).then(|| Path::new("client-link"));
        let mut wrapper = LoginTestWrapper::start_with_program(
            &c,
            Some("--shared-login"),
            Some(&login),
            explicit,
        )
        .await;
        let reply = wrapper.call("setup", json!({})).await;
        let wanted = match kind {
            3 => format!("client: {CLIENT} not found on PATH. {RULE}"),
            1 => format!(
                "client: {CLIENT} at {} gave no version this release can read from --version. {RULE}",
                path.display()
            ),
            _ if succeeds => format!(
                "client: {CLIENT} {version} at {}, within the tested range 0.177.x",
                path.display()
            ),
            _ => format!(
                "client: {CLIENT} {version} at {} is outside the tested range. {RULE}",
                path.display()
            ),
        };
        let client = json!({"type":"text","text":wanted});
        let blocks = if succeeds {
            json!([{"type":"text","text":"auth.json linked to the login Resource's file"}, client])
        } else {
            json!([client])
        };
        assert_eq!(
            reply["isError"], !succeeds,
            "setup status for {version}, case {kind}"
        );
        assert!(
            reply["content"] == blocks,
            "setup text for {version}, case {kind}"
        );
        let auth = c
            .state_dir
            .as_ref()
            .unwrap()
            .join(HOME_NAME)
            .join("auth.json");
        assert_eq!(fs::symlink_metadata(&auth).is_ok(), succeeds);
        if succeeds {
            assert_eq!(
                fs::read_link(auth).unwrap(),
                login_test_home(&login).join("auth.json")
            );
        }
        assert_eq!(c.cwd.join("version-invocations").exists(), kind != 3);
        if kind != 3 {
            assert_eq!(
                fs::read_to_string(c.cwd.join("version-invocations")).unwrap(),
                "version\n"
            );
        }
        wrapper.close().await;
    }
}

#[tokio::test]
async fn setup_probe_uses_the_turn_home() {
    let parent = tempfile::tempdir().unwrap();
    let mut c = config(parent.path(), false);
    distinct_outer_homes(&mut c);
    c.env.insert("PATH".into(), c.cwd.to_str().unwrap().into());
    let login = parent.path().join("login");
    login_test_home(&login);
    let expected = c
        .state_dir
        .as_ref()
        .unwrap()
        .canonicalize()
        .unwrap()
        .join(HOME_NAME);
    fs::write(
        c.cwd.join("expected-version-home"),
        expected.as_os_str().as_bytes(),
    )
    .unwrap();
    fs::write(c.cwd.join("exec-version"), "@home").unwrap();
    let mut wrapper = LoginTestWrapper::start(&c, Some("--shared-login"), Some(&login)).await;
    let reply = wrapper.call("setup", json!({})).await;
    assert_eq!(
        reply["isError"], false,
        "the probe needs managed HOME and CODEX_HOME before the login link exists"
    );
    assert!(fs::symlink_metadata(expected.join("auth.json")).is_ok());
    wrapper.close().await;
}

#[tokio::test]
async fn setup_probe_refuses_invalid_login_bindings_first() {
    let mut observed = Vec::new();
    for binding in ["missing", "relative", "absent-directory", "file"] {
        let parent = tempfile::tempdir().unwrap();
        let mut c = config(parent.path(), false);
        c.env.insert("PATH".into(), c.cwd.to_str().unwrap().into());
        let absent = parent.path().join("absent");
        let file = parent.path().join("file");
        fs::write(&file, []).unwrap();
        let login = match binding {
            "missing" => None,
            "relative" => Some(Path::new("relative")),
            "absent-directory" => Some(absent.as_path()),
            _ => Some(file.as_path()),
        };
        let mut wrapper = LoginTestWrapper::start(&c, Some("--shared-login"), login).await;
        let reply = wrapper.call("setup", json!({})).await;
        let names_binding = reply["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("AGENT_LOGIN_DIRECTORY");
        let probed = c.cwd.join("version-invocations").exists();
        observed.push((
            binding,
            reply["isError"].as_bool().unwrap(),
            names_binding,
            probed,
        ));
        wrapper.close().await;
    }
    assert_eq!(
        observed,
        [
            ("missing", true, true, false),
            ("relative", true, true, false),
            ("absent-directory", true, true, false),
            ("file", true, true, false),
        ],
        "invalid login bindings must be refused before executing the client"
    );
}

#[tokio::test]
async fn setup_probe_stops_the_launcher_and_its_child() {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};

    let mut observed = Vec::new();
    for mode in ["@launch-timeout", "@launch-oversize"] {
        let parent = tempfile::tempdir().unwrap();
        let mut c = config(parent.path(), false);
        c.env.insert("PATH".into(), c.cwd.to_str().unwrap().into());
        let login = parent.path().join("login");
        login_test_home(&login);
        fs::write(c.cwd.join("exec-version"), mode).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        fs::write(
            c.cwd.join("version-listener"),
            listener.local_addr().unwrap().to_string(),
        )
        .unwrap();
        let mut wrapper = LoginTestWrapper::start(&c, Some("--shared-login"), Some(&login)).await;
        let (reply, connected) = tokio::join!(
            wrapper.call("setup", json!({})),
            tokio::time::timeout(Duration::from_secs(10), listener.accept())
        );
        assert_eq!(reply["isError"], true);
        let mut child = BufReader::new(connected.unwrap().unwrap().0);
        let mut child_id = String::new();
        child.read_line(&mut child_id).await.unwrap();
        let child_id: i32 = child_id.trim().parse().unwrap();
        let stopped = matches!(
            tokio::time::timeout(Duration::from_secs(1), child.read_u8()).await,
            Ok(Err(error)) if error.kind() == std::io::ErrorKind::UnexpectedEof
        );
        if !stopped {
            // Clean up the scripted child when this regression is run before the fix.
            unsafe { libc::kill(child_id, libc::SIGKILL) };
        }
        let launcher: i32 = fs::read_to_string(c.cwd.join("version-launcher-pid"))
            .unwrap()
            .parse()
            .unwrap();
        let reaped = unsafe { libc::kill(launcher, 0) } == -1;
        observed.push((mode, stopped, reaped));
        wrapper.close().await;
    }
    assert_eq!(
        observed,
        [
            ("@launch-timeout", true, true),
            ("@launch-oversize", true, true),
        ],
        "version probe left a scripted child or launcher running"
    );
}

const HISTORY_INVOCATION: &str = "io.github.shrav-k.conduit/invocation";
const HISTORY_CALLER: &str = "io.github.shrav-k.conduit/caller";

fn history_location(c: &Config) -> std::path::PathBuf {
    c.state_dir.as_ref().unwrap().join("history.jsonl")
}

fn history_login(parent: &Path) -> std::path::PathBuf {
    let login = parent.join("login");
    fs::write(login_test_home(&login).join("auth.json"), "fixture login").unwrap();
    login
}

async fn history_wrapper(c: &Config, login: &Path) -> LoginTestWrapper {
    LoginTestWrapper::start_with_args(
        c,
        ["--shared-login", "--history"],
        Some(login),
        Some(&c.program),
    )
    .await
}

async fn history_page(wrapper: &mut LoginTestWrapper, arguments: Value) -> Value {
    let reply = wrapper.call("history", arguments).await;
    assert_eq!(reply["isError"], false);
    let page = &reply["structuredContent"];
    let text: Value = serde_json::from_str(reply["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(&text, page);
    page.clone()
}

async fn attributed_turn(
    wrapper: &mut LoginTestWrapper,
    message: &str,
    invocation: &str,
    caller: &str,
) -> Value {
    wrapper
        .request(
            "tools/call",
            json!({"name":"turn", "arguments":{"message":message}, "_meta":{
                HISTORY_INVOCATION:invocation, HISTORY_CALLER:caller
            }}),
        )
        .await["result"]
        .clone()
}

fn assert_history_time(value: &Value) {
    let time = value.as_str().expect("expected a UTC date-time");
    assert_eq!(time.len(), 20);
    assert_eq!(&time[4..5], "-");
    assert_eq!(&time[10..11], "T");
    assert!(time.ends_with('Z'));
}

#[tokio::test]
async fn v5_history_keeps_each_turn_with_its_invocation_and_caller() {
    let parent = tempfile::tempdir().unwrap();
    let c = config(parent.path(), false);
    let login = history_login(parent.path());
    let mut wrapper = history_wrapper(&c, &login).await;
    let listed = wrapper.request("tools/list", json!({})).await;
    let tool = listed["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["name"] == "history")
        .expect("history must be listed");
    assert_eq!(
        tool["inputSchema"],
        json!({"type":"object","properties":{
            "since":{"type":"integer","minimum":0,"default":0},
            "count":{"type":"integer","minimum":1,"maximum":50,"default":20}
        },"required":[],"additionalProperties":false})
    );

    let completed = attributed_turn(&mut wrapper, "first prompt", "turn-1", "reader-1").await;
    let failed = attributed_turn(&mut wrapper, "FAIL:network", "turn-2", "reader-2").await;
    let repeated = attributed_turn(&mut wrapper, "retry", "turn-2", "reader-2").await;
    let unattributed = wrapper.turn("unattributed").await;
    assert_eq!(completed["isError"], false);
    for reply in [&failed, &repeated, &unattributed] {
        assert_eq!(reply["isError"], true);
    }
    assert!(
        repeated["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("implicit restart refused")
    );

    let page = history_page(&mut wrapper, json!({})).await;
    assert_eq!(page["latest"], 4);
    let turns = page["turns"].as_array().unwrap();
    assert_eq!(turns.len(), 4);
    for (index, (entry, (message, invocation, caller))) in turns
        .iter()
        .zip([
            ("first prompt", Some("turn-1"), Some("reader-1")),
            ("FAIL:network", Some("turn-2"), Some("reader-2")),
            ("retry", Some("turn-2"), Some("reader-2")),
            ("unattributed", None, None),
        ])
        .enumerate()
    {
        assert_history_time(&entry["startedAt"]);
        assert_history_time(&entry["endedAt"]);
        let (state, final_text) = if index == 0 {
            ("completed", completed["structuredContent"]["text"].clone())
        } else {
            ("failed", Value::Null)
        };
        assert_eq!(
            *entry,
            json!({
                "index":index+1, "invocation":invocation, "caller":caller,
                "message":message, "text":final_text, "state":state,
                "startedAt":entry["startedAt"], "endedAt":entry["endedAt"]
            })
        );
    }
    wrapper.close().await;
}

#[tokio::test]
async fn v5_history_pages_by_since_and_count() {
    let parent = tempfile::tempdir().unwrap();
    let c = config(parent.path(), false);
    let login = history_login(parent.path());
    let mut wrapper = history_wrapper(&c, &login).await;
    assert_eq!(
        history_page(&mut wrapper, json!({})).await,
        json!({"turns":[],"latest":0})
    );
    for index in 1..=21 {
        assert_eq!(
            wrapper.turn(&format!("prompt {index}")).await["isError"],
            false
        );
    }
    let defaults = history_page(&mut wrapper, json!({})).await;
    let indices: Vec<_> = defaults["turns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|turn| turn["index"].as_u64().unwrap())
        .collect();
    assert_eq!(indices, (1..=20).collect::<Vec<_>>());
    assert_eq!(defaults["latest"], 21);
    let page = history_page(&mut wrapper, json!({"since":19,"count":1})).await;
    assert_eq!(page["turns"].as_array().unwrap().len(), 1);
    assert_eq!(page["turns"][0]["index"], 20);
    assert_eq!(page["latest"], 21);
    assert_eq!(
        history_page(&mut wrapper, json!({"since":21})).await,
        json!({"turns":[],"latest":21})
    );
    for (arguments, error) in [
        (
            json!({"since":-1}),
            "history: since must be a whole number from 0, the index of the last turn already read",
        ),
        (
            json!({"since":"1"}),
            "history: since must be a whole number from 0, the index of the last turn already read",
        ),
        (
            json!({"count":0}),
            "history: count must be a whole number from 1 to 50",
        ),
        (
            json!({"count":51}),
            "history: count must be a whole number from 1 to 50",
        ),
        (
            json!({"extra":true}),
            "history: expected only since and count",
        ),
    ] {
        let reply = wrapper
            .request(
                "tools/call",
                json!({"name":"history","arguments":arguments}),
            )
            .await;
        assert_eq!(reply["error"]["code"], -32602);
        assert_eq!(reply["error"]["message"], error);
    }
    wrapper.close().await;
}

#[tokio::test]
async fn v5_history_answers_while_a_turn_runs() {
    let parent = tempfile::tempdir().unwrap();
    let c = config(parent.path(), false);
    let login = history_login(parent.path());
    let mut wrapper = history_wrapper(&c, &login).await;
    let turn = wrapper
        .begin_request(
            "tools/call",
            json!({"name":"turn","arguments":{"message":"BLOCK"}}),
        )
        .await;
    wait_for(&c.cwd.join("blocked")).await;
    let page = tokio::time::timeout(
        Duration::from_secs(2),
        history_page(&mut wrapper, json!({})),
    )
    .await
    .unwrap();
    assert_eq!(page["latest"], 1);
    assert_eq!(page["turns"][0]["state"], "running");
    assert_eq!(page["turns"][0]["endedAt"], Value::Null);
    assert_eq!(page["turns"][0]["text"], Value::Null);
    fs::write(c.cwd.join("release"), "").unwrap();
    let complete = wrapper.reply_to(turn).await;
    assert_eq!(complete["result"]["isError"], false);
    let page = history_page(&mut wrapper, json!({})).await;
    assert_eq!(page["turns"][0]["state"], "completed");
    assert_eq!(
        page["turns"][0]["text"],
        complete["result"]["structuredContent"]["text"]
    );
    assert_history_time(&page["turns"][0]["endedAt"]);
    wrapper.close().await;
}

#[tokio::test]
async fn v5_history_holds_no_tool_call_file_or_usage() {
    let parent = tempfile::tempdir().unwrap();
    let c = config(parent.path(), false);
    let login = history_login(parent.path());
    let mut wrapper = history_wrapper(&c, &login).await;
    let completed = wrapper.turn("HISTORY-DETAILS").await;
    assert_eq!(
        completed["structuredContent"]["text"],
        "public final answer"
    );
    assert!(completed["_meta"][USAGE_MEMBER].is_object());
    assert_eq!(
        wrapper.call("new-conversation", json!({})).await["isError"],
        false
    );
    assert_eq!(wrapper.turn("FAIL:network").await["isError"], true);
    assert_eq!(
        wrapper.call("new-conversation", json!({})).await["isError"],
        false
    );
    fs::write(
        c.cwd.join("usage-limits.json"),
        json!({"answer":{"rateLimits":{"primary":{
            "usedPercent":100,"windowDurationMins":315,"resetsAt":1730948100
        }}}})
        .to_string(),
    )
    .unwrap();
    let reply = wrapper.turn("FAIL:quota").await;
    assert_eq!(scripted_failed_turn(&reply)["limit"]["windowMinutes"], 315);

    let page = history_page(&mut wrapper, json!({})).await;
    assert_eq!(page["latest"], 3);
    assert_eq!(page["turns"][0]["text"], "public final answer");
    for index in 1..=2 {
        assert_eq!(page["turns"][index]["state"], "failed");
        assert_eq!(page["turns"][index]["text"], Value::Null);
    }
    let file = history_location(&c);
    assert_eq!(
        fs::metadata(&file).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let stored = fs::read_to_string(file).unwrap();
    let entries: Vec<Value> = stored
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(json!(entries), page["turns"]);
    for body in [page.to_string(), stored] {
        for excluded in [
            "canary",
            "438291",
            "764812",
            "349821",
            "usage",
            "windowMinutes",
            "client failure:",
            "failedTurn",
            "sentinel-secret",
            parent.path().to_str().unwrap(),
        ] {
            assert!(
                !body.contains(excluded),
                "history contains excluded client data"
            );
        }
    }
    wrapper.close().await;
}

#[tokio::test]
async fn v5_history_outlives_new_conversations_and_runs() {
    let parent = tempfile::tempdir().unwrap();
    let c = config(parent.path(), false);
    let login = history_login(parent.path());
    let mut wrapper = history_wrapper(&c, &login).await;
    assert_eq!(wrapper.turn("first").await["isError"], false);
    assert_eq!(
        wrapper.call("new-conversation", json!({})).await["isError"],
        false
    );
    assert_eq!(wrapper.turn("second").await["isError"], false);
    wrapper
        .begin_request(
            "tools/call",
            json!({"name":"turn","arguments":{"message":"BLOCK"}}),
        )
        .await;
    wait_for(&c.cwd.join("blocked")).await;
    // TERM stops the fake client tree and exits without completing the blocked turn.
    assert_eq!(
        unsafe { libc::kill(wrapper.child.id().unwrap() as i32, libc::SIGTERM) },
        0
    );
    assert_eq!(wrapper.child.wait().await.unwrap().code(), Some(143));
    assert!(
        !entry_names(c.state_dir.as_ref().unwrap())
            .iter()
            .any(|name| name.starts_with(".client-"))
    );
    let mut wrapper = history_wrapper(&c, &login).await;
    let page = history_page(&mut wrapper, json!({})).await;
    assert_eq!(page["latest"], 3);
    for (index, state) in ["completed", "completed", "interrupted"]
        .into_iter()
        .enumerate()
    {
        assert_eq!(page["turns"][index]["index"], index + 1);
        assert_eq!(page["turns"][index]["state"], state);
    }
    assert_eq!(page["turns"][2]["endedAt"], Value::Null);
    assert_eq!(page["turns"][2]["text"], Value::Null);
    assert_eq!(wrapper.turn("in the new run").await["isError"], false);
    let page = history_page(&mut wrapper, json!({"since":3})).await;
    assert_eq!(page["latest"], 4);
    assert_eq!(page["turns"][0]["index"], 4);
    wrapper.close().await;
}

#[tokio::test]
async fn v5_history_write_and_read_refusals() {
    let parent = tempfile::tempdir().unwrap();
    let c = config(parent.path(), false);
    let login = history_login(parent.path());
    let file = history_location(&c);
    fs::create_dir(&file).unwrap();
    let mut wrapper = history_wrapper(&c, &login).await;
    let refusal = wrapper.turn("first").await;
    assert_eq!(refusal["isError"], true);
    assert_eq!(
        refusal["content"][0]["text"],
        "history (history.jsonl): cannot keep this turn in CONDUIT_HOME; no client started, the conversation is unchanged; call again once it is writable"
    );
    assert!(!c.cwd.join("client-started").exists());
    let refusal = wrapper.call("history", json!({})).await;
    assert_eq!(refusal["isError"], true);
    assert_eq!(
        refusal["content"][0]["text"],
        "history (history.jsonl): cannot read the history in CONDUIT_HOME"
    );
    fs::remove_dir(&file).unwrap();
    assert_eq!(wrapper.turn("first").await["isError"], false);
    assert_eq!(history_page(&mut wrapper, json!({})).await["latest"], 1);

    let turn = wrapper
        .begin_request(
            "tools/call",
            json!({"name":"turn","arguments":{"message":"BLOCK"}}),
        )
        .await;
    wait_for(&c.cwd.join("blocked")).await;
    let saved = file.with_extension("saved");
    fs::rename(&file, &saved).unwrap();
    fs::create_dir(&file).unwrap();
    fs::write(c.cwd.join("release"), "").unwrap();
    assert_eq!(wrapper.reply_to(turn).await["result"]["isError"], false);
    fs::remove_dir(&file).unwrap();
    fs::rename(saved, file).unwrap();
    let page = history_page(&mut wrapper, json!({})).await;
    assert_eq!(page["turns"][1]["state"], "interrupted");
    assert_eq!(page["turns"][1]["endedAt"], Value::Null);
    wrapper.close().await;
}

#[tokio::test]
async fn v5_history_preserves_turn_text_quoting_an_excluded_event() {
    let parent = tempfile::tempdir().unwrap();
    let c = config(parent.path(), false);
    let login = history_login(parent.path());
    let mut wrapper = history_wrapper(&c, &login).await;
    let prompt = "HISTORY-QUOTED command-output-canary";
    let answer = "The final answer quotes command-output-canary.";
    assert_eq!(
        wrapper.turn(prompt).await["structuredContent"]["text"],
        answer
    );
    let page = history_page(&mut wrapper, json!({})).await;
    let stored = fs::read_to_string(history_location(&c)).unwrap();
    let entry: Value = serde_json::from_str(&stored).unwrap();
    assert_eq!(entry, page["turns"][0]);
    assert_eq!(entry["message"], prompt);
    assert_eq!(entry["text"], answer);
    assert_eq!(stored.matches("command-output-canary").count(), 2);
    for excluded in [
        "tool-command-canary",
        "mcp-call-canary",
        "mcp-result-canary",
        "file-change-canary",
        "reasoning-canary",
        "438291",
    ] {
        assert!(
            !stored.contains(excluded),
            "an excluded event entered history"
        );
    }
    wrapper.close().await;
}

#[tokio::test]
async fn v5_history_does_not_record_late_output_schema_refusals() {
    let parent = tempfile::tempdir().unwrap();
    let mut c = config(parent.path(), false);
    c.env.insert(
        "AGENT_OUTPUT_SCHEMA".into(),
        json!({"type":"object"}).to_string(),
    );
    let login = history_login(parent.path());
    let mut wrapper = history_wrapper(&c, &login).await;
    let schema = c.cwd.join("output-schema.json");
    fs::remove_file(&schema).unwrap();
    fs::create_dir(&schema).unwrap();

    let refusal = wrapper.turn("refused before launch").await;
    assert_eq!(refusal["isError"], true);
    assert!(
        refusal["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("invalid configuration: cannot prepare run files")
    );
    assert!(!c.cwd.join("client-started").exists());
    assert_eq!(
        history_page(&mut wrapper, json!({})).await,
        json!({"turns":[],"latest":0})
    );
    assert!(!history_location(&c).exists());

    fs::remove_dir(schema).unwrap();
    assert_eq!(wrapper.turn("first kept turn").await["isError"], false);
    let page = history_page(&mut wrapper, json!({})).await;
    assert_eq!(page["latest"], 1);
    assert_eq!(page["turns"][0]["message"], "first kept turn");
    wrapper.close().await;
}

#[tokio::test]
async fn v5_history_rejects_invalid_persisted_timestamps() {
    let parent = tempfile::tempdir().unwrap();
    let c = config(parent.path(), false);
    let login = history_login(parent.path());
    let mut wrapper = history_wrapper(&c, &login).await;
    let file = history_location(&c);
    let entry = json!({
        "index":1,"invocation":null,"caller":null,"message":"prompt","text":"answer",
        "state":"completed","startedAt":"2024-02-29T10:11:12.123Z",
        "endedAt":"2024-02-29T10:11:13+00:00"
    });
    fs::write(&file, format!("{entry}\n")).unwrap();
    assert_eq!(
        history_page(&mut wrapper, json!({})).await["turns"][0],
        entry
    );
    for (key, timestamp) in [
        ("startedAt", "not a date"),
        ("startedAt", "2026-02-29T10:11:12Z"),
        ("startedAt", "2026-01-01T10:11:12.Z"),
        ("endedAt", "2026-04-31T10:11:12Z"),
        ("endedAt", "2026-01-01T24:00:00Z"),
        ("endedAt", "2026-01-01T10:11:12+01:00"),
        ("endedAt", "2026-01-01T10:11:12"),
    ] {
        let mut invalid = entry.clone();
        invalid[key] = json!(timestamp);
        fs::write(&file, format!("{invalid}\n")).unwrap();
        let reply = wrapper.call("history", json!({})).await;
        assert_eq!(reply["isError"], true, "history accepted {key}={timestamp}");
        assert_eq!(
            reply["content"][0]["text"],
            "history (history.jsonl): cannot read the history in CONDUIT_HOME"
        );
    }
    assert!(!c.cwd.join("client-started").exists());
    wrapper.close().await;
}

#[tokio::test]
async fn v5_history_names_invalid_file_and_its_remedy() {
    let parent = tempfile::tempdir().unwrap();
    let c = config(parent.path(), false);
    let login = history_login(parent.path());
    let file = history_location(&c);
    let mut wrapper = history_wrapper(&c, &login).await;

    for invalid in ["malformed fixture line\n", "{}\n"] {
        fs::write(&file, invalid).unwrap();
        let launch = wrapper.turn("cannot be kept").await;
        assert_eq!(launch["isError"], true);
        assert_eq!(
            launch["content"][0]["text"],
            "history (history.jsonl): the history in CONDUIT_HOME is invalid; no client started, the conversation is unchanged; retire the Agent to remove it"
        );
        assert!(!c.cwd.join("client-started").exists());
        let page = wrapper.call("history", json!({})).await;
        assert_eq!(page["isError"], true);
        assert_eq!(
            page["content"][0]["text"],
            "history (history.jsonl): the history in CONDUIT_HOME is invalid; retire the Agent to remove it"
        );
        assert_eq!(fs::read_to_string(&file).unwrap(), invalid);
    }
    assert_eq!(wrapper.call("retire", json!({})).await["isError"], false);
    assert!(!file.exists());
    wrapper.close().await;
}

#[tokio::test]
async fn v5_history_distinguishes_home_configuration_from_a_lapsed_login() {
    let parent = tempfile::tempdir().unwrap();
    let c = config(parent.path(), false);
    let login = history_login(parent.path());
    let mut wrapper = history_wrapper(&c, &login).await;
    let home = c.state_dir.as_ref().unwrap().join(HOME_NAME);
    fs::create_dir(&home).unwrap();
    let dotenv = home.join(".env");
    fs::write(&dotenv, "fixture").unwrap();
    let refusal = wrapper.turn("home refused").await;
    assert_eq!(refusal["isError"], true);
    assert!(
        refusal["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("home holds a .env")
    );
    fs::remove_file(dotenv).unwrap();
    assert_eq!(
        history_page(&mut wrapper, json!({})).await,
        json!({"turns":[],"latest":0})
    );

    fs::remove_file(login.join("codex-home/auth.json")).unwrap();
    let lapse = wrapper.turn("login lapsed").await;
    assert_eq!(lapse["resultType"], "input_required");
    assert!(!c.cwd.join("client-started").exists());
    let page = history_page(&mut wrapper, json!({})).await;
    assert_eq!(page["latest"], 1);
    assert_eq!(page["turns"][0]["message"], "login lapsed");
    assert_eq!(page["turns"][0]["state"], "failed");
    wrapper.close().await;
}

#[tokio::test]
async fn v5_retire_removes_the_history() {
    for removal_fails in [false, true] {
        let parent = tempfile::tempdir().unwrap();
        let c = config(parent.path(), false);
        let login = history_login(parent.path());
        let mut wrapper = history_wrapper(&c, &login).await;
        assert_eq!(wrapper.turn("initial").await["isError"], false);
        let file = history_location(&c);
        let home = c.state_dir.as_ref().unwrap().join(HOME_NAME);
        fs::write(home.join("fixture"), "").unwrap();
        if removal_fails {
            fs::remove_file(&file).unwrap();
            fs::create_dir(&file).unwrap();
            fs::write(file.join("fixture"), "").unwrap();
        }
        let reply = wrapper.call("retire", json!({})).await;
        assert_eq!(reply["isError"], removal_fails);
        if removal_fails {
            assert_eq!(
                reply["content"][0]["text"],
                "client stopped; history (history.jsonl): cannot remove the history in CONDUIT_HOME; the home was not emptied"
            );
            assert!(home.join("fixture").is_file());
        } else {
            assert_eq!(
                reply["content"][0]["text"],
                "client stopped, its history removed and its home emptied; the login was left to its login Resource"
            );
            assert!(entry_names(&home).is_empty());
            assert!(!file.exists());
        }
        let retired = wrapper.call("history", json!({})).await;
        assert_eq!(retired["isError"], true);
        assert_eq!(
            retired["content"][0]["text"],
            "history: session retired; its history is no longer served"
        );
        assert_eq!(wrapper.turn("after retirement").await["isError"], true);
        assert_eq!(file.exists(), removal_fails);
        wrapper.close().await;
    }
}

const LIMITS_MEMBER: &str = "io.github.shrav-k.conduit/limits";

fn guard_levers() -> Value {
    json!({"billing":"included", "paidUsage":"refuse", "whenUnknown":"hold",
        "staleAfterMinutes":15, "windows":{"default":{"warnAt":80,"refuseAt":90}}})
}

fn guard_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

fn guard_time(age: i64) -> String {
    guard_timestamp(guard_now() - age)
}

fn guard_timestamp(seconds: i64) -> String {
    let mut tm = unsafe { std::mem::zeroed::<libc::tm>() };
    assert!(!unsafe { libc::gmtime_r(&seconds, &mut tm) }.is_null());
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min,
        tm.tm_sec
    )
}

fn guard_answer(percent: u64) -> Value {
    json!({"ordinaryUsageAllowed":true, "paidUsage":{"possible":false,"inUse":false}, "rateLimitsByLimitId":{"codex":{
        "primary":{"windowDurationMins":15,"usedPercent":percent,"resetsAt":4102444800_i64},
        "secondary":null, "credits":{"hasCredits":false,"unlimited":false},
        "spendControlReached":false}}})
}

fn guard_kept(age: i64) -> Value {
    guard_kept_at(guard_now(), age)
}

fn guard_kept_at(now: i64, age: i64) -> Value {
    let time = guard_timestamp(now - age);
    json!({"state":"observed", "newest":{"observedAt":time,"usageAllowed":true,"paidUsage":{"possible":false,"inUse":false,"resetsAt":null}},
        "signals":{"usageAllowed":{"value":true,"observedAt":time}},
        "windows":[{"id":"codex/codex/15m","windowMinutes":15,"usedPercent":50,
            "state":"allowed","resetsAt":guard_timestamp(now + 3600),"scope":null,"observedAt":time}]})
}

// Write before starting the scripted worker to select its in-process reader.
// Each call still crosses the wrapper's MCP boundary.
fn guard_read(c: &Config, answer: Value, observed: i64) {
    fs::write(
        c.cwd.join("guard-read.json"),
        serde_json::to_vec(&(answer, observed)).unwrap(),
    )
    .unwrap();
}

async fn guard_wrapper(c: &Config) -> LoginTestWrapper {
    LoginTestWrapper::start_with_args(c, ["--login-resource", "--guard"], None, Some(&c.program))
        .await
}

async fn guard_call(
    wrapper: &mut LoginTestWrapper,
    levers: Value,
    limits: Value,
    previous: Value,
) -> Value {
    wrapper
        .call(
            "guard",
            json!({"levers":levers,"limits":limits,"previous":previous}),
        )
        .await
}

fn guard_report(result: &Value) -> &Value {
    assert_ne!(result["isError"], true);
    let report = &result["structuredContent"]["guard"];
    let keys: Vec<_> = report
        .as_object()
        .expect("guard report")
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        keys,
        [
            "allow",
            "cannotTell",
            "lever",
            "lifts",
            "observedAt",
            "paidUsage",
            "reason",
            "singleUse",
            "source",
            "validForSeconds",
            "window"
        ]
    );
    let allowed = report["allow"] == true;
    assert_eq!(report["lifts"].is_null(), allowed);
    if allowed {
        assert!(
            ["within-levers", "warning", "cannot-tell"]
                .contains(&report["reason"].as_str().unwrap())
        );
    } else {
        assert!(!["within-levers", "warning"].contains(&report["reason"].as_str().unwrap()));
    }
    assert_eq!(
        report["lever"].is_null(),
        report["reason"] == "within-levers"
    );
    if ["warning", "threshold"].contains(&report["reason"].as_str().unwrap()) {
        assert!(report["window"].is_object());
    }
    assert_eq!(
        report["cannotTell"].is_string(),
        report["reason"] == "cannot-tell"
    );
    let valid = report["validForSeconds"].as_u64().unwrap();
    if report["singleUse"] == true {
        assert!(allowed);
        assert_eq!(valid, 0);
    } else {
        assert!((1..=604800).contains(&valid));
    }
    report
}

#[tokio::test]
async fn guard_observes_the_reader_and_retries_failed_probes() {
    let parent = tempfile::tempdir().unwrap();
    let mut c = config(parent.path(), false);
    distinct_outer_homes(&mut c);
    let fixture = c.program.clone();
    let launcher = parent.path().join("delayed");
    native_fixture(&launcher, FORWARD);
    let reader = npm_install(&mut c, &launcher, "nested");
    fs::write(c.cwd.join("wait-for-child"), []).unwrap();
    let install = |version: &str| {
        fs::copy(&fixture, c.cwd.join("new")).unwrap();
        fs::rename(c.cwd.join("new"), &reader).unwrap();
        fs::write(c.cwd.join("reader-version"), version).unwrap();
    };
    install("0.177.3");
    fs::write(
        c.cwd.join("usage-limits.json"),
        json!({"answer":guard_answer(40)}).to_string(),
    )
    .unwrap();
    let mut wrapper = guard_wrapper(&c).await;
    for (version, replace, fail) in [
        ("0.177.3", false, false),
        ("0.177.3", false, false),
        ("0.177.4", true, false),
        ("0.177.5", true, true),
        ("0.177.5", false, false),
    ] {
        if replace {
            install(version);
        }
        if fail {
            fs::write(c.cwd.join("fail-probe"), []).unwrap();
        }
        let result = guard_call(
            &mut wrapper,
            guard_levers(),
            json!({"state":"unknown","windows":[]}),
            Value::Null,
        )
        .await;
        let report = guard_report(&result);
        assert_eq!(
            report["reason"],
            if fail { "cannot-tell" } else { "within-levers" }
        );
        if fail {
            assert!(report["source"]["client"].is_null());
            assert!(result["_meta"].get(LIMITS_MEMBER).is_none());
            fs::remove_file(c.cwd.join("fail-probe")).unwrap();
        } else {
            assert_eq!(report["source"]["client"]["version"], version);
            assert_eq!(result["_meta"][LIMITS_MEMBER]["client"]["version"], version);
        }
    }
    // The same path in a new managed directory is a different cache key.
    let home = c.state_dir.as_ref().unwrap().join("codex-home");
    fs::rename(&home, home.with_file_name("prior-home")).unwrap();
    fs::DirBuilder::new().mode(0o700).create(&home).unwrap();
    let next = guard_call(
        &mut wrapper,
        guard_levers(),
        json!({"state":"unknown","windows":[]}),
        Value::Null,
    )
    .await;
    assert_eq!(
        guard_report(&next)["source"]["client"]["version"],
        "0.177.5"
    );
    fs::copy(&launcher, c.cwd.join("new")).unwrap();
    fs::rename(c.cwd.join("new"), &reader).unwrap();
    let refused = guard_call(
        &mut wrapper,
        guard_levers(),
        json!({"state":"unknown","windows":[]}),
        Value::Null,
    )
    .await;
    assert!(guard_report(&refused)["source"]["client"].is_null());
    assert!(refused["_meta"].get(LIMITS_MEMBER).is_none());
    assert!(!c.cwd.join("entry-started").exists());
    wrapper.close().await;
    assert_eq!(
        fs::read_to_string(c.cwd.join("readers")).unwrap(),
        "0.177.3\n0.177.3\n0.177.4\n0.177.5\n0.177.5\n"
    );
    assert_eq!(
        fs::read_to_string(c.cwd.join("probes")).unwrap(),
        "0.177.3\n0.177.4\n0.177.5\n0.177.5\n0.177.5\n"
    );
}

#[tokio::test]
async fn guard_hook_reads_the_documented_shape() {
    let parent = tempfile::tempdir().unwrap();
    let mut c = config(parent.path(), false);
    distinct_outer_homes(&mut c);
    c.env.insert(
        REFRESH_OVERRIDE_VARIABLE.into(),
        "https://template-refresh.invalid".into(),
    );
    c.env.insert(
        REVOKE_OVERRIDE_VARIABLE.into(),
        "https://template-revoke.invalid".into(),
    );
    let mut wrapper = guard_wrapper(&c).await;
    let tools = wrapper.request("tools/list", json!({})).await;
    let mut names: Vec<_> = tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "account",
            "guard",
            "retire",
            "set-guard",
            "sign-in",
            "sign-out"
        ]
    );
    let home = c.state_dir.as_ref().unwrap().join("codex-home");
    fs::create_dir_all(&home).unwrap();
    expect_version_home(&c, &home);
    // An empty placeholder has no credential to read.
    fs::write(home.join("auth.json"), []).unwrap();
    let mut documented = guard_answer(40);
    documented["paidUsage"]["possible"] = json!(true);
    documented["rateLimitsByLimitId"]["codex"]["credits"] =
        json!({"hasCredits":true,"unlimited":false,"balance":"fake-balance"});
    documented["rateLimitsByLimitId"]["codex_other"] = json!({
        "primary":{"windowDurationMins":60,"usedPercent":10,"resetsAt":4102444800_i64}});
    documented["rateLimits"] = documented["rateLimitsByLimitId"]["codex"].clone();
    for key in [
        "individualLimit",
        "planType",
        "limitName",
        "accountId",
        "rateLimitResetCredits",
    ] {
        documented[key] = json!(format!("fake-{key}"));
        documented["rateLimitsByLimitId"]["codex"][key] = json!(format!("fake-{key}"));
    }
    let mut probed = guard_answer(0);
    probed["rateLimitsByLimitId"]["codex"]["primary"]["windowDurationMins"] = json!(10080);
    for (answer, ids, possible) in [
        (
            documented,
            vec!["codex/codex/15m", "codex/codex-other/60m"],
            true,
        ),
        (probed, vec!["codex/codex/10080m"], false),
    ] {
        fs::write(
            c.cwd.join("usage-limits.json"),
            json!({"answer":answer}).to_string(),
        )
        .unwrap();
        let result = guard_call(
            &mut wrapper,
            guard_levers(),
            json!({"state":"unknown","windows":[]}),
            Value::Null,
        )
        .await;
        let report = guard_report(&result);
        assert_eq!(report["reason"], "within-levers");
        assert_eq!(
            report["paidUsage"],
            json!({"possible":possible,"inUse":false,"resetsAt":null})
        );
        assert!([899, 900].contains(&report["validForSeconds"].as_u64().unwrap()));
        let limits = &result["_meta"][LIMITS_MEMBER];
        assert_eq!(
            limits["client"],
            json!({"name":"codex","version":"0.177.3"})
        );
        assert_eq!(
            report["source"],
            json!({"client":limits["client"],"method":"account/rateLimits/read"})
        );
        assert_eq!(
            limits["windows"]
                .as_array()
                .unwrap()
                .iter()
                .map(|w| w["id"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ids
        );
        assert_eq!(limits["paidUsage"], report["paidUsage"]);
        assert!(limits.get("windowsOmitted").is_none());
        assert!(!result.to_string().contains("fake-"));
        assert_eq!(fs::metadata(home.join("auth.json")).unwrap().len(), 0);
    }
    let log = account_log(&c.cwd, "rate-limit-requests.jsonl");
    assert_eq!(log.len(), 6);
    for batch in log.chunks_exact(3) {
        assert_eq!(
            batch
                .iter()
                .map(|r| r["method"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["initialize", "initialized", "account/rateLimits/read"]
        );
        assert_eq!(
            batch[2]["params"],
            json!({"excludeResetCreditDetails":true})
        );
        assert_eq!(batch[2]["refreshBlocked"], true);
        assert_eq!(batch[2]["revokeAbsent"], true);
        assert_eq!(batch[2]["homeMatches"], true);
    }
    assert_eq!(
        fs::read_to_string(c.cwd.join("version-invocations"))
            .unwrap()
            .lines()
            .count(),
        1
    );
    tokio::time::timeout(Duration::from_secs(60), wrapper.close())
        .await
        .unwrap();
    for case in ["version-unread", "cannot-start"] {
        let parent = tempfile::tempdir().unwrap();
        let mut c = config(parent.path(), false);
        if case == "cannot-start" {
            c.program = c.cwd.join("absent-client");
        }
        fs::write(c.cwd.join("exec-version"), "unread-version").unwrap();
        fs::write(
            c.cwd.join("usage-limits.json"),
            json!({"answer":guard_answer(0)}).to_string(),
        )
        .unwrap();
        let mut wrapper = guard_wrapper(&c).await;
        let result = guard_call(
            &mut wrapper,
            guard_levers(),
            json!({"state":"unknown","windows":[]}),
            Value::Null,
        )
        .await;
        let report = guard_report(&result);
        assert_eq!(report["reason"], "cannot-tell");
        assert!(report["source"]["client"].is_null());
        assert!(result["_meta"].get(LIMITS_MEMBER).is_none());
        tokio::time::timeout(Duration::from_secs(60), wrapper.close())
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn guard_hook_decides_on_kept_limits_without_reading() {
    let parent = tempfile::tempdir().unwrap();
    let c = config(parent.path(), false);
    let mut wrapper = guard_wrapper(&c).await;
    let result = guard_call(&mut wrapper, guard_levers(), guard_kept(120), Value::Null).await;
    let report = guard_report(&result);
    assert_eq!(report["reason"], "within-levers");
    assert!([779, 780].contains(&report["validForSeconds"].as_u64().unwrap()));
    assert_eq!(report["source"], json!({"client":null,"method":"limits"}));
    assert!(result["_meta"].get(LIMITS_MEMBER).is_none());
    assert!(!c.cwd.join("version-invocations").exists());
    assert!(!c.cwd.join("rate-limit-read").exists());
    let mut fractional = guard_kept(120);
    let stamp = fractional["newest"]["observedAt"]
        .as_str()
        .unwrap()
        .replace('Z', ".125Z");
    fractional["newest"]["observedAt"] = json!(stamp);
    fractional["signals"]["usageAllowed"]["observedAt"] = json!(stamp);
    fractional["windows"][0]["observedAt"] = json!(stamp);
    let result = guard_call(&mut wrapper, guard_levers(), fractional, Value::Null).await;
    assert_eq!(guard_report(&result)["observedAt"], stamp);
    assert!(!c.cwd.join("version-invocations").exists());
    fs::write(
        c.cwd.join("usage-limits.json"),
        json!({"answer":guard_answer(0)}).to_string(),
    )
    .unwrap();
    let mut stale_signal = guard_kept(120);
    stale_signal["newest"]["usageAllowed"] = Value::Null;
    stale_signal["signals"]["usageAllowed"]["observedAt"] = json!(guard_time(960));
    for limits in [stale_signal, guard_kept(960)] {
        let result = guard_call(&mut wrapper, guard_levers(), limits, Value::Null).await;
        assert_eq!(guard_report(&result)["reason"], "within-levers");
        assert!(result["_meta"][LIMITS_MEMBER].is_object());
    }
    assert_eq!(account_log(&c.cwd, "rate-limit-requests.jsonl").len(), 6);
    tokio::time::timeout(Duration::from_secs(60), wrapper.close())
        .await
        .unwrap();
}

#[tokio::test]
async fn guard_hook_kept_null_overrides_retained_usage() {
    let parent = tempfile::tempdir().unwrap();
    let c = config(parent.path(), false);
    let mut wrapper = guard_wrapper(&c).await;
    for case in ["within", "reached", "threshold", "paid-possible"] {
        for retained in [true, false] {
            let mut limits = guard_kept(120);
            limits["newest"] = json!({"observedAt":guard_time(1),"usageAllowed":null});
            limits["signals"]["usageAllowed"]["value"] = json!(retained);
            let mut levers = guard_levers();
            match case {
                "reached" => {
                    limits["windows"][0]["usedPercent"] = json!(100);
                    limits["windows"][0]["state"] = json!("reached");
                }
                "threshold" => limits["windows"][0]["usedPercent"] = json!(92),
                "paid-possible" => {
                    levers["paidUsage"] = json!("refuse-if-possible");
                    limits["signals"]["paidUsage"]["possible"] =
                        json!({"value":true,"observedAt":guard_time(120)});
                }
                _ => {}
            }
            let result =
                guard_call(&mut wrapper, levers.clone(), limits.clone(), Value::Null).await;
            let report = guard_report(&result);
            assert_eq!(report["allow"], false, "{case}, retained {retained}");
            assert_eq!(report["reason"], "cannot-tell", "{case}");
            assert_eq!(report["cannotTell"], "not-reported");
            assert_eq!(
                report["lever"],
                json!({"pointer":"/guard/whenUnknown","value":"hold"})
            );
            assert_eq!(
                report["observedAt"],
                limits["signals"]["usageAllowed"]["observedAt"]
            );
            assert_eq!(report["lifts"], "newer-report");
            assert_eq!(report["validForSeconds"], 900);
            assert_eq!(report["singleUse"], false);
            assert_eq!(report["source"], json!({"client":null,"method":"limits"}));
            assert!(report["window"].is_null());
            assert!(result["_meta"].get(LIMITS_MEMBER).is_none());

            levers["whenUnknown"] = json!("one-trial");
            let result =
                guard_call(&mut wrapper, levers.clone(), limits.clone(), Value::Null).await;
            let trial = guard_report(&result);
            assert_eq!(trial["reason"], "cannot-tell");
            assert_eq!(trial["allow"], true);
            assert_eq!(trial["singleUse"], true);
            assert_eq!(trial["validForSeconds"], 0);
            let result =
                guard_call(&mut wrapper, levers.clone(), limits.clone(), trial.clone()).await;
            assert_eq!(guard_report(&result)["allow"], false);

            levers["billing"] = json!("paid-from-first-token");
            let result = guard_call(&mut wrapper, levers, limits, Value::Null).await;
            let report = guard_report(&result);
            assert_eq!(report["reason"], "paid-from-first-token");
            assert_eq!(report["source"], json!({"client":null,"method":"levers"}));
            assert!(report["observedAt"].is_null());
        }
    }
    assert!(!c.cwd.join("version-invocations").exists());
    assert!(!c.cwd.join("rate-limit-read").exists());
    tokio::time::timeout(Duration::from_secs(60), wrapper.close())
        .await
        .unwrap();
}

#[tokio::test]
async fn guard_hook_follows_its_decision_order() {
    let parent = tempfile::tempdir().unwrap();
    let c = config(parent.path(), false);
    let mut wrapper = guard_wrapper(&c).await;
    let unknown = json!({"state":"unknown","windows":[]});
    let mut previous = Value::Null;
    for case in [
        "billing",
        "credits",
        "spent",
        "reached",
        "threshold",
        "warning",
        "prefix",
        "omitted",
        "null",
        "error",
        "error-again",
        "trial",
        "trial-again",
        "trial-new",
        "allow",
    ] {
        let mut levers = guard_levers();
        let mut answer = guard_answer(0);
        let limits = unknown.clone();
        let mut script = json!({});
        let (reason, allow, pointer, value, window, cannot, lifts, valid, single) = match case {
            "billing" => {
                levers["billing"] = json!("paid-from-first-token");
                (
                    "paid-from-first-token",
                    false,
                    "/guard/billing",
                    json!("paid-from-first-token"),
                    false,
                    None,
                    Some("lever-change"),
                    900,
                    false,
                )
            }
            "credits" => {
                answer["paidUsage"]["possible"] = json!(true);
                levers["paidUsage"] = json!("refuse-if-possible");
                answer["rateLimitsByLimitId"]["codex"]["credits"]["hasCredits"] = json!(true);
                (
                    "paid-possible",
                    false,
                    "/guard/paidUsage",
                    json!("refuse-if-possible"),
                    false,
                    None,
                    Some("newer-report"),
                    900,
                    false,
                )
            }
            "spent" | "reached" => {
                if case == "spent" {
                    answer["ordinaryUsageAllowed"] = json!(false);
                } else {
                    answer["rateLimitsByLimitId"]["codex"]["primary"]["usedPercent"] = json!(100);
                    answer["rateLimitsByLimitId"]["codex"]["primary"]["resetsAt"] = json!(
                        std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .unwrap()
                            .as_secs()
                            + 300
                    );
                }
                (
                    "included-spent",
                    false,
                    "/guard/paidUsage",
                    json!("refuse"),
                    case == "reached",
                    None,
                    Some(if case == "reached" {
                        "at-time"
                    } else {
                        "newer-report"
                    }),
                    if case == "reached" { 300 } else { 900 },
                    false,
                )
            }
            "threshold" | "warning" | "prefix" => {
                answer = guard_answer(92);
                if case == "warning" {
                    levers["windows"]["codex/codex/15m"] = json!({"refuseAt":95});
                }
                if case != "warning" {
                    answer["rateLimitsByLimitId"]["codex"]["primary"]["resetsAt"] = Value::Null;
                }
                if case == "prefix" {
                    levers["windows"]["codex/*"] = json!({"refuseAt":50});
                }
                let warning = case == "warning";
                (
                    if warning { "warning" } else { "threshold" },
                    warning,
                    if warning {
                        "/guard/windows/default/warnAt"
                    } else if case == "prefix" {
                        "/guard/windows/codex~1*/refuseAt"
                    } else {
                        "/guard/windows/default/refuseAt"
                    },
                    json!(if warning {
                        80
                    } else if case == "prefix" {
                        50
                    } else {
                        90
                    }),
                    true,
                    None,
                    if warning { None } else { Some("newer-report") },
                    if warning { 0 } else { 900 },
                    warning,
                )
            }
            _ => {
                answer["ordinaryUsageAllowed"] = Value::Null;
                let mut cannot = "not-reported";
                let mut valid = 900u64;
                let mut single = false;
                let mut allow = false;
                if case == "omitted" {
                    answer["ordinaryUsageAllowed"] = json!(true);
                    answer["rateLimitsByLimitId"]["codex"]["primary"]["windowDurationMins"] =
                        json!(120);
                    answer["rateLimitsByLimitId"]["codex_spark"] =
                        answer["rateLimitsByLimitId"]["codex"].clone();
                }
                if case.starts_with("error") {
                    script["error"] = json!(true);
                    cannot = "read-failed";
                    if case == "error" {
                        valid = 60;
                    }
                }
                if case.starts_with("trial") {
                    levers["whenUnknown"] = json!("one-trial");
                    if case == "trial-new" {
                        answer["ordinaryUsageAllowed"] = json!(true);
                        answer["rateLimitsByLimitId"]["codex"]["primary"]["windowDurationMins"] =
                            json!(120);
                    }
                    single = case != "trial-again";
                    allow = single;
                    if single {
                        valid = 0;
                    }
                }
                if case == "allow" {
                    levers["whenUnknown"] = json!("allow");
                    levers["paidUsage"] = json!("allow");
                    allow = true;
                    valid = 60;
                }
                (
                    "cannot-tell",
                    allow,
                    "/guard/whenUnknown",
                    levers["whenUnknown"].clone(),
                    false,
                    Some(cannot),
                    if allow { None } else { Some("newer-report") },
                    valid,
                    single,
                )
            }
        };
        script["answer"] = answer;
        fs::write(c.cwd.join("usage-limits.json"), script.to_string()).unwrap();
        let result = guard_call(&mut wrapper, levers, limits, previous.clone()).await;
        let report = guard_report(&result);
        assert_eq!(report["reason"], reason, "{case}");
        assert_eq!(report["allow"], allow, "{case}");
        assert_eq!(
            report["lever"],
            json!({"pointer":pointer,"value":value}),
            "{case}"
        );
        assert_eq!(report["window"].is_object(), window, "{case}");
        if window {
            assert_eq!(report["window"]["id"], "codex/codex/15m");
        }
        assert_eq!(report["cannotTell"], json!(cannot), "{case}");
        assert_eq!(report["lifts"], json!(lifts), "{case}");
        assert!(
            [valid, valid.saturating_sub(1)].contains(&report["validForSeconds"].as_u64().unwrap()),
            "{case}"
        );
        assert_eq!(report["singleUse"], single, "{case}");
        if case == "billing" {
            assert!(!c.cwd.join("version-invocations").exists());
            assert!(!c.cwd.join("rate-limit-read").exists());
            assert_eq!(report["source"], json!({"client":null,"method":"levers"}));
            assert!(report["observedAt"].is_null());
        }
        if case == "omitted" {
            assert_eq!(result["_meta"][LIMITS_MEMBER]["windowsOmitted"], 2);
        }
        previous = report.clone();
    }
    for case in [
        "null-overrides-spent",
        "stale",
        "no-windows",
        "fallback",
        "duplicate",
        "paid-null",
        "spend-control",
        "depleted",
        "reached-type",
        "reached-no-reset",
        "threshold-reset",
        "latest-reset",
        "null-reset-latest",
        "two-segment",
        "reset-cap",
        "reset-past",
        "eof",
    ] {
        let mut levers = guard_levers();
        let mut answer = guard_answer(0);
        let mut kept = unknown.clone();
        let mut script = json!({});
        let mut reason = "within-levers";
        let mut cannot = Value::Null;
        let mut lifts = Value::Null;
        match case {
            "null-overrides-spent" => {
                answer = guard_answer(100);
                answer["ordinaryUsageAllowed"] = Value::Null;
                kept = guard_kept(120);
                kept["newest"]["observedAt"] = json!(guard_time(960));
                kept["signals"]["usageAllowed"]["value"] = json!(false);
                reason = "cannot-tell";
                cannot = json!("not-reported");
                lifts = json!("newer-report");
            }
            "stale" => {
                kept = guard_kept(960);
                answer["ordinaryUsageAllowed"] = Value::Null;
                reason = "cannot-tell";
                cannot = json!("stale");
                lifts = json!("newer-report");
            }
            "no-windows" => {
                reason = "cannot-tell";
                cannot = json!("not-reported");
                lifts = json!("newer-report");
                answer["rateLimitsByLimitId"] = json!({});
            }
            "fallback" => {
                answer["rateLimits"] = answer["rateLimitsByLimitId"]["codex"].clone();
                answer["rateLimits"]["limitId"] = json!("codex");
                answer["rateLimitsByLimitId"] = json!({});
            }
            "duplicate" => {
                answer["rateLimitsByLimitId"]["codex"]["secondary"] =
                    answer["rateLimitsByLimitId"]["codex"]["primary"].clone();
                reason = "cannot-tell";
                cannot = json!("not-reported");
                lifts = json!("newer-report");
            }
            "paid-null" => {
                answer["paidUsage"] = json!({"inUse":null});
                levers["paidUsage"] = json!("refuse-if-possible");
                answer["rateLimitsByLimitId"]["codex"]["credits"] = Value::Null;
                reason = "cannot-tell";
                cannot = json!("not-reported");
                lifts = json!("newer-report");
            }
            "spend-control" | "depleted" => {
                answer.as_object_mut().unwrap().remove("paidUsage");
                reason = "cannot-tell";
                cannot = json!("not-reported");
                lifts = json!("newer-report");
                levers["paidUsage"] = json!("refuse-if-possible");
                answer["rateLimitsByLimitId"]["codex"]["credits"]["hasCredits"] = json!(true);
                if case == "spend-control" {
                    answer["rateLimitsByLimitId"]["codex"]["spendControlReached"] = json!(true);
                } else {
                    answer["rateLimitsByLimitId"]["codex"]["rateLimitReachedType"] =
                        json!("workspace_credits_depleted");
                }
            }
            "reached-type" => {
                answer["ordinaryUsageAllowed"] = Value::Null;
                answer["rateLimitsByLimitId"]["codex"]["rateLimitReachedType"] =
                    json!("workspace_member_usage_limit_reached");
                reason = "cannot-tell";
                cannot = json!("not-reported");
                lifts = json!("newer-report");
            }
            "reached-no-reset" => {
                answer = guard_answer(100);
                answer["rateLimitsByLimitId"]["codex"]["primary"]["resetsAt"] = Value::Null;
                reason = "included-spent";
                lifts = json!("newer-report");
            }
            "eof" => {
                script = json!({"delayExit":true,"eof":true});
                reason = "cannot-tell";
                cannot = json!("read-failed");
                lifts = json!("newer-report");
            }
            _ => {
                answer = guard_answer(92);
                reason = "threshold";
                lifts = json!("at-time");
                let unix = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_secs();
                answer["rateLimitsByLimitId"]["codex"]["primary"]["resetsAt"] = json!(unix + 300);
                if case == "reset-cap" {
                    answer["rateLimitsByLimitId"]["codex"]["primary"]["resetsAt"] =
                        json!(unix + 900000);
                } else if case == "reset-past" {
                    answer["rateLimitsByLimitId"]["codex"]["primary"]["resetsAt"] = json!(unix - 1);
                } else if case == "two-segment" {
                    levers["windows"]["codex/*"] = json!({"refuseAt":95});
                    levers["windows"]["codex/codex/*"] = json!({"refuseAt":91});
                } else if case == "latest-reset" || case == "null-reset-latest" {
                    answer["rateLimitsByLimitId"]["codex"]["secondary"] = json!({
                        "windowDurationMins":300,"usedPercent":93,
                        "resetsAt":if case == "latest-reset" {json!(unix + 600)} else {Value::Null}});
                    if case == "null-reset-latest" {
                        lifts = json!("newer-report");
                    }
                }
            }
        }
        script["answer"] = answer;
        fs::write(c.cwd.join("usage-limits.json"), script.to_string()).unwrap();
        let result = guard_call(&mut wrapper, levers, kept, Value::Null).await;
        let report = guard_report(&result);
        assert_eq!(report["reason"], reason, "{case}");
        assert_eq!(report["cannotTell"], cannot, "{case}");
        assert_eq!(report["lifts"], lifts, "{case}");
        let member = &result["_meta"][LIMITS_MEMBER];
        match case {
            "no-windows" => assert_eq!(member["noWindows"], "no-event"),
            "fallback" => assert_eq!(member["windows"][0]["id"], "codex/codex/15m"),
            "duplicate" => {
                assert_eq!(member["windowsOmitted"], 2);
                assert_eq!(member["windows"], json!([]));
                assert!(member.get("noWindows").is_none());
            }
            "paid-null" => assert_eq!(
                member["paidUsage"],
                json!({"possible":null,"inUse":null,"resetsAt":null})
            ),
            "spend-control" | "depleted" => assert!(member.get("paidUsage").is_none()),
            "latest-reset" | "null-reset-latest" => {
                assert_eq!(report["window"]["id"], "codex/codex/300m")
            }
            "two-segment" => assert_eq!(
                report["lever"]["pointer"],
                "/guard/windows/codex~1codex~1*/refuseAt"
            ),
            "reset-cap" => assert_eq!(report["validForSeconds"], 604800),
            "reset-past" => assert_eq!(report["validForSeconds"], 1),
            "eof" => {
                assert!(member.is_null());
                assert_eq!(report["validForSeconds"], 60);
            }
            _ => {}
        }
    }
    tokio::time::timeout(Duration::from_secs(60), wrapper.close())
        .await
        .unwrap();
}

// Keep Tokio from skipping to the next deadline during real process I/O.
// Wall time bounds a stalled fixture only.
async fn while_paused<T>(step: &str, work: impl Future<Output = T>) -> T {
    let started = std::time::Instant::now();
    tokio::pin!(work);
    loop {
        tokio::select! {
            biased;
            result = &mut work => return result,
            _ = tokio::task::yield_now() => {
                assert!(started.elapsed() < Duration::from_secs(30), "stalled at {step}");
            }
        }
    }
}

async fn checkpoint<T>(step: &str, check: impl Future, ready: impl Fn() -> Option<T>) -> T {
    tokio::pin!(check);
    while_paused(
        step,
        std::future::poll_fn(|cx| {
            if let Some(value) = ready() {
                return std::task::Poll::Ready(value);
            }
            assert!(
                check.as_mut().poll(cx).is_pending(),
                "finished before {step}"
            );
            std::task::Poll::Pending
        }),
    )
    .await
}

// client_provenance is a function pointer called on a blocking worker.
// Give each test its own rendezvous, including when libtest runs them together.
struct ProbePause(std::sync::Mutex<Option<std::sync::mpsc::Receiver<()>>>);

impl ProbePause {
    const fn new() -> Self {
        Self(std::sync::Mutex::new(None))
    }

    fn hold(&self) {
        let resume = self.0.lock().unwrap().take().unwrap();
        resume.recv_timeout(Duration::from_secs(60)).unwrap();
    }

    async fn reach(&self, check: impl Future) -> std::sync::mpsc::Sender<()> {
        let (resume, wait) = std::sync::mpsc::channel();
        *self.0.lock().unwrap() = Some(wait);
        checkpoint("client verification", check, || {
            self.0.lock().unwrap().is_none().then_some(())
        })
        .await;
        resume
    }
}

#[tokio::test(start_paused = true)]
async fn guard_verifies_the_reader_within_the_read_deadline() {
    static PROBE: ProbePause = ProbePause::new();
    async fn read<const RUNNING: bool>() {
        let parent = tempfile::tempdir().unwrap();
        let mut c = login_config(parent.path());
        c.client_provenance = |pid, file| {
            if pid.is_some() == RUNNING {
                PROBE.hold();
            }
            scripted::fixture(pid, file)
        };
        prepare(&c).unwrap();
        fs::write(
            c.cwd.join("usage-limits.json"),
            json!({"answer":guard_answer(21)}).to_string(),
        )
        .unwrap();
        let read = c.cwd.join("rate-limit-read");
        let hold = c.cwd.join("hold-reply");
        fs::write(&hold, []).unwrap();
        let mut session = Session::new(c);
        let guard = session.enable_guard();
        let mut levers = guard_levers();
        levers["staleAfterMinutes"] = json!(1);
        let args = json!({"levers":levers,"limits":guard_kept(0),"previous":null,"roleMargins":[]});
        let check = guard.ask(args.as_object().unwrap());
        tokio::pin!(check);
        let resume = PROBE.reach(&mut check).await;
        // Cross the ordinary cap with the selected check still pending.
        tokio::time::advance(Duration::from_millis(5100)).await;
        tokio::select! {
            biased;
            _ = &mut check => panic!("guard expired during verification (running={RUNNING})"),
            _ = tokio::task::yield_now() => resume.send(()).unwrap(),
        }
        let pid = guard_request_pid(&read, &mut check).await;
        release_reply(&hold, pid).await;
        let reply = while_paused("guard reply", check).await.unwrap();
        let report = guard_report(&reply);
        assert_eq!(report["allow"], true, "running={RUNNING}, {report}");
        assert_eq!(report["reason"], "within-levers");
        assert_eq!(report["source"]["client"]["version"], "0.177.3");
        assert_eq!(
            reply["_meta"][LIMITS_MEMBER]["windows"][0]["usedPercent"],
            21.0
        );
        session.shutdown().await;
    }
    read::<false>().await;
    read::<true>().await;
}

#[tokio::test(start_paused = true)]
async fn ordinary_checks_keep_their_own_deadline() {
    static PROBE: ProbePause = ProbePause::new();
    // The worker has ten seconds and logout has sixty. Neither gets the
    // guard's fifteen seconds to check a client. No work may start on error.
    let worker = tempfile::tempdir().unwrap();
    let login = tempfile::tempdir().unwrap();
    let turn = worker_config(worker.path(), false);
    let mut resource = login_config(login.path());
    fs::write(turn.cwd.join("exec-version"), "@hold").unwrap();
    resource.client_provenance = |pid, file| {
        PROBE.hold();
        scripted::fixture(pid, file)
    };
    let mut agent = Session::new(turn.clone());
    let mut holder = Session::new(resource.clone());
    let work = agent.turn("ORDER-260:{\"error\":\"usage limit\"}");
    let logout = holder.retire();
    tokio::pin!(work, logout);
    let resume = PROBE.reach(&mut logout).await;
    let version = turn.cwd.join("version-invocations");
    checkpoint("worker version probe", &mut work, || {
        version.is_file().then_some(())
    })
    .await;
    // The silent probe and the blocked logout check must both time out
    // without spending the worker's ten seconds or the logout's sixty.
    tokio::time::advance(Duration::from_millis(5100)).await;
    let (work, logout) = while_paused("five-second client cap", async {
        tokio::join!(work, logout)
    })
    .await;
    resume.send(()).unwrap();
    let error = work.unwrap_err();
    assert!(!error.is::<FailedTurn>());
    assert!(error.to_string().contains("gave no version"));
    assert!(turn.cwd.join("version-invocations").is_file());
    assert!(!turn.cwd.join("client-started").exists());
    assert!(logout.unwrap_err().to_string().contains(
        "client logout did not start. client: codex executable changed or could not be verified"
    ));
    assert!(!resource.cwd.join("version-invocations").exists());
    assert!(recorded_logouts(&resource.cwd).is_empty());
}

fn guard_deadline_fixture(parent: &Path, mut script: Value) -> (Config, Value) {
    let mut c = login_config(parent);
    c.scripted_limits = false;
    prepare(&c).unwrap();
    let mut answer = guard_answer(21);
    answer.as_object_mut().unwrap().remove("paidUsage");
    script["answer"] = answer;
    fs::write(c.cwd.join("usage-limits.json"), script.to_string()).unwrap();
    let mut levers = guard_levers();
    levers["staleAfterMinutes"] = json!(1);
    let args = json!({"levers":levers,"limits":guard_kept(0),"previous":null,"roleMargins":[]});
    (c, args)
}

async fn assert_reader_reaped(pid: i32) {
    // The held reader has no timed exit that could stand in for a stop.
    tokio::time::timeout(Duration::from_secs(4), async {
        while unsafe { libc::kill(pid, 0) } == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(
            std::io::Error::last_os_error().raw_os_error(),
            Some(libc::ESRCH)
        );
    })
    .await
    .expect("usage reader was not reaped");
}

// The fixture creates the marker before writing it, so wait for a complete PID.
async fn guard_request_pid(read: &Path, check: impl Future) -> i32 {
    checkpoint("usage request", check, || {
        let bytes = fs::read(read).ok()?;
        Some(login_pid(&serde_json::from_slice(&bytes).ok()?))
    })
    .await
}

// Leave the caller unpolled until the reply is buffered. Observe the
// fixture's exit without taking the child from the reaper.
async fn release_reply(hold: &Path, pid: i32) {
    fs::remove_file(hold).unwrap();
    tokio::task::spawn_blocking(move || {
        let mut info = std::mem::MaybeUninit::uninit();
        let status = unsafe {
            libc::waitid(
                libc::P_PID,
                pid as _,
                info.as_mut_ptr(),
                libc::WEXITED | libc::WNOWAIT,
            )
        };
        assert_eq!(status, 0, "{}", std::io::Error::last_os_error());
    })
    .await
    .unwrap();
}

#[tokio::test(start_paused = true)]
async fn fresh_full_budget_rejects_late_usage() {
    let parent = tempfile::tempdir().unwrap();
    let (c, args) = guard_deadline_fixture(parent.path(), json!({}));
    let hold = c.cwd.join("hold-reply");
    fs::write(&hold, []).unwrap();
    let read = c.cwd.join("rate-limit-read");
    let mut session = Session::new(c);
    let guard = session.enable_guard();
    let check = guard.ask(args.as_object().unwrap());
    tokio::pin!(check);
    let pid = guard_request_pid(&read, &mut check).await;

    tokio::time::advance(Duration::from_secs(15)).await;
    release_reply(&hold, pid).await;
    tokio::time::resume();
    let reply = check.await.unwrap();
    let report = guard_report(&reply);
    assert_eq!(report["source"]["client"]["version"], "0.177.3");
    assert_eq!(report["allow"], false);
    assert_eq!(report["reason"], "cannot-tell");
    assert_eq!(report["cannotTell"], "read-timed-out");
    assert!(reply["_meta"].get(LIMITS_MEMBER).is_none());
    assert_reader_reaped(pid).await;
}

async fn guard_with_delayed_exit(eof: bool) -> (Value, i32) {
    let parent = tempfile::tempdir().unwrap();
    let (c, args) = guard_deadline_fixture(parent.path(), json!({"holdOpen":true,"eof":eof}));
    let read = c.cwd.join("rate-limit-read");
    let mut session = Session::new(c);
    let guard = session.enable_guard();
    let budget = Duration::from_secs(1);
    let check = guard.ask_within(args.as_object().unwrap(), budget);
    tokio::pin!(check);

    let pid = guard_request_pid(&read, &mut check).await;
    // The reader has flushed its reply or closed stdout and will ignore
    // TERM. Let only the exit wait and stop timers advance virtual time.
    let started = tokio::time::Instant::now();
    let reply = check.await.unwrap();
    let elapsed = started.elapsed();
    tokio::time::resume();
    assert!(
        elapsed < budget + Duration::from_millis(250),
        "guard took {elapsed:?}"
    );
    assert_eq!(
        guard_report(&reply)["source"]["client"]["version"],
        "0.177.3"
    );
    (reply, pid)
}

#[tokio::test(start_paused = true)]
async fn guard_eof_exit_wait_is_bounded() {
    let (reply, pid) = guard_with_delayed_exit(true).await;
    assert_eq!(guard_report(&reply)["reason"], "cannot-tell");
    assert_eq!(guard_report(&reply)["cannotTell"], "read-failed");
    assert!(reply["_meta"].get(LIMITS_MEMBER).is_none());
    assert_reader_reaped(pid).await;
}

#[tokio::test(start_paused = true)]
async fn guard_success_cleanup_is_bounded() {
    let (reply, pid) = guard_with_delayed_exit(false).await;
    assert_eq!(guard_report(&reply)["reason"], "within-levers");
    assert_eq!(
        reply["_meta"][LIMITS_MEMBER]["windows"][0]["usedPercent"],
        21.0
    );
    assert_reader_reaped(pid).await;
}

#[tokio::test(start_paused = true)]
async fn guard_reaps_reader_after_return() {
    let (_, pid) = guard_with_delayed_exit(false).await;
    assert_eq!(unsafe { libc::kill(pid, 0) }, 0, "reader already gone");
    assert_reader_reaped(pid).await;
}

#[tokio::test]
async fn guard_read_times_out_and_stops_its_client() {
    let parent = tempfile::tempdir().unwrap();
    let mut c = config(parent.path(), false);
    c.mode = agent_adapter::Mode::LoginResource;
    prepare(&c).unwrap();
    fs::write(
        c.cwd.join("usage-limits.json"),
        json!({"answer":guard_answer(0),"delayMillis":2000}).to_string(),
    )
    .unwrap();
    let mut session = Session::new(c.clone());
    let guard = session.enable_guard();
    let arguments =
        json!({"levers":guard_levers(),"limits":{"state":"unknown","windows":[]},"previous":null});
    let early = guard
        .ask_within(arguments.as_object().unwrap(), Duration::ZERO)
        .await
        .unwrap();
    assert_eq!(guard_report(&early)["cannotTell"], "read-timed-out");
    assert!(!c.cwd.join("rate-limit-read").exists());
    let result = tokio::time::timeout(
        Duration::from_secs(60),
        guard.ask_with_budgets(
            arguments.as_object().unwrap(),
            Duration::from_secs(15),
            Some(Duration::from_millis(500)),
        ),
    )
    .await
    .unwrap()
    .unwrap();
    let report = guard_report(&result);
    assert_eq!(report["allow"], false);
    assert_eq!(report["reason"], "cannot-tell");
    assert_eq!(report["cannotTell"], "read-timed-out");
    assert_eq!(report["validForSeconds"], 60);
    assert_eq!(report["lifts"], "newer-report");
    assert!(result["_meta"].get(LIMITS_MEMBER).is_none());
    let read: Value =
        serde_json::from_slice(&fs::read(c.cwd.join("rate-limit-read")).unwrap()).unwrap();
    let pid = read["pid"].as_i64().unwrap() as i32;
    assert_ne!(unsafe { libc::kill(pid, 0) }, 0);
    let mut retired = Session::new(c);
    tokio::time::timeout(Duration::from_secs(60), retired.retire())
        .await
        .unwrap()
        .unwrap();
    let reader = retired.enable_guard();
    let error = tokio::time::timeout(
        Duration::from_secs(60),
        reader.ask(arguments.as_object().unwrap()),
    )
    .await
    .unwrap()
    .unwrap_err();
    assert_eq!(error.to_string(), RETIRED_REFUSAL);
}

#[tokio::test]
async fn set_guard_keeps_nothing_and_starts_nothing() {
    let parent = tempfile::tempdir().unwrap();
    let c = config(parent.path(), false);
    let mut wrapper = guard_wrapper(&c).await;
    let home = c.state_dir.as_ref().unwrap().join("codex-home");
    fs::create_dir_all(&home).unwrap();
    let before = entry_names(&home);
    let mut levers = guard_levers();
    levers["billing"] = json!("paid-from-first-token");
    let result = wrapper
        .call(
            "set-guard",
            json!({"levers":levers,"revision":"fixture-revision"}),
        )
        .await;
    assert_ne!(result["isError"], true);
    assert_eq!(
        result["content"][0]["text"],
        "guard levers accepted: the controller stores them, and the login's next guard ask reads them"
    );
    assert_eq!(entry_names(&home), before);
    assert!(!c.cwd.join("version-invocations").exists());
    assert!(!c.cwd.join("rate-limit-read").exists());
    let result = guard_call(&mut wrapper, guard_levers(), guard_kept(120), Value::Null).await;
    assert_eq!(guard_report(&result)["reason"], "within-levers");
    let extra = wrapper
        .request(
            "tools/call",
            json!({"name":"set-guard","arguments":{"revision":"fixture-revision","extra":true}}),
        )
        .await;
    assert_eq!(extra["error"]["code"], -32602);
    let omitted = wrapper
        .call("set-guard", json!({"revision":"fixture-revision"}))
        .await;
    assert_ne!(omitted["isError"], true);
    let invalid = wrapper
        .call("guard", json!({"levers":{},"limits":{},"previous":null}))
        .await;
    assert_eq!(invalid["isError"], true);
    assert!(invalid.get("structuredContent").is_none());
    fs::write(
        c.cwd.join("usage-limits.json"),
        json!({"answer":guard_answer(0),"delayMillis":2000}).to_string(),
    )
    .unwrap();
    let ask = wrapper
        .begin_request(
            "tools/call",
            json!({"name":"guard","arguments":{
        "levers":guard_levers(),"limits":{"state":"unknown","windows":[]},"previous":null}}),
        )
        .await;
    tokio::time::timeout(Duration::from_secs(60), async {
        while !c.cwd.join("rate-limit-read").exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let control = tokio::time::timeout(
        Duration::from_millis(500),
        wrapper.call(
            "set-guard",
            json!({"levers":guard_levers(),"revision":"fixture-revision"}),
        ),
    )
    .await
    .expect("control waited for the hook");
    assert_ne!(control["isError"], true);
    let reply = wrapper.reply_to(ask).await;
    assert_eq!(guard_report(&reply["result"])["reason"], "within-levers");
    tokio::time::timeout(Duration::from_secs(60), wrapper.close())
        .await
        .unwrap();
}

async fn isolation_launch(isolation: Option<&str>, directory: bool) -> Vec<String> {
    let parent = tempfile::tempdir().unwrap();
    let mut c = config(parent.path(), false);
    if let Some(value) = isolation {
        c.env.insert("CONDUIT_ISOLATION".into(), value.into());
    }
    if isolation == Some("container") {
        c.env.remove("CONDUIT_URL");
        c.env.remove("CONDUIT_IDENTITY_DIR");
    }
    if directory {
        c.env.insert(
            "AGENT_DIRECTORY".into(),
            parent.path().display().to_string(),
        );
    }
    isolation_args(&c, &parent.path().join("login")).await
}

async fn isolation_args(c: &Config, login: &Path) -> Vec<String> {
    fs::write(login_test_home(login).join("auth.json"), []).unwrap();
    let mut wrapper = LoginTestWrapper::start(c, Some("--shared-login"), Some(login)).await;
    let reply = scripted_turn(&mut wrapper, json!({"launch":true})).await;
    assert_eq!(reply["isError"], false);
    let launch: Value =
        serde_json::from_str(reply["structuredContent"]["text"].as_str().unwrap()).unwrap();
    wrapper.close().await;
    serde_json::from_value(launch["args"].clone()).unwrap()
}

#[tokio::test]
async fn passing_through_agent_isolation_cannot_disable_the_native_sandbox() {
    for isolation in [None, Some("none")] {
        let parent = tempfile::tempdir().unwrap();
        let mut c = config(parent.path(), false);
        c.env.insert("AGENT_ISOLATION".into(), "container".into());
        if let Some(value) = isolation {
            c.env.insert("CONDUIT_ISOLATION".into(), value.into());
        }
        let args = isolation_args(&c, &parent.path().join("login")).await;
        assert!(
            args.windows(2)
                .any(|pair| pair == ["--sandbox", "workspace-write"])
        );
        assert!(
            args.iter()
                .any(|arg| arg == "mcp_servers.controller.required=true")
        );
    }
}

#[tokio::test]
async fn sandbox_follows_the_machines_isolation() {
    for isolation in [None, Some("none"), Some("container"), Some("vm")] {
        for directory in [false, true] {
            let args = isolation_launch(isolation, directory).await;
            let sandbox = match isolation {
                Some("container") => "danger-full-access",
                Some("vm") if !directory => "read-only",
                _ => "workspace-write",
            };
            assert!(args.windows(2).any(|pair| pair == ["--sandbox", sandbox]));
            assert_eq!(
                args.windows(2)
                    .any(|pair| pair == ["-c", "sandbox_workspace_write.network_access=true"]),
                sandbox == "workspace-write"
            );
        }
    }
}

#[tokio::test]
async fn an_unknown_isolation_is_refused_and_starts_no_client() {
    let parent = tempfile::tempdir().unwrap();
    let mut c = config(parent.path(), false);
    c.env.insert("CONDUIT_ISOLATION".into(), "other".into());
    let mut wrapper = LoginTestWrapper::start(&c, Some("--shared-login"), None).await;
    for reply in [
        wrapper.call("setup", json!({})).await,
        wrapper.turn("TEST").await,
    ] {
        assert_eq!(reply["isError"], true);
        assert_eq!(
            reply["content"][0]["text"],
            "invalid configuration: isolation (CONDUIT_ISOLATION): expected none, container or vm; found other"
        );
    }
    assert!(!c.cwd.join("client-started").exists());
    assert!(!c.cwd.join("version-invocations").exists());
    wrapper.close().await;
}

#[tokio::test]
async fn a_container_turn_names_no_outbound_server() {
    let parent = tempfile::tempdir().unwrap();
    let mut c = login_config(parent.path());
    c.env.remove("CONDUIT_URL");
    c.env.remove("CONDUIT_IDENTITY_DIR");
    c.env.insert("CONDUIT_ISOLATION".into(), "container".into());
    write_account_script(&c.cwd, json!({"notify":true}));
    let mut login = LoginTestWrapper::start(&c, Some("--login-resource"), None).await;
    let reply = login.call("account", json!({})).await;
    assert_eq!(reply["isError"], false);
    login.close().await;

    let args = isolation_launch(Some("container"), true).await;
    assert!(!args.iter().any(|arg| arg.contains("mcp_servers.")));
    let args = isolation_launch(None, true).await;
    for key in [
        "url",
        "http_headers_helper",
        "startup_readiness",
        "required",
        "default_tools_approval_mode",
        "tool_timeout_sec",
    ] {
        assert!(
            args.iter()
                .any(|arg| arg.starts_with(&format!("mcp_servers.controller.{key}=")))
        );
    }
}

#[test]
fn every_turn_turns_off_analytics() {
    use agent_adapter::Isolation;

    for isolation in [
        None,
        Some(Isolation::None),
        Some(Isolation::Container),
        Some(Isolation::Vm),
    ] {
        for directory in [false, true] {
            let parent = tempfile::tempdir().unwrap();
            let mut c = worker_config(parent.path(), false);
            if let Some(value) = isolation {
                c.isolation = value;
            }
            if directory {
                c.directory = Some(c.cwd.clone());
            }
            prepare(&c).unwrap();
            for thread in [None, Some("fixture-exact-thread")] {
                let args = arguments(&c, thread);
                let analytics: Vec<_> = args
                    .windows(2)
                    .filter(|pair| pair[0] == "-c" && pair[1].starts_with("analytics."))
                    .map(|pair| pair[1].as_str())
                    .collect();
                assert_eq!(analytics, ["analytics.enabled=false"]);
            }
        }
    }
}

#[tokio::test]
async fn every_turn_leaves_vendor_updates_on_and_disables_approvals() {
    for isolation in [None, Some("container"), Some("vm")] {
        let args = isolation_launch(isolation, false).await;
        assert!(
            args.windows(2)
                .any(|pair| pair == ["-c", "approval_policy=\"never\""])
        );
        assert!(
            !args
                .iter()
                .any(|a| a.starts_with("check_for_update_on_startup="))
        );
    }
}

#[test]
fn the_bare_wrapper_is_refused_naming_its_two_modes() {
    let parent = tempfile::tempdir().unwrap();
    let output = Command::new(binary())
        .env_clear()
        .env("HOME", parent.path())
        .current_dir(parent.path())
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8(output.stderr).unwrap().contains(
        "agent-codex: no mode given; run it as --shared-login --history (a worker) or --login-resource (a login); the Agent's own sign-in was removed in 0.1.0"
    ));
    assert!(entry_names(parent.path()).is_empty());
}

// Native forwarding, including an entry point that waits on a child.
// Neither the launcher nor the worker changes when the vendor updates.
fn native_fixture(path: &Path, source: &str) {
    let input = path.with_extension("c");
    fs::write(&input, source).unwrap();
    let ok = Command::new("cc")
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", path.parent().unwrap())
        .env("TMPDIR", path.parent().unwrap())
        .args(["-o"])
        .arg(path)
        .arg(input)
        .status()
        .unwrap();
    assert!(ok.success());
}

const FORWARD: &str = r#"
#include <unistd.h>
#include <sys/wait.h>
#include <stdio.h>
#include <string.h>
int main(int argc,char **argv){
    if(argc==123456) puts("codex-cli turn.completed");
#ifdef __APPLE__
    if(argc==123457) puts("fixture-exact-thread");
#endif
    fclose(fopen("entry-started","w"));
    if(argc>1 && strcmp(argv[1],"--version")) usleep(450000);
    if(access("wait-for-child",F_OK)==0 && fork()!=0){
        int status; wait(&status); return WIFEXITED(status)?WEXITSTATUS(status):1;
    }
    execv("./client",argv);return 127;
}
"#;

const ALTERNATE: &str = r#"
#include <stdio.h>
#include <string.h>
#include <unistd.h>
int main(int argc,char **argv){
    if(argc==2&&!strcmp(argv[1],"--version")){
        puts(access("unsupported",F_OK)==0?"codex-cli 0.178.0":"codex-cli 0.177.4");
        return 0;
    }
    fclose(fopen("alternate-started","w"));
    // The closing read keeps stdin open while it waits for the reply.
    if(argc>1&&!strcmp(argv[1],"app-server")){
        char line[8192];
        while(fgets(line,sizeof(line),stdin)){
            if(strstr(line,"\"initialize\"")){
                puts("{\"id\":1,\"result\":{}}"); fflush(stdout);
            } else if(strstr(line,"account/rateLimits/read")){
                puts("{\"id\":2,\"result\":{\"ordinaryUsageAllowed\":false}}");
                return 0;
            }
        }
        return 3;
    }
    if(getchar()==EOF)return 3;
    fclose(fopen("received","w"));
    while(getchar()!=EOF){}
    puts("{\"type\":\"thread.started\",\"thread_id\":\"fixture-exact-thread\"}");
    puts("{\"type\":\"item.completed\",\"item\":{\"type\":\"agent_message\",\"text\":\"ran 0.177.4\"}}");
    puts("{\"type\":\"turn.completed\",\"usage\":{\"input_tokens\":30,\"output_tokens\":5}}");
    return 0;
}
"#;

// Use real native files in the platform package layout. The entry must
// never run, even for --version or the guard's second read.
fn npm_install(c: &mut Config, launcher: &Path, layout: &str) -> std::path::PathBuf {
    let scope = c.cwd.join("node_modules/@openai");
    let package = scope.join("codex");
    let (platform, target) = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => ("darwin-arm64", "aarch64-apple-darwin"),
        ("macos", "x86_64") => ("darwin-x64", "x86_64-apple-darwin"),
        ("linux", "aarch64") => ("linux-arm64", "aarch64-unknown-linux-musl"),
        ("linux", "x86_64") => ("linux-x64", "x86_64-unknown-linux-musl"),
        _ => unreachable!(),
    };
    let name = format!("codex-{platform}");
    let root = match layout {
        "nested" => package.join("node_modules/@openai").join(name),
        "hoisted" => scope.join(name),
        "local" => package.clone(),
        _ => unreachable!(),
    };
    let vendor = root.join("vendor").join(target);
    fs::create_dir_all(vendor.join("bin")).unwrap();
    fs::create_dir_all(vendor.join("codex-path")).unwrap();
    fs::write(vendor.join("codex-path/fixture-tool"), []).unwrap();
    fs::write(c.cwd.join("expect-npm"), []).unwrap();
    let search =
        std::env::join_paths([c.cwd.join("first-tool-dir"), c.cwd.join("second-tool-dir")])
            .unwrap();
    c.env
        .insert("PATH".to_owned(), search.into_string().unwrap());
    fs::create_dir_all(package.join("bin")).unwrap();
    let entry = package.join("bin/codex.js");
    fs::copy(launcher, &entry).unwrap();
    c.program = c.cwd.join("codex");
    symlink(entry, &c.program).unwrap();
    vendor.join("bin/codex")
}

#[tokio::test]
async fn unresolved_launchers_and_sibling_scripts_never_start() {
    if rerun_isolated("unresolved_launchers_and_sibling_scripts_never_start") {
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let launcher = root.path().join("forward");
    native_fixture(&launcher, FORWARD);
    for kind in ["exec", "child", "helper", "sibling", "ambiguous"] {
        let parent = tempfile::tempdir().unwrap();
        let mut c = worker_config(parent.path(), false);
        let fixture = c.program.clone();
        symlink(&fixture, c.cwd.join("client")).unwrap();
        c.program = c.cwd.join("entry");
        match kind {
            "sibling" => install_script(
                &c.program,
                r#"#!/bin/sh
: > entry-started
exec "${0%/*}/client" "$@"
"#,
            ),
            "helper" => install_script(
                &c.program,
                r#"#!/bin/sh
: > entry-started
./client --help </dev/null >/dev/null
exec ./client "$@"
"#,
            ),
            "ambiguous" => {
                let payload = npm_install(&mut c, &launcher, "nested");
                let local = c
                    .cwd
                    .join("node_modules/@openai/codex/vendor")
                    .join(
                        payload
                            .parent()
                            .unwrap()
                            .parent()
                            .unwrap()
                            .file_name()
                            .unwrap(),
                    )
                    .join("bin");
                fs::create_dir_all(&local).unwrap();
                fs::copy(&fixture, local.join("codex")).unwrap();
                fs::copy(&fixture, payload).unwrap();
            }
            _ => {
                fs::copy(&launcher, &c.program).unwrap();
                if kind == "child" {
                    fs::write(c.cwd.join("wait-for-child"), []).unwrap();
                }
            }
        }
        let mut session = Session::new(c.clone());
        session.enable_history();
        let observer = ForkObserver::start();
        for error in [
            session.setup_shared_login().await.unwrap_err(),
            session.turn("TEST").await.unwrap_err(),
            session
                .turn("ORDER-260:{\"error\":\"usage limit\"}")
                .await
                .unwrap_err(),
        ] {
            let message = error.to_string();
            if matches!(kind, "exec" | "child") {
                assert!(message.contains("provenance"));
            }

            assert!(message.contains(RULE), "{kind}");
        }
        observer.assert_fork(false);
        for name in [
            "entry-started",
            "client-started",
            "version-invocations",
            "reader-started",
            "account-requests.jsonl",
            "rate-limit-read",
        ] {
            assert!(!c.cwd.join(name).exists());
        }
        assert!(!history_location(&c).exists());
    }
}

#[tokio::test]
async fn running_signature_failure_rolls_back_the_resume_before_input() {
    use std::sync::atomic::{AtomicBool, Ordering};
    static REFUSE_GUEST: AtomicBool = AtomicBool::new(false);
    let parent = tempfile::tempdir().unwrap();
    let mut c = worker_config(parent.path(), false);
    c.client_provenance = |pid, file| {
        if pid.is_some() && REFUSE_GUEST.load(Ordering::SeqCst) {
            None
        } else {
            scripted::fixture(pid, file)
        }
    };
    let mut session = Session::new(c.clone());
    let history = session.enable_history();
    let message = |n| {
        format!(
            "ORDER-260:{}",
            json!({"launch":true,"usage":{"input_tokens":n,"output_tokens":n}})
        )
    };
    session
        .serve_turn(&message(10), None, None, std::future::pending())
        .await
        .unwrap();
    let records = c
        .state_dir
        .as_ref()
        .unwrap()
        .join(HOME_NAME)
        .join("client-versions.jsonl");
    let prior = fs::read(history_location(&c)).unwrap();
    let attribution = fs::read(&records).unwrap();
    REFUSE_GUEST.store(true, Ordering::SeqCst);
    let error = session
        .serve_turn(&message(20), None, None, std::future::pending())
        .await
        .unwrap_err();
    assert!(!error.is::<FailedTurn>() && error.to_string().contains("codex.v1 client check"));
    assert!(fs::read(history_location(&c)).unwrap() == prior);
    assert!(fs::read(&records).unwrap() == attribution);
    REFUSE_GUEST.store(false, Ordering::SeqCst);
    let retry = session
        .serve_turn(&message(30), None, None, std::future::pending())
        .await
        .unwrap();
    let args = retry["structured"]["args"].as_array().unwrap();
    assert!(args.iter().any(|arg| arg == "resume"));
    assert_eq!(args[args.len() - 2], "fixture-exact-thread");
    assert_eq!(
        retry["_meta"][USAGE_MEMBER]["models"]["test-model"]["input"],
        20
    );
    assert_eq!(history.page(0, 20).unwrap()["latest"], 2);
    assert_eq!(
        session.new_conversation().await.unwrap()["ended"]["turns"],
        2
    );
}

#[tokio::test]
async fn npm_payload_links_outside_the_platform_tree_never_fork() {
    if rerun_isolated("npm_payload_links_outside_the_platform_tree_never_fork") {
        return;
    }
    for (alias, version) in [
        ("file", "0.177.108"),
        ("file", "0.178.0"),
        ("directory", "0.177.3"),
    ] {
        let parent = tempfile::tempdir().unwrap();
        let mut c = worker_config(parent.path(), false);
        let outside = c.cwd.join("elsewhere");
        fs::create_dir(&outside).unwrap();
        fs::copy(&c.program, outside.join("codex")).unwrap();
        fs::write(c.cwd.join("exec-version"), format!("codex-cli {version}\n")).unwrap();
        let launcher = c.cwd.join("entry");
        install_script(&launcher, "#!/bin/sh\n: > entry-started\n");
        let payload = npm_install(&mut c, &launcher, "hoisted");
        if alias == "file" {
            symlink(outside.join("codex"), &payload).unwrap();
        } else {
            let bin = payload.parent().unwrap();
            fs::remove_dir(bin).unwrap();
            symlink(&outside, bin).unwrap();
        }
        let mut session = Session::new(c.clone());
        session.enable_history();
        let observer = ForkObserver::start();
        for error in [
            session.setup_shared_login().await.unwrap_err(),
            session.turn("TEST").await.unwrap_err(),
        ] {
            let message = error.to_string();
            assert!(message.contains(RULE));
        }
        observer.assert_fork(false);
        for name in ["version-invocations", "entry-started", "client-started"] {
            assert!(!c.cwd.join(name).exists());
        }
        assert!(!history_location(&c).exists());
        assert!(
            !c.state_dir
                .unwrap()
                .join(HOME_NAME)
                .join("client-versions.jsonl")
                .exists()
        );
    }
}

#[tokio::test]
async fn npm_package_roots_can_be_links_and_keep_the_original_search_path() {
    let parent = tempfile::tempdir().unwrap();
    let mut c = worker_config(parent.path(), false);
    let fixture = c.program.clone();
    let launcher = c.cwd.join("entry");
    install_script(&launcher, "#!/bin/sh\n: > entry-started\n");
    let payload = npm_install(&mut c, &launcher, "nested");
    fs::copy(fixture, &payload).unwrap();
    let platform = payload.ancestors().nth(4).unwrap();
    let package = c.cwd.join("node_modules/@openai/codex");
    for (source, name) in [
        (platform, "real-platform"),
        (package.as_path(), "real-package"),
    ] {
        let root = c.cwd.join(name);
        fs::rename(source, &root).unwrap();
        symlink(root, source).unwrap();
    }
    let mut session = Session::new(c.clone());
    session.setup_shared_login().await.unwrap();
    session.turn("ORDER-260:{}").await.unwrap();
    assert!(!c.cwd.join("entry-started").exists());
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn a_loader_that_needs_the_installation_path_never_starts() {
    if rerun_isolated("a_loader_that_needs_the_installation_path_never_starts") {
        return;
    }
    let parent = tempfile::tempdir().unwrap();
    let mut c = worker_config(parent.path(), false);
    c.program = c.cwd.join("codex");
    fs::write(c.cwd.join("support.c"), "void support(void) {}").unwrap();
    let cc = || {
        let mut cmd = Command::new("cc");
        cmd.current_dir(&c.cwd)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", &c.cwd)
            .env("TMPDIR", &c.cwd);
        cmd
    };
    assert!(
        cc().args([
            "-dynamiclib",
            "-install_name",
            "@loader_path/support.dylib",
            "support.c",
            "-o",
            "support.dylib"
        ])
        .status()
        .unwrap()
        .success()
    );
    fs::write(
        c.cwd.join("loader.c"),
        r#"
#include <stdio.h>
extern void support(void);
int main(int argc,char **argv){
    fclose(fopen("loader-started","w"));
    support();
    if(argc==123456) puts("turn.completed fixture-exact-thread");
    puts("codex-cli 0.177.3");
    return 0;
}
"#,
    )
    .unwrap();
    assert!(
        cc().args(["loader.c", "support.dylib", "-o", "codex"])
            .status()
            .unwrap()
            .success()
    );
    let mut session = Session::new(c.clone());
    session.enable_history();
    let observer = ForkObserver::start();
    for error in [
        session.setup_shared_login().await.unwrap_err(),
        session.turn("TEST").await.unwrap_err(),
    ] {
        let message = error.to_string();
        assert!(message.contains("unsupported Codex loader") && message.contains(RULE));
    }
    observer.assert_fork(false);
    assert!(!c.cwd.join("loader-started").exists());
    assert!(!history_location(&c).exists());
}

#[tokio::test]
async fn quota_refuses_to_start_a_reader_when_the_cli_identity_is_lost() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static CHECKS: AtomicUsize = AtomicUsize::new(0);
    let parent = tempfile::tempdir().unwrap();
    let mut c = worker_config(parent.path(), false);
    c.client_provenance = |pid, file| {
        if pid.is_none() && CHECKS.fetch_add(1, Ordering::SeqCst) > 0 {
            None
        } else {
            scripted::fixture(pid, file)
        }
    };
    fs::write(c.cwd.join("watch-quota"), []).unwrap();
    let mut session = Session::new(c.clone());
    let error = session
        .turn("ORDER-260:{\"error\":\"usage limit\"}")
        .await
        .unwrap_err();
    let failure = error.downcast_ref::<FailedTurn>().unwrap().fields();
    assert_eq!(CHECKS.load(Ordering::SeqCst), 2);
    assert!(failure["failedTurn"]["limit"]["windowMinutes"].is_null());
    assert!(
        failure["failedTurn"]["limitNote"]
            .as_str()
            .unwrap()
            .contains("codex.v1 client check")
    );
    for marker in [
        "reader-started",
        "account-requests.jsonl",
        "rate-limit-read",
    ] {
        assert!(!c.cwd.join(marker).exists());
    }
}

#[tokio::test]
async fn forwarded_native_update_attributes_the_running_client_before_work() {
    let root = tempfile::tempdir().unwrap();
    let forward = root.path().join("forward");
    native_fixture(&forward, FORWARD);
    native_fixture(&root.path().join("codex"), ALTERNATE);
    for (child, unsupported, layout) in [
        (false, false, "nested"),
        (true, false, "hoisted"),
        (true, true, "local"),
        (false, true, "nested"),
    ] {
        let parent = tempfile::tempdir().unwrap();
        let mut c = worker_config(parent.path(), false);
        let fixture = c.program.clone();
        let payload = npm_install(&mut c, &forward, layout);
        fs::copy(&fixture, &payload).unwrap();
        if child {
            fs::write(c.cwd.join("wait-for-child"), []).unwrap();
        }
        let mut session = Session::new(c.clone());
        let history = session.enable_history();
        let message = "ORDER-260:{\"usage\":{\"input_tokens\":10,\"output_tokens\":2}}";
        session.setup_shared_login().await.unwrap();
        session
            .serve_turn(message, None, None, std::future::pending())
            .await
            .unwrap();
        let before = fs::read(history_location(&c)).unwrap();
        let records = c
            .state_dir
            .as_ref()
            .unwrap()
            .join(HOME_NAME)
            .join("client-versions.jsonl");
        let previous = fs::read(&records).unwrap();
        fs::copy(root.path().join("codex"), c.cwd.join("next")).unwrap();
        let mut switched = false;
        let switch = std::future::poll_fn(|_| {
            if !switched {
                assert!(
                    history_location(&c)
                        .with_file_name(".history.jsonl.tmp")
                        .exists()
                );
                fs::rename(c.cwd.join("next"), &payload).unwrap();
                if unsupported {
                    fs::write(c.cwd.join("unsupported"), []).unwrap();
                }
                switched = true;
            }
            std::task::Poll::Pending
        });
        let error = session
            .serve_turn(message, None, None, switch)
            .await
            .unwrap_err();
        assert!(switched && error.to_string().contains("codex.v1 client check"));
        assert!(!c.cwd.join("alternate-started").exists());
        assert!(fs::read(history_location(&c)).unwrap() == before);
        assert!(fs::read(&records).unwrap() == previous);
        let result = session
            .serve_turn(message, None, None, std::future::pending())
            .await;
        assert!(!c.cwd.join("entry-started").exists());
        if unsupported {
            assert!(!c.cwd.join("alternate-started").exists());
            let error = result.unwrap_err().to_string();
            assert!(
                error.contains("0.178.0")
                    && error.contains("codex.v1 client check")
                    && error.contains("bump the range after testing")
            );
            assert!(!c.cwd.join("received").exists());
            assert!(fs::read(history_location(&c)).unwrap() == before);
            assert!(fs::read(&records).unwrap() == previous);
            fs::remove_file(&payload).unwrap();
            fs::copy(&fixture, &payload).unwrap();
            let retry=session.serve_turn("ORDER-260:{\"launch\":true,\"usage\":{\"input_tokens\":30,\"output_tokens\":5}}",None,None,std::future::pending()).await.unwrap();
            let args = retry["structured"]["args"].as_array().unwrap();
            assert!(args.iter().any(|arg| arg == "resume"));
            assert_eq!(args[args.len() - 2], "fixture-exact-thread");
            assert_eq!(
                retry["_meta"][USAGE_MEMBER]["models"]["test-model"]["input"],
                20
            );
        } else {
            let answer = result.unwrap();
            assert_eq!(answer["text"], "ran 0.177.4");
            assert_eq!(
                answer["_meta"][USAGE_MEMBER]["client"]["version"],
                "0.177.4"
            );
            assert_eq!(
                answer["_meta"][LIMITS_MEMBER]["client"],
                answer["_meta"][USAGE_MEMBER]["client"]
            );
            assert_eq!(answer["_meta"][LIMITS_MEMBER]["usageAllowed"], false);
            let lines = fs::read_to_string(&records).unwrap();
            let attribution: Value = serde_json::from_str(lines.lines().nth(1).unwrap()).unwrap();
            assert_eq!(attribution["signature"], "scripted");
            assert_eq!(attribution["version"], "0.177.4");
            assert_eq!(attribution["index"], 2);
        }
        assert_eq!(history.page(0, 20).unwrap()["latest"], 2);
        assert_eq!(
            session.new_conversation().await.unwrap()["ended"]["turns"],
            2
        );
    }
}

#[tokio::test]
async fn limits_never_launch_a_replacement_after_the_turn() {
    let root = tempfile::tempdir().unwrap();
    let launcher = root.path().join("forward");
    native_fixture(&launcher, FORWARD);
    for layout in ["direct", "exec", "child"] {
        let parent = tempfile::tempdir().unwrap();
        let mut c = worker_config(parent.path(), false);
        let fixture = c.program.clone();
        if layout == "direct" {
            c.program = c.cwd.join("client");
            fs::copy(&fixture, &c.program).unwrap();
        } else {
            let payload = npm_install(&mut c, &launcher, "hoisted");
            fs::copy(&fixture, &payload).unwrap();
            if layout == "child" {
                fs::write(c.cwd.join("wait-for-child"), []).unwrap();
            }
        }
        native_fixture(
            &c.cwd.join("replacement"),
            r#"
#include <stdio.h>
#include <string.h>
int main(int argc, char **argv) {
    fclose(fopen("replacement-started","w"));
    if(argc == 2 && !strcmp(argv[1],"--version")) {puts("codex-cli 0.178.0");return 0;}
    char line[8192];
    while(fgets(line,sizeof(line),stdin)) {
        if(strstr(line,"initialize")) {
            fclose(fopen("replacement-input","w"));
            puts("{\"id\":1,\"result\":{}}"); fflush(stdout);
        }
        if(strstr(line,"account/rateLimits/read")) {
            fclose(fopen("replacement-request","w"));
            puts("fixture-exact-thread");return 0;
        }
    }
    return 3;
}
"#,
        );
        fs::write(c.cwd.join("swap-on-quota"), []).unwrap();
        let mut session = Session::new(c.clone());
        let error = session
            .turn("ORDER-260:{\"error\":\"usage limit\"}")
            .await
            .unwrap_err();
        let failure = error
            .downcast_ref::<FailedTurn>()
            .unwrap_or_else(|| panic!("{layout}: expected a failed turn, got {error}"))
            .fields();
        assert_eq!(failure["failedTurn"]["class"], "usage-limit");
        for marker in [
            "replacement",
            "entry-started",
            "replacement-started",
            "replacement-input",
            "replacement-request",
            "rate-limit-read",
        ] {
            assert!(
                !c.cwd.join(marker).exists(),
                "{layout}: unexpected {marker}"
            );
        }
        assert!(
            failure["failedTurn"]["limitNote"]
                .as_str()
                .unwrap()
                .contains("codex.v1 client check")
        );
        assert!(failure["failedTurn"]["limit"]["windowMinutes"].is_null());
        let lines = fs::read_to_string(
            c.state_dir
                .unwrap()
                .join(HOME_NAME)
                .join("client-versions.jsonl"),
        )
        .unwrap();
        let attribution: Value = serde_json::from_str(&lines).unwrap();
        assert_eq!(attribution["signature"], "scripted");
        assert_eq!(attribution["version"], "0.177.3");
    }
}

#[tokio::test]
async fn term_during_preparation_leaves_no_executable_image() {
    let parent = tempfile::tempdir().unwrap();
    let c = worker_config(parent.path(), false);
    fs::write(c.cwd.join("exec-version"), "@silent").unwrap();
    let mut wrapper = history_wrapper(&c, c.login_directory.as_deref().unwrap()).await;
    wrapper
        .begin_request(
            "tools/call",
            json!({"name":"turn","arguments":{"message":"never sent"}}),
        )
        .await;
    wait_for(&c.cwd.join("version-invocations")).await;
    assert_eq!(
        unsafe { libc::kill(wrapper.child.id().unwrap() as i32, libc::SIGTERM) },
        0
    );
    assert_eq!(wrapper.child.wait().await.unwrap().code(), Some(143));
    assert!(
        !entry_names(c.state_dir.as_ref().unwrap())
            .iter()
            .any(|name| name.starts_with(".client-"))
    );
    assert!(!history_location(&c).exists());
    assert!(!c.cwd.join("client-started").exists());
}

// Run the process observer in a separate test process. Forks from other
// tests in the parent must never count as a client launch.
fn rerun_isolated(test: &str) -> bool {
    if cfg!(target_os = "macos") && std::env::var_os("HISTORY_FORK_OBSERVER").is_none() {
        let root = tempfile::tempdir().unwrap();
        let status = Command::new(std::env::current_exe().unwrap())
            .env_clear()
            .env("HOME", root.path())
            .env("TMPDIR", root.path())
            .env("PATH", "/usr/bin:/bin")
            .env("HISTORY_FORK_OBSERVER", "1")
            .args(["--exact", test])
            .status()
            .unwrap();
        assert!(status.success());
        return true;
    }
    false
}

struct ForkObserver {
    #[cfg(target_os = "macos")]
    queue: std::os::fd::OwnedFd,
}
impl ForkObserver {
    fn start() -> Self {
        #[cfg(target_os = "macos")]
        unsafe {
            use std::os::fd::{FromRawFd, OwnedFd};
            let queue = libc::kqueue();
            assert!(queue >= 0);
            let event = libc::kevent {
                ident: std::process::id() as usize,
                filter: libc::EVFILT_PROC,
                flags: libc::EV_ADD | libc::EV_CLEAR,
                fflags: libc::NOTE_FORK,
                data: 0,
                udata: std::ptr::null_mut(),
            };
            assert_eq!(
                libc::kevent(queue, &event, 1, std::ptr::null_mut(), 0, std::ptr::null()),
                0
            );
            Self {
                queue: OwnedFd::from_raw_fd(queue),
            }
        }
        #[cfg(not(target_os = "macos"))]
        Self {}
    }

    fn assert_fork(self, _expected: bool) {
        #[cfg(target_os = "macos")]
        unsafe {
            use std::os::fd::AsRawFd;
            let mut event = std::mem::MaybeUninit::uninit();
            let timeout = libc::timespec {
                tv_sec: 0,
                tv_nsec: 0,
            };
            let count = libc::kevent(
                self.queue.as_raw_fd(),
                std::ptr::null(),
                0,
                event.as_mut_ptr(),
                1,
                &timeout,
            );
            assert_eq!(count, i32::from(_expected));
        }
    }
}

#[tokio::test]
async fn final_history_rename_precedes_process_creation() {
    if rerun_isolated("final_history_rename_precedes_process_creation") {
        return;
    }
    for success in [false, true] {
        let parent = tempfile::tempdir().unwrap();
        let c = worker_config(parent.path(), false);
        let mut session = Session::new(c.clone());
        session.enable_history();
        let file = history_location(&c);
        let mut observer = None;
        let stage = std::future::poll_fn(|_| {
            if observer.is_none() {
                assert!(file.with_file_name(".history.jsonl.tmp").exists());
                if !success {
                    fs::create_dir(&file).unwrap();
                }
                observer = Some(ForkObserver::start());
            }
            std::task::Poll::Pending
        });
        let result = session.serve_turn("ORDER-260:{}", None, None, stage).await;
        observer.unwrap().assert_fork(success);
        assert_eq!(c.cwd.join("client-started").exists(), success);
        assert!(!file.with_file_name(".history.jsonl.tmp").exists());
        if success {
            result.unwrap();
        } else {
            assert!(
                result
                    .unwrap_err()
                    .to_string()
                    .contains("no client started")
            );
            assert!(file.is_dir());
        }
    }
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn packaged_worker_rejects_an_adhoc_client_before_input() {
    let parent = tempfile::tempdir().unwrap();
    let c = worker_config(parent.path(), false);
    let mut wrapper = LoginTestWrapper::start_with_binary(
        &c,
        ["--shared-login", "--history"],
        c.login_directory.as_deref(),
        Some(&c.program),
        env!("CARGO_BIN_EXE_agent-codex"),
    )
    .await;
    let refused = wrapper.turn("ORDER-260:{}").await;
    assert_eq!(refused["isError"], true);
    let message = refused["content"][0]["text"].as_str().unwrap();
    assert!(message.contains("cannot validate the installed Codex payload's provenance"));
    assert!(message.contains(RULE));
    assert!(!c.cwd.join("client-started").exists());
    assert!(!c.cwd.join("version-invocations").exists());
    assert!(!history_location(&c).exists());
    assert!(
        !c.state_dir
            .as_ref()
            .unwrap()
            .join(HOME_NAME)
            .join("client-versions.jsonl")
            .exists()
    );
    wrapper.close().await;
}

#[tokio::test]
async fn guard_requires_direct_inclusion_and_vetoes_observed_paid_use() {
    let parent = tempfile::tempdir().unwrap();
    let c = config(parent.path(), false);
    let mut wrapper = guard_wrapper(&c).await;
    let signals = [
        Some(true.into()),
        Some(false.into()),
        Some(Value::Null),
        None,
    ];
    for ordinary in &signals {
        for possible in &signals {
            for active in &signals {
                let mut answer = guard_answer(40);
                let fields = answer.as_object_mut().unwrap();
                fields.remove("ordinaryUsageAllowed");
                fields.remove("paidUsage");
                if let Some(value) = ordinary {
                    answer["ordinaryUsageAllowed"] = value.clone();
                }
                for (name, value) in [("possible", possible), ("inUse", active)] {
                    if let Some(value) = value {
                        answer["paidUsage"][name] = value.clone();
                    }
                }
                let bucket = &mut answer["rateLimitsByLimitId"]["codex"];
                bucket["ordinaryUsageAllowed"] = json!(true);
                bucket["credits"] =
                    json!({"hasCredits":true,"unlimited":true,"balance":"private-marker"});
                bucket["spendControlReached"] = json!(true);
                bucket["rateLimitReachedType"] = json!("workspace_credits_depleted");
                fs::write(
                    c.cwd.join("usage-limits.json"),
                    json!({"answer":answer}).to_string(),
                )
                .unwrap();
                let reply = guard_call(
                    &mut wrapper,
                    guard_levers(),
                    json!({"state":"unknown","windows":[]}),
                    Value::Null,
                )
                .await;
                let _: rmcp::model::CallToolResult = serde_json::from_value(reply.clone()).unwrap();
                let report = guard_report(&reply);
                let limits = &reply["_meta"][LIMITS_MEMBER];
                assert!(!reply.to_string().contains("private-marker"));
                assert_eq!(limits["usageAllowed"], json!(ordinary));
                assert_eq!(
                    limits.get("paidUsage").is_some(),
                    possible.is_some() || active.is_some()
                );
                assert_eq!(
                    report["paidUsage"],
                    json!({"possible":possible,"inUse":active,"resetsAt":null})
                );
                let reason = match (
                    ordinary.as_ref().and_then(Value::as_bool),
                    possible.as_ref().and_then(Value::as_bool),
                    active.as_ref().and_then(Value::as_bool),
                ) {
                    (Some(false), _, _) => "included-spent",
                    (Some(true), _, Some(true)) => "paid-in-use",
                    (Some(true), _, _) => "within-levers",
                    _ => "cannot-tell",
                };
                assert_eq!(report["reason"], reason);
                assert_eq!(report["allow"], reason == "within-levers");
            }
        }
    }
    wrapper.close().await;
}

#[tokio::test]
async fn guard_checks_every_window_and_never_revives_an_older_signal() {
    let parent = tempfile::tempdir().unwrap();
    let c = config(parent.path(), false);
    let now = scripted::GUARD_NOW;
    guard_read(&c, Value::Null, now);
    let mut wrapper = guard_wrapper(&c).await;
    for case in [
        "warning",
        "secondary",
        "unknown",
        "mirror",
        "missing",
        "reset",
        "paid-reset",
        "paid-gap",
        "empty-bucket",
        "bad-bucket",
    ] {
        let mut answer = guard_answer(80);
        let mut previous = Value::Null;
        let mut kept = guard_kept_at(now, 10);
        kept["newest"]["paidUsage"]["possible"] = Value::Null;
        kept["signals"]["paidUsage"]["possible"] =
            json!({"value":false,"observedAt":guard_timestamp(now - 10)});
        let bucket = &mut answer["rateLimitsByLimitId"]["codex"];
        match case {
            "warning" => {
                kept["newest"]["paidUsage"]["possible"] = json!(false);
                previous = json!({"reason":"warning"});
            }
            "secondary" => {
                bucket["secondary"] =
                    json!({"usedPercent":99,"windowDurationMins":300,"resetsAt":now+300})
            }
            "unknown" => {
                answer["rateLimitsByLimitId"]["private-marker"] =
                    json!({"primary":{"windowDurationMins":15}})
            }
            "mirror" => {
                answer["rateLimits"] = json!({"limitId":"codex","primary":{"usedPercent":100}})
            }
            "missing" => bucket["primary"]["usedPercent"] = Value::Null,
            "reset" => bucket["primary"]["resetsAt"] = json!(now),
            "paid-reset" => answer["paidUsage"]["resetsAt"] = json!(now),
            "paid-gap" => {
                answer.as_object_mut().unwrap().remove("paidUsage");
            }
            "empty-bucket" => answer["rateLimitsByLimitId"]["codex_other"] = json!({}),
            "bad-bucket" => answer["rateLimitsByLimitId"] = json!("private-marker"),
            _ => unreachable!(),
        }
        guard_read(&c, answer, now);
        let mut levers = guard_levers();
        levers["staleAfterMinutes"] = json!(1);
        let reply = guard_call(&mut wrapper, levers, kept, previous).await;
        let report = guard_report(&reply);
        assert!(!reply.to_string().contains("private-marker"));
        assert_eq!(report["source"]["method"], "account/rateLimits/read");
        if case == "paid-gap" {
            assert!(report["paidUsage"]["possible"].is_null());
            assert!(report["paidUsage"]["inUse"].is_null());
        }
        assert_eq!(
            report["reason"],
            match case {
                "warning" | "paid-gap" => "warning",
                "secondary" => "threshold",
                _ => "cannot-tell",
            },
            "{case}"
        );
        assert_eq!(report["singleUse"], matches!(case, "warning" | "paid-gap"));
        assert_eq!(report["allow"], matches!(case, "warning" | "paid-gap"));
    }
    wrapper.close().await;
}

#[tokio::test]
async fn guard_late_read_holds_despite_recent_kept_permission() {
    let parent = tempfile::tempdir().unwrap();
    let c = config(parent.path(), false);
    let now = scripted::GUARD_NOW;
    let mut levers = guard_levers();
    levers["staleAfterMinutes"] = json!(1);
    let kept = guard_kept_at(now, 1);
    guard_read(&c, guard_answer(12), now - 59);
    let mut wrapper = guard_wrapper(&c).await;
    for age in [59, 60] {
        guard_read(&c, guard_answer(12), now - age);
        let reply = guard_call(&mut wrapper, levers.clone(), kept.clone(), Value::Null).await;
        let report = guard_report(&reply);
        // A decoded reading remains in metadata even when too late to allow a start.
        let read = &reply["_meta"][LIMITS_MEMBER];
        assert_eq!(read["observedAt"], guard_timestamp(now - age));
        assert_eq!(read["windows"][0]["usedPercent"].as_f64(), Some(12.0));
        assert_eq!(report["allow"], age == 59);
        assert_eq!(
            report["reason"],
            if age == 59 {
                "within-levers"
            } else {
                "cannot-tell"
            }
        );
        if age == 60 {
            assert_eq!(report["singleUse"], false);
            assert_eq!(report["lifts"], "newer-report");
        }
    }
    wrapper.close().await;
}

#[tokio::test]
async fn guard_expired_read_deadline_never_reuses_an_older_signal() {
    let parent = tempfile::tempdir().unwrap();
    let c = login_config(parent.path());
    prepare(&c).unwrap();
    let mut session = Session::new(c);
    let guard = session.enable_guard();
    let mut levers = guard_levers();
    levers["staleAfterMinutes"] = json!(1);
    let mut args = json!({"levers":levers,"limits":guard_kept(0),"previous":{"reason":"warning"}});
    for crossing in [false, true] {
        if crossing {
            args["crossing"] =
                json!({"windows":[{"id":"codex/codex/15m","resetsAt":guard_time(60)}]});
            args["roleMargins"] = json!([]);
        }
        let reply = guard
            .ask_within(args.as_object().unwrap(), Duration::ZERO)
            .await
            .unwrap();
        let report = guard_report(&reply);
        assert_eq!(report["allow"], false);
        assert_eq!(report["reason"], "cannot-tell");
        assert_eq!(report["cannotTell"], "read-timed-out");
        assert_eq!(report["lifts"], "newer-report");
        assert_eq!(report["singleUse"], false);
        assert!(report["observedAt"].is_null());
        assert!(reply["_meta"].get(LIMITS_MEMBER).is_none());
    }
    session.shutdown().await;
}

#[tokio::test]
async fn guard_pinned_protocol_allows_inclusion_independently_of_credits_and_labels() {
    let parent = tempfile::tempdir().unwrap();
    let mut c = config(parent.path(), false);
    c.mode = agent_adapter::Mode::LoginResource;
    c.scripted_limits = false;
    c.scripted_reader = Some(agent_adapter::guard::ScriptedReader {
        now: scripted::GUARD_NOW,
        version: "0.177.3",
        read: || panic!("the pinned protocol must use the verified client"),
    });
    prepare(&c).unwrap();
    let mut session = Session::new(c.clone());
    let reader = session.enable_guard();
    for credits in [false, true] {
        for control in [false, true] {
            let mut answer = guard_answer(1);
            answer["paidUsage"]["inUse"] = json!(true);
            let bucket = &mut answer["rateLimitsByLimitId"]["codex"];
            bucket["credits"] =
                json!({"hasCredits":credits,"unlimited":!credits,"balance":"private-marker"});
            bucket["spendControlReached"] = json!(control);
            bucket["rateLimitReachedType"] = json!("workspace_credits_depleted");
            fs::write(
                c.cwd.join("usage-limits.json"),
                json!({"answer":answer}).to_string(),
            )
            .unwrap();
            let arguments = json!({"levers":guard_levers(),"limits":guard_kept(1),"previous":null});
            let result = reader.ask(arguments.as_object().unwrap()).await.unwrap();
            let report = guard_report(&result);
            assert_eq!(report["allow"], true);
            assert_eq!(report["reason"], "within-levers");
            assert_eq!(
                report["paidUsage"],
                json!({"possible":null,"inUse":null,"resetsAt":null})
            );
            assert_eq!(result["_meta"][LIMITS_MEMBER]["usageAllowed"], true);
            assert!(result["_meta"][LIMITS_MEMBER].get("paidUsage").is_none());
            assert!(!result.to_string().contains("private-marker"));
        }
    }
    session.shutdown().await;
}

#[tokio::test]
async fn guard_uses_the_last_eight_complete_pairs_for_each_window() {
    let parent = tempfile::tempdir().unwrap();
    let c = config(parent.path(), false);
    let mut wrapper = guard_wrapper(&c).await;
    let mut levers = guard_levers();
    levers["staleAfterMinutes"] = json!(1);
    let mut reading = guard_answer(40);
    reading.as_object_mut().unwrap().remove("paidUsage");
    reading["rateLimitsByLimitId"]["codex"]["secondary"] =
        json!({"usedPercent":88,"windowDurationMins":300,"resetsAt":4102444800_i64});
    fs::write(
        c.cwd.join("usage-limits.json"),
        json!({"answer":reading}).to_string(),
    )
    .unwrap();
    let empty = json!({"state":"unknown","windows":[]});
    let first = guard_call(&mut wrapper, levers.clone(), empty.clone(), Value::Null).await;
    let member = &first["_meta"][LIMITS_MEMBER];
    let series = |pairs: Value| {
        json!({"client":member["client"],"id":"codex/codex/300m",
         "resetsAt":member["windows"][1]["resetsAt"],"pairs":pairs})
    };
    let worker = series(json!([[0, 11], [11, 13], [13, 16]]));
    let mut other = worker.clone();
    other["client"]["version"] = json!("other");
    let mut reset = worker.clone();
    reset["resetsAt"] = json!("2099-01-01T00:00:00Z");
    let answer = wrapper
        .call(
            "guard",
            json!({"levers":levers,"limits":empty,"previous":null,
         "roleMargins":[worker,series(json!([[1,7],[7,8],[8,9]])),
         series(json!([[1,12],[12,13]])),series(json!([[1,11],[11,13],[13,14]])),
         series(json!([[0,11],[11,12],[12,13],[13,14],[14,15],[15,16],[16,17],[17,18],[18,19]])),
         series(json!([[0,11],[11,12],[12,13],[13,14],[14,15],[15,16],[16,17],[17,18],[18,17]])),
         other,reset]}),
        )
        .await;
    let _: rmcp::model::CallToolResult = serde_json::from_value(answer.clone()).unwrap();
    assert_eq!(guard_report(&answer)["reason"], "warning");
    let verdicts = &answer["structuredContent"]["roleMargins"];
    for (i, held) in [true, false, false, false, false, true, false, false]
        .into_iter()
        .enumerate()
    {
        assert_eq!(verdicts[i]["hold"], held, "series {i}");
        assert_eq!(verdicts[i]["discardLast"], i == 5);
    }
    assert!(!guard_report(&answer).to_string().contains("pairs"));
    wrapper.close().await;
}

#[tokio::test]
async fn guard_hook_checks_crossings_against_the_fresh_read() {
    let parent = tempfile::tempdir().unwrap();
    let c = config(parent.path(), false);
    let now = scripted::GUARD_NOW;
    guard_read(&c, guard_answer(12), now);
    let mut wrapper = guard_wrapper(&c).await;
    let mut levers = guard_levers();
    levers["staleAfterMinutes"] = json!(1);
    let id = "codex/codex/15m";
    for (epoch, expected) in [
        (guard_timestamp(now + 60), false),
        (guard_timestamp(now - 60), true),
    ] {
        let reply = wrapper
            .call(
                "guard",
                json!({"levers":levers,"limits":guard_kept_at(now, 0),"previous":null,
                    "roleMargins":[], "crossing":{"windows":[{"id":id,"resetsAt":epoch}]}}),
            )
            .await;
        assert_eq!(
            reply["_meta"][LIMITS_MEMBER]["windows"][0]["usedPercent"].as_f64(),
            Some(12.0)
        );
        let report = guard_report(&reply);
        assert_eq!(report["observedAt"], guard_timestamp(now));
        assert_eq!(report["allow"], expected);
        if !expected {
            assert_eq!(report["window"]["id"], id);
        }
    }
    wrapper.close().await;
}
