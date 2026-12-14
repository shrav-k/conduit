#![cfg(unix)]

mod wait_support;
use conduit_github::{ADDRESS, EXTENSION, OUTCOME, PREFIX, REASON, RESTRICTION, TOKEN_VARIABLE};
use rmcp::{
    RoleClient, ServiceExt,
    service::{RunningService, ServiceError},
    transport::async_rw::AsyncRwTransport,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    pin::Pin,
    process::{ExitStatus, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    task::{Context, Poll, ready},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, ReadBuf},
    process::{Child, ChildStdout, Command},
    task::JoinHandle,
};

fn marker() -> String {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    format!(
        "synthetic-github-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

struct Fixture {
    _temp: tempfile::TempDir,
    home: PathBuf,
    path: PathBuf,
    markers: [String; 4],
}

impl Fixture {
    fn new(stand_in: bool) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().canonicalize().unwrap();
        let path = home.join("path");
        fs::create_dir(&path).unwrap();
        if stand_in {
            fs::copy(
                env!("CARGO_BIN_EXE_github-mcp-stand-in"),
                path.join("github-mcp-server"),
            )
            .unwrap();
        }
        Self {
            _temp: temp,
            home,
            path,
            markers: std::array::from_fn(|_| marker()),
        }
    }

    fn mode(&self, mode: &str) {
        fs::write(self.home.join("mode"), mode).unwrap();
    }

    fn seen(&self) -> Vec<Value> {
        found(&self.home)
    }

    fn no_leak(&self, bytes: &[u8]) {
        assert!(
            self.markers.iter().all(|marker| !bytes
                .windows(marker.len())
                .any(|window| window == marker.as_bytes())),
            "front disclosed a synthetic marker"
        );
    }

    async fn start(&self, token: Option<&str>) -> Front {
        self.start_mode(token, false).await
    }

    async fn writer(&self) -> Front {
        self.start_mode(Some(&self.markers[0]), true).await
    }

    async fn start_mode(&self, token: Option<&str>, write: bool) -> Front {
        let mut command = Command::new(env!("CARGO_BIN_EXE_conduit-github"));
        if write {
            command.arg("--write");
        }
        command
            .env_clear()
            .env("PATH", &self.path)
            .env("HOME", &self.home)
            .env("GH_TOKEN", &self.markers[1])
            .env("GITHUB_TOKEN", &self.markers[2])
            .env("EXTRA", &self.markers[3])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0)
            .kill_on_drop(true);
        if let Some(token) = token {
            command.env(TOKEN_VARIABLE, token);
        }
        let mut child = command.spawn().unwrap();
        let mut stderr = child.stderr.take().unwrap();
        let stderr = tokio::spawn(async move {
            let mut bytes = Vec::new();
            stderr.read_to_end(&mut bytes).await.unwrap();
            bytes
        });
        let raw = Arc::new(Mutex::new(Vec::new()));
        let service = wait_support::future(
            "MCP initialize handshake",
            wait_support::HANG,
            ().serve(AsyncRwTransport::new_client(
                Capture {
                    stdout: child.stdout.take().unwrap(),
                    raw: raw.clone(),
                },
                child.stdin.take().unwrap(),
            )),
        )
        .await
        .unwrap_or_else(|_| panic!("front could not initialize"));
        Front {
            child,
            service,
            stderr,
            raw,
        }
    }

    async fn active(&self) -> Front {
        self.start(Some(&self.markers[0])).await
    }
}

struct Capture {
    stdout: ChildStdout,
    raw: Arc<Mutex<Vec<u8>>>,
}

impl AsyncRead for Capture {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let start = buf.filled().len();
        ready!(Pin::new(&mut self.stdout).poll_read(cx, buf))?;
        self.raw
            .lock()
            .unwrap()
            .extend_from_slice(&buf.filled()[start..]);
        Poll::Ready(Ok(()))
    }
}

fn found(home: &Path) -> Vec<Value> {
    fs::read_to_string(home.join("seen"))
        .unwrap_or_default()
        .lines()
        .map(|line| {
            serde_json::from_str(line).unwrap_or_else(|_| panic!("invalid stand-in evidence"))
        })
        .collect()
}

struct Front {
    child: Child,
    service: RunningService<RoleClient, ()>,
    stderr: JoinHandle<Vec<u8>>,
    raw: Arc<Mutex<Vec<u8>>>,
}

impl Front {
    async fn call(&self, fixture: &Fixture, wire: Value) -> Value {
        let what = format!("{} reply", wire["name"].as_str().unwrap());
        let request =
            serde_json::from_value(wire).unwrap_or_else(|_| panic!("invalid test request"));
        let result =
            wait_support::future(&what, wait_support::HANG, self.service.call_tool(request))
                .await
                .unwrap_or_else(|_| panic!("front returned a protocol error"));
        let value = serde_json::to_value(result).unwrap();
        fixture.no_leak(&self.raw.lock().unwrap());
        fixture.no_leak(value.to_string().as_bytes());
        value
    }

    async fn stop(self, fixture: &Fixture) {
        assert!(self.finish(fixture, None).await.success());
    }

    async fn finish(
        self,
        fixture: &Fixture,
        signal: Option<rustix::process::Signal>,
    ) -> ExitStatus {
        let Self {
            mut child,
            service,
            stderr,
            raw,
        } = self;
        if let Some(signal) = signal {
            use rustix::process::{Signal, kill_process, kill_process_group};

            let pid = rustix::process::Pid::from_raw(child.id().unwrap() as i32).unwrap();
            if signal == Signal::KILL {
                kill_process_group(pid, signal).unwrap();
            } else {
                kill_process(pid, signal).unwrap();
            }
        } else {
            wait_support::future("client shutdown", wait_support::HANG, service.cancel())
                .await
                .expect("front transport did not close");
        }
        let status = wait_support::future("front process exit", wait_support::HANG, child.wait())
            .await
            .unwrap();
        let stderr = wait_support::future("stderr reader completion", wait_support::HANG, stderr)
            .await
            .unwrap();
        fixture.no_leak(&stderr);
        fixture.no_leak(&raw.lock().unwrap());
        assert!(stderr.is_empty(), "front emitted stderr");
        status
    }
}

fn call(operation: &str, arguments: Value) -> Value {
    json!({"name":operation,"arguments":arguments,"_meta":{
        "io.modelcontextprotocol/clientCapabilities":{"extensions":{EXTENSION:{"revision":"v0"}}},
        format!("{PREFIX}object"):"resource", format!("{PREFIX}operation"):format!("{ADDRESS}#{operation}"),
        format!("{PREFIX}invocation"):"invocation",format!("{PREFIX}caller"):"caller",
        format!("{PREFIX}filters"):[], format!("{PREFIX}revision"):"r1",format!("{PREFIX}conduit"):"read",
        format!("{PREFIX}config"):{"repository":"octo/allowed","token":{"kind":"Resource","id":"00000000-0000-4000-8000-000000000001"}}
    }})
}

fn failed(result: &Value, reason: &str) {
    assert_eq!(result["_meta"][OUTCOME], "failed");
    assert_eq!(result["isError"], true);
    assert!(result.get("structuredContent").is_none());
    assert!(
        result["content"][0]["text"]
            .as_str()
            .is_some_and(|message| message.contains(reason)),
        "expected fixed failure diagnosis"
    );
}

fn pid_exists(pid: u64) -> bool {
    rustix::process::test_kill_process(
        rustix::process::Pid::from_raw(i32::try_from(pid).unwrap()).unwrap(),
    )
    .is_ok()
}

async fn gone(pid: u64) {
    wait_support::future("stand-in process exit", wait_support::HANG, async {
        while pid_exists(pid) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
}

#[tokio::test]
async fn reads_go_to_the_configured_repository_alone() {
    let f = Fixture::new(true);
    let front = f.active().await;
    for arguments in [
        json!({"number":1,"repository":"octo/other"}),
        json!({"number":1,"owner":"other"}),
        json!({"number":1,"repo":"other"}),
        json!({"number":0}),
        json!({"number":1.4}),
        json!({}),
    ] {
        failed(
            &front.call(&f, call("issue.read.v1", arguments)).await,
            "arguments require only",
        );
    }
    for config in [
        json!("invalid"),
        json!({"repository":"octo/allowed"}),
        json!({"repository":"octo/allowed","token":{"kind":"Resource","id":"id"},"extra":true}),
        json!({"repository":"octo/..","token":{"kind":"Resource","id":"id"}}),
        json!({"repository":"octo/allowed","token":"literal"}),
    ] {
        let mut request = call("issue.read.v1", json!({"number":1}));
        request["_meta"][format!("{PREFIX}config")] = config;
        failed(&front.call(&f, request).await, "configuration requires");
    }
    failed(
        &front
            .call(&f, call("issue.list.v1", json!({"limit":101})))
            .await,
        "integer limit",
    );
    assert!(f.seen().is_empty());
    let operations = [
        (
            "issue.read.v1",
            json!({"number":1}),
            "issue_read",
            json!({"owner":"octo","repo":"allowed","method":"get","issue_number":1}),
        ),
        (
            "issue.list.v1",
            json!({"limit":4}),
            "list_issues",
            json!({"owner":"octo","repo":"allowed","perPage":4}),
        ),
        (
            "pull-request.read.v1",
            json!({"number":9}),
            "pull_request_read",
            json!({"owner":"octo","repo":"allowed","method":"get","pullNumber":9}),
        ),
        (
            "pull-request.list.v1",
            json!({"limit":5}),
            "list_pull_requests",
            json!({"owner":"octo","repo":"allowed","perPage":5}),
        ),
    ];
    for (index, (operation, arguments, tool, expected)) in operations.into_iter().enumerate() {
        let number = arguments[if operation.contains(".list.") {
            "limit"
        } else {
            "number"
        }]
        .clone();
        let result = front.call(&f, call(operation, arguments)).await;
        assert_eq!(result["_meta"][OUTCOME], "succeeded");
        assert!(
            result["structuredContent"]
                == json!({"data":{"owner":"octo","repo":"allowed","number":number}})
        );
        let log = f.seen();
        assert_eq!(log.len(), index + 2);
        assert!(log[index + 1] == json!({"tool":tool,"arguments":expected}));
    }
    let mut request = call("issue.read.v1", json!({"number":2}));
    request["_meta"][format!("{PREFIX}config")]["repository"] = json!("Else/Project_2");
    assert!(front.call(&f, request).await["structuredContent"]["data"]["repo"] == "Project_2");
    assert!(f.seen().last().unwrap()["arguments"]["owner"] == "Else");
    front.stop(&f).await;
}

#[tokio::test]
async fn the_token_reaches_the_server_and_nothing_else() {
    let f = Fixture::new(true);
    for token in [None, Some("")] {
        let front = f.start(token).await;
        let reply = front
            .call(&f, call("issue.read.v1", json!({"number":1})))
            .await;
        failed(&reply, "is absent or empty");
        front.stop(&f).await;
        assert!(f.seen().is_empty());
    }
    let front = f.active().await;
    f.mode("error");
    let reply = front
        .call(&f, call("issue.read.v1", json!({"number":1})))
        .await;
    failed(&reply, "before [token] after [token]");
    assert!(reply["content"][0]["text"].as_str().unwrap().len() <= 2048);
    let seen = f.seen();
    assert_eq!(
        seen[0]["environment"],
        json!([TOKEN_VARIABLE, "HOME", "PATH"])
    );
    assert!(seen[0]["digest"] == format!("{:x}", Sha256::digest(f.markers[0].as_bytes())));
    assert!(
        seen[0]["arguments"]
            == json!(["stdio", "--read-only", "--toolsets", "issues,pull_requests"])
    );
    f.no_leak(serde_json::to_string(&seen).unwrap().as_bytes());
    f.mode("token");
    let reply = front
        .call(&f, call("issue.read.v1", json!({"number":1})))
        .await;
    assert_eq!(reply["_meta"][OUTCOME], "succeeded");
    assert!(
        reply["structuredContent"]["data"]
            == json!({"first":"[token]","nested":["prefix [token] suffix",{"[token]":"key"}]})
    );
    front.stop(&f).await;
}

#[tokio::test]
async fn server_failures_fail_explicitly() {
    let f = Fixture::new(false);
    let request = || call("issue.read.v1", json!({"number":1}));
    let front = f.active().await;
    failed(&front.call(&f, request()).await, "was not found on PATH");
    front.stop(&f).await;
    fs::write(f.path.join("github-mcp-server"), "non-executable fixture").unwrap();
    let front = f.active().await;
    failed(&front.call(&f, request()).await, "could not be started");
    front.stop(&f).await;
    for (mode, diagnosis) in [
        (
            "missing-tool",
            "stand-in-232 is missing tool pull_request_read",
        ),
        (
            "missing-argument",
            "stand-in-232 tool list_issues is missing input property perPage",
        ),
    ] {
        let f = Fixture::new(true);
        f.mode(mode);
        let front = f.active().await;
        for _ in 0..2 {
            failed(&front.call(&f, request()).await, diagnosis);
        }
        assert_eq!(f.seen().len(), 1);
        front.stop(&f).await;
    }
    let f = Fixture::new(true);
    let front = f.active().await;
    for (mode, diagnosis) in [
        ("not-json", "not a JSON object or array"),
        ("scalar", "not a JSON object or array"),
        ("too-big", "exceeds 8 MiB"),
        ("exit", "exited during the call"),
    ] {
        f.mode(mode);
        failed(&front.call(&f, request()).await, diagnosis);
    }
    let old = f.seen()[0]["process"].as_u64().unwrap();
    gone(old).await;
    f.mode("");
    assert_eq!(
        front.call(&f, request()).await["_meta"][OUTCOME],
        "succeeded"
    );
    let new = f
        .seen()
        .into_iter()
        .filter_map(|event| event["process"].as_u64())
        .next_back()
        .unwrap();
    assert_ne!(old, new);
    front.stop(&f).await;
    gone(new).await;
}

#[tokio::test]
async fn the_server_stops_with_the_front() {
    for signal in [None, Some(rustix::process::Signal::TERM)] {
        let f = Fixture::new(true);
        let front = f.active().await;
        assert_eq!(
            front
                .call(&f, call("issue.read.v1", json!({"number":1})))
                .await["_meta"][OUTCOME],
            "succeeded"
        );
        let pid = f.seen()[0]["process"].as_u64().unwrap();
        assert!(pid_exists(pid));
        assert!(front.finish(&f, signal).await.success());
        gone(pid).await;
    }
}

#[tokio::test]
async fn repository_names_containing_the_token_fail_before_server_start() {
    for owner in [true, false] {
        let f = Fixture::new(true);
        let front = f.active().await;
        let mut request = call("issue.read.v1", json!({"number":1}));
        request["_meta"][format!("{PREFIX}config")]["repository"] = if owner {
            json!(format!("{}-owner/repo", f.markers[0]))
        } else {
            json!(format!("owner/repo-{}", f.markers[0]))
        };
        let result = front.call(&f, request).await;
        front.stop(&f).await;
        let seen = f.home.join("seen");
        if seen.exists() {
            f.no_leak(&fs::read(&seen).unwrap());
        }
        assert!(
            !seen.exists(),
            "an invalid configuration started the stand-in"
        );
        failed(
            &result,
            "configured owner or repository contains the active credential",
        );
    }
}

#[tokio::test]
async fn credential_bearing_filters_are_omitted_from_the_raw_refusal() {
    for in_key in [true, false] {
        let f = Fixture::new(true);
        let front = f.active().await;
        let mut request = call("issue.read.v1", json!({"number":1}));
        let arguments = if in_key {
            json!({"outer":[{format!("prefix-{}", f.markers[0]):"value"}]})
        } else {
            json!({"outer":[{"value":format!("prefix-{}-suffix", f.markers[0])}]})
        };
        request["_meta"][format!("{PREFIX}filters")] =
            json!([{"requirement":"example.org/unknown#limited.v1","arguments":arguments}]);
        let result = front.call(&f, request).await;
        front.stop(&f).await;
        assert!(f.seen().is_empty());
        assert!(result["_meta"].get(RESTRICTION).is_none());
        failed(&result, "requested filter contains the active credential");
    }
}

#[tokio::test]
async fn a_stubborn_server_stops_on_front_signals_and_abrupt_exit() {
    use rustix::process::{Pid, Signal, kill_process};
    use std::os::unix::process::ExitStatusExt;

    struct KillOnFailure(Option<Pid>);
    impl Drop for KillOnFailure {
        fn drop(&mut self) {
            if let Some(pid) = self.0 {
                let _ = kill_process(pid, Signal::KILL);
            }
        }
    }

    for signal in [Signal::HUP, Signal::QUIT, Signal::KILL] {
        let f = Fixture::new(true);
        f.mode("stay-alive-after-eof");
        let front = f.active().await;
        let result = front
            .call(&f, call("issue.read.v1", json!({"number":1})))
            .await;
        assert_eq!(result["_meta"][OUTCOME], "succeeded");
        let pid = f.seen()[0]["process"].as_u64().unwrap();
        assert!(pid_exists(pid));
        let mut cleanup = KillOnFailure(Pid::from_raw(i32::try_from(pid).unwrap()));
        let status = front.finish(&f, Some(signal)).await;
        gone(pid).await;
        cleanup.0 = None;
        if signal == Signal::KILL {
            assert_eq!(status.signal(), Some(signal.as_raw()));
        } else {
            assert!(status.success());
        }
    }
}

#[tokio::test]
async fn discovery_advertises_extension_and_refuses_unsupported_requests() {
    let f = Fixture::new(true);
    let front = f.active().await;
    let discovery = wait_support::future(
        "MCP discovery reply",
        wait_support::HANG,
        front.service.discover(
            serde_json::from_value(
                json!({"io.modelcontextprotocol/protocolVersion":"2026-07-28",
            "io.modelcontextprotocol/clientCapabilities":{}}),
            )
            .unwrap(),
        ),
    )
    .await
    .expect("discover failed");
    let wire = serde_json::to_value(discovery).unwrap();
    assert_eq!(
        wire["capabilities"]["extensions"][EXTENSION]["revision"],
        "v0"
    );
    let mut missing = call("issue.read.v1", json!({"number":1}));
    missing["_meta"]
        .as_object_mut()
        .unwrap()
        .remove("io.modelcontextprotocol/clientCapabilities");
    let result = wait_support::future(
        "issue.read.v1 capability refusal",
        wait_support::HANG,
        front
            .service
            .call_tool(serde_json::from_value(missing).unwrap()),
    )
    .await;
    assert!(matches!(result, Err(ServiceError::McpError(error)) if error.code.0 == -32021));
    let mut filtered = call("issue.read.v1", json!({"number":1}));
    let restriction = json!({"requirement":"example.org/unknown#limited.v1","arguments":{}});
    filtered["_meta"][format!("{PREFIX}filters")] = json!([restriction]);
    let result = front.call(&f, filtered).await;
    assert_eq!(result["_meta"][REASON], "unavailable");
    assert!(result["_meta"].get(OUTCOME).is_none());
    assert_eq!(result["_meta"][RESTRICTION], restriction);
    assert!(f.seen().is_empty());
    front.stop(&f).await;
}

const HEAD: &str = "1111111111111111111111111111111111111111";
const MOVED: &str = "2222222222222222222222222222222222222222";
const SQUASH: &str = "3333333333333333333333333333333333333333";
const WRITE_FLAGS: [&str; 3] = [
    "stdio",
    "--tools",
    "list_pull_requests,create_pull_request,pull_request_read,merge_pull_request",
];

fn write_call(merge: bool) -> Value {
    let mut request = if merge {
        call(
            "pull-request.merge.v1",
            json!({
                "number":1,"expectedHead":HEAD,"title":"Squash title","message":"Squash message"
            }),
        )
    } else {
        call(
            "pull-request.create.v1",
            json!({
                "head":"topic/change","title":"Change title","body":"Change body"
            }),
        )
    };
    request["_meta"][format!("{PREFIX}config")]["base"] = json!("main");
    request
}

fn seed(f: &Fixture, state: &str, merged: bool, base: &str, sha: &str) {
    fs::write(
        f.home.join("pulls.json"),
        json!([{
            "number":1,"head":{"ref":"topic/change","sha":sha},
            "base":{"ref":base},"state":state,"merged":merged
        }])
        .to_string(),
    )
    .unwrap();
}

fn calls(f: &Fixture) -> Vec<Value> {
    f.seen()
        .into_iter()
        .filter(|row| row.get("tool").is_some())
        .collect()
}

fn unknown(result: &Value, name: &str) {
    assert_eq!(result["_meta"][OUTCOME], "unknown");
    assert_eq!(result["isError"], true);
    assert!(result["_meta"].get(REASON).is_none());
    assert!(
        result["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains(name)
    );
}

#[tokio::test]
async fn pull_requests_are_created_and_merged_in_the_configured_repository() {
    let f = Fixture::new(true);
    fs::write(f.home.join("pulls.json"), "[]").unwrap();
    let front = f.writer().await;
    for merge in [false, true] {
        for field in ["repository", "owner", "base", "merge_method"] {
            let mut request = write_call(merge);
            request["arguments"][field] = json!("other");
            failed(&front.call(&f, request).await, "arguments");
        }
        for base in [
            Value::Null,
            json!("bad..branch"),
            json!("-bad"),
            json!("a.lock/b"),
        ] {
            let mut request = write_call(merge);
            let config = request["_meta"][format!("{PREFIX}config")]
                .as_object_mut()
                .unwrap();
            if base.is_null() {
                config.remove("base");
            } else {
                config.insert("base".into(), base);
            }
            failed(&front.call(&f, request).await, "configuration");
        }
    }
    let mut request = write_call(false);
    request["arguments"]["head"] = json!("main");
    failed(&front.call(&f, request).await, "head");
    assert!(f.seen().is_empty());
    let created = front.call(&f, write_call(false)).await;
    assert_eq!(created["_meta"][OUTCOME], "succeeded");
    assert_eq!(
        created["structuredContent"],
        json!({"number":1,"url":"https://github.com/octo/allowed/pull/1"})
    );
    let merged = front.call(&f, write_call(true)).await;
    assert_eq!(merged["_meta"][OUTCOME], "succeeded");
    assert_eq!(merged["structuredContent"], json!({"sha":SQUASH}));
    assert_eq!(f.seen()[0]["arguments"], json!(WRITE_FLAGS));
    assert_eq!(
        calls(&f),
        vec![
            json!({"tool":"list_pull_requests","arguments":{"owner":"octo","repo":"allowed","state":"open","head":"octo:topic/change","base":"main"}}),
            json!({"tool":"create_pull_request","arguments":{"owner":"octo","repo":"allowed","title":"Change title","head":"topic/change","base":"main","body":"Change body"}}),
            json!({"tool":"pull_request_read","arguments":{"method":"get","owner":"octo","repo":"allowed","pullNumber":1}}),
            json!({"tool":"merge_pull_request","arguments":{"owner":"octo","repo":"allowed","pullNumber":1,"merge_method":"squash","commit_title":"Squash title","commit_message":"Squash message","expectedHeadSha":HEAD}}),
        ]
    );
    front.stop(&f).await;
}

#[tokio::test]
async fn a_merge_is_refused_unless_the_head_is_the_expected_commit() {
    for (state, merged, base, sha, message) in [
        ("open", false, "main", MOVED, "not the expected"),
        ("closed", true, "main", HEAD, "already merged"),
        ("closed", false, "main", HEAD, "is closed"),
        ("open", false, "other", HEAD, "targets other, not main"),
    ] {
        let f = Fixture::new(true);
        seed(&f, state, merged, base, sha);
        let front = f.writer().await;
        let result = front.call(&f, write_call(true)).await;
        failed(&result, message);
        failed(&result, "nothing merged");
        failed(
            &result,
            "read the pull request through pull-request.read.v1 before trying again",
        );
        let text = result["content"][0]["text"].as_str().unwrap();
        assert_eq!(text.matches("pull request #1").count(), 1);
        assert!(text.ends_with("nothing merged"));
        if sha != HEAD {
            failed(&result, "gate the new head before merging again");
        }
        assert!(calls(&f).iter().all(|r| r["tool"] != "merge_pull_request"));
        front.stop(&f).await;
    }
    let f = Fixture::new(true);
    seed(&f, "open", false, "main", HEAD);
    f.mode("move-head");
    let front = f.writer().await;
    let result = front.call(&f, write_call(true)).await;
    failed(&result, "the head is now");
    failed(&result, MOVED);
    failed(&result, "gate the new head before merging again");
    let pulls: Value =
        serde_json::from_slice(&fs::read(f.home.join("pulls.json")).unwrap()).unwrap();
    assert_eq!(pulls[0]["state"], "open");
    assert_eq!(calls(&f).len(), 3);
    front.stop(&f).await;

    let f = Fixture::new(true);
    let front = f.writer().await;
    let result = front.call(&f, write_call(true)).await;
    failed(&result, "could not read");
    failed(
        &result,
        "read the pull request through pull-request.read.v1 before trying again",
    );
    let text = result["content"][0]["text"].as_str().unwrap();
    assert_eq!(text.matches("pull request #1").count(), 1);
    assert!(text.ends_with("nothing merged"));
    assert_eq!(calls(&f).len(), 1);
    front.stop(&f).await;
}

#[tokio::test]
async fn writes_are_unknown_unless_their_effect_is_known() {
    for merge in [false, true] {
        for mode in [
            "write-exit",
            "error-after-effect",
            "error-after-effect-unreadable",
            "error-after-effect-malformed",
            "wrong-url",
            "write-not-json",
            "write-too-big",
            "write-hold",
        ] {
            if (merge && mode == "wrong-url")
                || (!merge
                    && matches!(
                        mode,
                        "error-after-effect-unreadable" | "error-after-effect-malformed"
                    ))
            {
                continue;
            }
            let f = Fixture::new(true);
            if merge {
                seed(&f, "open", false, "main", HEAD);
            } else {
                fs::write(f.home.join("pulls.json"), "[]").unwrap();
            }
            f.mode(mode);
            let front = f.writer().await;
            if mode == "write-hold" {
                let request = serde_json::from_value(write_call(merge)).unwrap();
                let peer = front.service.peer().clone();
                let pending = tokio::spawn(async move { peer.call_tool(request).await });
                wait_support::future("write sent to stand-in", wait_support::HANG, async {
                    while calls(&f).len() < 2 {
                        tokio::time::sleep(Duration::from_millis(10)).await;
                    }
                })
                .await;
                let pid = f.seen()[0]["process"].as_u64().unwrap();
                front.finish(&f, Some(rustix::process::Signal::TERM)).await;
                if let Ok(result) =
                    wait_support::future("pending write reply", wait_support::HANG, pending)
                        .await
                        .unwrap()
                {
                    unknown(
                        &serde_json::to_value(result).unwrap(),
                        if merge {
                            "pull-request.read.v1"
                        } else {
                            "pull-request.list.v1"
                        },
                    );
                }
                gone(pid).await;
            } else {
                let result = front.call(&f, write_call(merge)).await;
                unknown(
                    &result,
                    if merge {
                        "pull-request.read.v1"
                    } else {
                        "pull-request.list.v1"
                    },
                );
                if merge && mode.starts_with("error-after-effect") {
                    let text = result["content"][0]["text"].as_str().unwrap();
                    if mode == "error-after-effect" {
                        assert!(
                            text.contains("; pull request #1 is now merged; merge is not known")
                        );
                        assert!(!text.contains("readback could not establish"));
                    } else {
                        assert!(
                            text.contains(
                                "readback could not establish that the write had no effect"
                            )
                        );
                        assert!(!text.contains("is now merged"));
                    }
                    assert_eq!(calls(&f).len(), 3);
                }
                front.stop(&f).await;
            }
        }
        let f = Fixture::new(true);
        if merge {
            seed(&f, "open", false, "main", HEAD);
        } else {
            fs::write(f.home.join("pulls.json"), "[]").unwrap();
        }
        f.mode("error-no-effect");
        let front = f.writer().await;
        let result = front.call(&f, write_call(merge)).await;
        failed(&result, "synthetic refusal");
        failed(
            &result,
            if merge {
                "nothing merged"
            } else {
                "nothing created"
            },
        );
        assert!(
            !result["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("the head is now")
        );
        assert_eq!(calls(&f).len(), 3);
        assert_eq!(
            calls(&f)[2]["tool"],
            if merge {
                "pull_request_read"
            } else {
                "list_pull_requests"
            }
        );
        front.stop(&f).await;
    }
    let f = Fixture::new(true);
    seed(&f, "open", false, "main", HEAD);
    let front = f.writer().await;
    failed(&front.call(&f, write_call(false)).await, "pull request #1");
    assert_eq!(calls(&f).len(), 1);
    front.stop(&f).await;
}

#[tokio::test]
async fn the_writer_runs_its_own_server_and_keeps_its_token() {
    for merge in [false, true] {
        for token in [None, Some("")] {
            let f = Fixture::new(true);
            let front = f.start_mode(token, true).await;
            failed(&front.call(&f, write_call(merge)).await, "absent or empty");
            front.stop(&f).await;
            assert!(f.seen().is_empty());
        }
        let f = Fixture::new(true);
        if merge {
            seed(&f, "open", false, "main", HEAD);
        } else {
            fs::write(f.home.join("pulls.json"), "[]").unwrap();
        }
        f.mode("error-no-effect");
        let front = f.writer().await;
        let mut request = write_call(merge);
        request["arguments"]["title"] = json!(f.markers[0]);
        failed(&front.call(&f, request).await, "credential");
        assert!(f.seen().is_empty());
        failed(&front.call(&f, write_call(merge)).await, "[token]");
        let seen = f.seen();
        assert_eq!(
            seen[0]["environment"],
            json!([TOKEN_VARIABLE, "HOME", "PATH"])
        );
        assert!(
            seen[0]["digest"] == format!("{:x}", Sha256::digest(f.markers[0].as_bytes())),
            "wrong synthetic credential"
        );
        assert_eq!(seen[0]["arguments"], json!(WRITE_FLAGS));
        front.stop(&f).await;
    }
    for write in [false, true] {
        let f = Fixture::new(true);
        let front = f.start_mode(Some(&f.markers[0]), write).await;
        let info = front.service.peer_info();
        let server = info
            .as_ref()
            .and_then(|i| i.server_info.as_ref())
            .expect("initialize must return serverInfo");
        assert_eq!(server.name, "conduit-github");
        assert_eq!(server.version, "0.1.0");
        let tools = wait_support::future(
            "writer tool list",
            wait_support::HANG,
            front.service.list_all_tools(),
        )
        .await
        .unwrap();
        let names: Vec<_> = tools.iter().map(|t| t.name.as_ref()).collect();
        if write {
            assert_eq!(
                names,
                vec!["pull-request.create.v1", "pull-request.merge.v1"]
            );
            failed(
                &front
                    .call(&f, call("issue.read.v1", json!({"number":1})))
                    .await,
                "unknown pull-request writer operation",
            );
            let mut filtered = write_call(true);
            let restriction =
                json!({"requirement":"example.org/unknown#limited.v1","arguments":{}});
            filtered["_meta"][format!("{PREFIX}filters")] = json!([restriction]);
            let result = front.call(&f, filtered).await;
            assert_eq!(result["_meta"][REASON], "unavailable");
            assert_eq!(result["_meta"][RESTRICTION], restriction);
            assert!(result["_meta"].get(OUTCOME).is_none());
            assert!(
                result["content"][0]["text"]
                    .as_str()
                    .unwrap()
                    .contains("pull-request writer cannot apply the requested filter")
            );
        } else {
            assert_eq!(
                names,
                vec![
                    "issue.read.v1",
                    "issue.list.v1",
                    "pull-request.read.v1",
                    "pull-request.list.v1"
                ]
            );
            failed(&front.call(&f, write_call(true)).await, "unknown");
        }
        assert!(f.seen().is_empty());
        front.stop(&f).await;
    }
}

#[tokio::test]
async fn a_missing_write_tool_or_property_fails_every_write() {
    for mode in ["missing-expected-head", "missing-write-tool"] {
        let f = Fixture::new(true);
        f.mode(mode);
        let front = f.writer().await;
        for merge in [false, true] {
            let result = front.call(&f, write_call(merge)).await;
            for message in ["merge_pull_request", "stand-in-232"] {
                failed(&result, message);
            }
            if mode == "missing-expected-head" {
                failed(&result, "expectedHeadSha");
            }
        }
        assert!(calls(&f).is_empty());
        front.stop(&f).await;
    }
}
