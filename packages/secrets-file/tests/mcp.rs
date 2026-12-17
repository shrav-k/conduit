#![cfg(unix)]
mod wait_support;
use rmcp::{
    RoleClient, ServiceExt,
    model::*,
    service::{RunningService, ServiceError},
    transport::TokioChildProcess,
};
use secrets_file::{EXTENSION, MAX_VALUE_BYTES, OPERATION, OUTCOME, PREFIX, REASON, RESTRICTION};
use serde_json::{Value, json};
use std::{
    fs::{self, File, FileTimes, Permissions},
    os::unix::fs::{PermissionsExt, symlink},
    path::Path,
    process::Stdio,
    time::SystemTime,
};
use tokio::{io::AsyncReadExt, task::JoinHandle};

struct Client {
    service: RunningService<RoleClient, ()>,
    stderr: JoinHandle<Vec<u8>>,
}

impl Client {
    async fn start(marker: &str, dir: &Path) -> Self {
        fs::set_permissions(dir, Permissions::from_mode(0o700)).unwrap();
        Self::spawn(marker, Some(File::open(dir).unwrap())).await
    }

    async fn spawn(marker: &str, file: Option<File>) -> Self {
        let mut command = tokio::process::Command::new(env!("CARGO_BIN_EXE_secrets-file"));
        command
            .env_clear()
            .env("PROVIDER_FILE_SYNTHETIC_FALLBACK", marker);
        use std::os::fd::AsRawFd;
        unsafe {
            command.pre_exec(move || {
                let Some(file) = &file else {
                    libc::close(3);
                    return Ok(());
                };
                let fd = file.as_raw_fd();
                if libc::dup2(fd, 3) < 0 || libc::fcntl(3, libc::F_SETFD, 0) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                libc::umask(0);
                Ok(())
            });
        }
        let (transport, stderr) = TokioChildProcess::builder(command)
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn provider");
        let mut stderr = stderr.expect("capture stderr");
        let stderr = tokio::spawn(async move {
            let mut bytes = Vec::new();
            stderr
                .read_to_end(&mut bytes)
                .await
                .expect("capture provider stderr");
            bytes
        });
        let service = wait_support::future(
            "MCP initialize handshake",
            wait_support::HANG,
            ().serve(transport),
        )
        .await
        .unwrap_or_else(|_| panic!("provider startup failed"));
        Self { service, stderr }
    }

    async fn call(&self, request: CallToolRequestParams) -> Value {
        let result = wait_support::future(
            "get-secret.v1 reply",
            wait_support::HANG,
            self.service.call_tool(request),
        )
        .await
        .unwrap_or_else(|_| panic!("MCP call failed"));
        serde_json::to_value(result).expect("serialize result")
    }

    async fn stop(self) {
        self.service
            .cancel()
            .await
            .unwrap_or_else(|_| panic!("provider shutdown failed"));
        let bytes =
            wait_support::future("stderr reader completion", wait_support::HANG, self.stderr)
                .await
                .expect("stderr task failed");
        assert!(bytes.is_empty(), "provider wrote a stderr line");
    }
}

fn marker() -> String {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    format!(
        "CONDUIT SYNTHETIC VALUE {} {}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

fn request(config: Value) -> CallToolRequestParams {
    serde_json::from_value(json!({"name":"get-secret.v1","arguments":{},"_meta":{
        "io.modelcontextprotocol/clientCapabilities":{"extensions":{EXTENSION:{"revision":"v0"}}},
        "io.github.shrav-k.conduit/object":"secret-object",
        "io.github.shrav-k.conduit/operation":OPERATION,
        "io.github.shrav-k.conduit/invocation":"test-invocation",
        "io.github.shrav-k.conduit/caller":"setup-caller",
        "io.github.shrav-k.conduit/filters":[],
        "io.github.shrav-k.conduit/config":config,
        "io.github.shrav-k.conduit/revision":"r1",
        "io.github.shrav-k.conduit/conduit":"object-secret-conduit"
    }}))
    .expect("build request")
}

fn with_meta(request: CallToolRequestParams, key: &str, value: Value) -> CallToolRequestParams {
    let mut wire = serde_json::to_value(request).expect("serialize request");
    wire["_meta"][key] = value;
    serde_json::from_value(wire).expect("build request")
}

fn private_file(path: &Path, bytes: &[u8]) {
    fs::write(path, bytes).expect("write fixture");
    fs::set_permissions(path, Permissions::from_mode(0o600)).expect("set fixture permissions");
}

fn failed(wire: &Value, marker: &str, reason: &str) {
    assert!(wire["_meta"][OUTCOME] == "failed");
    assert!(wire["_meta"].get(REASON).is_none());
    assert!(wire["isError"] == true);
    assert!(wire.get("structuredContent").is_none());
    assert!(wire.get("value").is_none());
    assert!(
        !wire.to_string().contains(marker),
        "answer leaked the synthetic marker"
    );
    assert!(
        wire["content"][0]["text"]
            .as_str()
            .is_some_and(|message| message.contains(reason)),
        "missing explicit failure reason"
    );
}

fn succeeded(wire: &Value, expected: &str) {
    assert!(wire["_meta"][OUTCOME] == "succeeded");
    assert!(wire["_meta"].get(REASON).is_none());
    assert!(wire["isError"] == false);
    assert!(wire["content"].as_array().is_some_and(Vec::is_empty));
    assert!(
        wire["structuredContent"]["value"] == expected,
        "incorrect secret value"
    );
    let schema = secrets_file::output_schema();
    assert!(
        jsonschema::validator_for(&schema)
            .expect("output schema")
            .is_valid(&wire["structuredContent"])
    );
}

fn reset_access_time(path: &Path) -> SystemTime {
    File::open(path)
        .expect("open fixture")
        .set_times(FileTimes::new().set_accessed(SystemTime::UNIX_EPOCH))
        .expect("set access time");
    fs::metadata(path)
        .expect("fixture stat")
        .accessed()
        .expect("access time")
}

#[tokio::test]
async fn discovery_and_extension_refusal_read_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("secret");
    let marker = marker();
    private_file(&path, marker.as_bytes());
    let client = Client::start(&marker, dir.path()).await;
    let discovery = client
        .service
        .discover(
            serde_json::from_value(json!({
                "io.modelcontextprotocol/protocolVersion":"2026-07-28",
                "io.modelcontextprotocol/clientCapabilities":{}
            }))
            .unwrap(),
        )
        .await
        .unwrap_or_else(|_| panic!("discovery failed"));
    let wire = serde_json::to_value(discovery).unwrap();
    assert!(wire["capabilities"]["extensions"][EXTENSION]["revision"] == "v0");
    let tools = client
        .service
        .list_all_tools()
        .await
        .unwrap_or_else(|_| panic!("tool discovery failed"));
    assert!(
        tools.len() == 2 && tools[0].name == "get-secret.v1" && tools[1].name == "set-secret.v1"
    );
    let set = serde_json::to_value(&tools[1]).unwrap();
    assert_eq!(set["inputSchema"], secrets_file::output_schema());
    assert!(set.get("outputSchema").is_none());
    let tool = serde_json::to_value(&tools[0]).unwrap();
    assert!(tool["outputSchema"] == secrets_file::output_schema());
    for revision in [None, Some("v1")] {
        let before = reset_access_time(&path);
        let capabilities = revision.map_or(
            json!({}),
            |revision| json!({"extensions":{EXTENSION:{"revision":revision}}}),
        );
        let call = with_meta(
            request(json!({"entry":"secret"})),
            "io.modelcontextprotocol/clientCapabilities",
            capabilities,
        );
        let result = wait_support::future(
            "get-secret.v1 capability refusal",
            wait_support::HANG,
            client.service.call_tool(call),
        )
        .await;
        let Err(ServiceError::McpError(error)) = result else {
            panic!("expected capability error")
        };
        assert!(error.code.0 == -32021);
        assert!(
            error.data.as_ref().unwrap()["requiredCapabilities"]["extensions"][EXTENSION]["revision"]
                == "v0"
        );
        assert!(!error.message.contains(&marker));
        assert!(!error.data.unwrap().to_string().contains(&marker));
        assert!(fs::metadata(&path).unwrap().accessed().unwrap() == before);
    }
    client.stop().await;
}

#[tokio::test]
async fn filters_return_reason_and_restriction_without_reading() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("secret");
    let marker = marker();
    private_file(&path, marker.as_bytes());
    let client = Client::start(&marker, dir.path()).await;
    let restriction = json!({"requirement":"example.org/test-requirements#deny.v1","arguments":{"scope":"nothing"}});
    for config in [json!({"entry":"secret"}), json!({})] {
        let before = reset_access_time(&path);
        let call = with_meta(
            request(config),
            &format!("{PREFIX}filters"),
            json!([restriction, {"requirement":"example.org/test-requirements#second.v1","arguments":{}}]),
        );
        let wire = client.call(call).await;
        assert!(wire["isError"] == true);
        assert!(wire["_meta"][REASON] == "unavailable");
        assert!(wire["_meta"][RESTRICTION] == restriction);
        assert!(wire["_meta"].get(OUTCOME).is_none());
        assert!(wire.get("structuredContent").is_none());
        assert!(!wire.to_string().contains(&marker));
        assert!(fs::metadata(&path).unwrap().accessed().unwrap() == before);
    }
    client.stop().await;
}

#[tokio::test]
async fn utf8_newline_boundaries_and_no_cache() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("secret");
    let marker = marker();
    let client = Client::start(&marker, dir.path()).await;
    for content in [
        marker.clone(),
        format!("{marker}\n"),
        format!("{marker}\n\n"),
        format!("{marker}\r\n"),
        format!("{marker} λ雪"),
        String::new(),
        "\n".into(),
        "x".repeat(MAX_VALUE_BYTES),
        "λ".repeat(MAX_VALUE_BYTES / 2),
    ] {
        let wire = client.call(replace(&content)).await;
        assert!(wire["_meta"][OUTCOME] == "succeeded" && wire.get("structuredContent").is_none());
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o7777,
            0o600
        );
        assert!(fs::read(&path).unwrap() == content.as_bytes());
        succeeded(
            &client.call(request(json!({"entry":"secret"}))).await,
            &content,
        );
    }
    failed(
        &client.call(replace(&"x".repeat(MAX_VALUE_BYTES + 1))).await,
        &marker,
        "size bound",
    );
    // Replacing and removing the file affects the very next request; no cache or copy survives.
    let replacement = dir.path().join("replacement");
    private_file(&replacement, marker.as_bytes());
    fs::rename(&replacement, &path).unwrap();
    succeeded(
        &client.call(request(json!({"entry":"secret"}))).await,
        &marker,
    );
    fs::remove_file(&path).unwrap();
    failed(
        &client.call(request(json!({"entry":"secret"}))).await,
        &marker,
        "missing",
    );
    assert!(
        fs::read_dir(dir.path())
            .unwrap()
            .all(|e| e.unwrap().file_name() == ".secret.lock")
    );
    client.stop().await;
}

#[tokio::test]
async fn unsafe_files_fail_without_echoing_or_logging() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("secret");
    let marker = marker();
    let client = Client::start(&marker, dir.path()).await;
    failed(
        &client.call(request(json!({"entry":"secret"}))).await,
        &marker,
        "missing",
    );
    private_file(&path, marker.as_bytes());
    // Independent checks for group/other read, write and execute, including Docker mode.
    for mode in [0o604, 0o640, 0o620, 0o602, 0o610, 0o601, 0o444, 0o644] {
        fs::set_permissions(&path, Permissions::from_mode(mode)).unwrap();
        failed(
            &client.call(request(json!({"entry":"secret"}))).await,
            &marker,
            "permissions",
        );
    }
    fs::set_permissions(&path, Permissions::from_mode(0o600)).unwrap();
    let link = dir.path().join("link");
    symlink(&path, &link).unwrap();
    failed(
        &client.call(request(json!({"entry":"link"}))).await,
        &marker,
        "symbolic link",
    );
    fs::create_dir(dir.path().join("folder")).unwrap();
    fs::hard_link(&path, dir.path().join("copy")).unwrap();
    failed(
        &client.call(request(json!({"entry":"secret"}))).await,
        &marker,
        "links",
    );
    fs::remove_file(dir.path().join("copy")).unwrap();
    let fifo = dir.path().join("fifo");
    // rustix has no mkfifoat on macOS; mkfifo(1) is on every Unix.
    let made = std::process::Command::new("mkfifo")
        .arg("-m")
        .arg("600")
        .arg(&fifo)
        .status()
        .unwrap();
    assert!(made.success());
    failed(
        &client.call(request(json!({"entry":"fifo"}))).await,
        &marker,
        "not a regular file",
    );
    failed(
        &client.call(request(json!({"entry":"folder"}))).await,
        &marker,
        "not a regular file",
    );
    let mut too_large = marker.as_bytes().to_vec();
    too_large.resize(MAX_VALUE_BYTES + 1, b'X');
    private_file(&path, &too_large);
    failed(
        &client.call(request(json!({"entry":"secret"}))).await,
        &marker,
        "size bound",
    );
    let mut invalid = marker.as_bytes().to_vec();
    invalid.push(0xff);
    private_file(&path, &invalid);
    failed(
        &client.call(request(json!({"entry":"secret"}))).await,
        &marker,
        "not valid UTF-8",
    );
    client.stop().await;
}

#[tokio::test]
async fn unreadable_file_fails_unless_running_as_root() {
    if rustix::process::geteuid().is_root() {
        eprintln!("SKIPPED unreadable-file case: tests run as root");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("secret");
    let marker = marker();
    private_file(&path, marker.as_bytes());
    fs::set_permissions(&path, Permissions::from_mode(0o000)).unwrap();
    let client = Client::start(&marker, dir.path()).await;
    failed(
        &client.call(request(json!({"entry":"secret"}))).await,
        &marker,
        "unreadable",
    );
    client.stop().await;
}

#[tokio::test]
async fn extra_or_missing_locator_and_malformed_requests_fail() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("secret");
    let marker = marker();
    private_file(&path, marker.as_bytes());
    let client = Client::start(&marker, dir.path()).await;
    for config in [
        json!({"path":path,"value":marker}),
        json!({}),
        json!({"value":marker}),
        json!({"path":marker}),
        json!({"path":null}),
        json!({"path":"relative"}),
        json!({"path":"/invalid\u{0000}path"}),
        json!(marker),
    ] {
        let before = reset_access_time(&path);
        failed(
            &client.call(request(config)).await,
            &marker,
            "configuration",
        );
        assert!(fs::metadata(&path).unwrap().accessed().unwrap() == before);
    }
    for field in [
        "object",
        "invocation",
        "caller",
        "operation",
        "filters",
        "revision",
        "conduit",
    ] {
        let before = reset_access_time(&path);
        let wire = client
            .call(with_meta(
                request(json!({"entry":"secret"})),
                &format!("{PREFIX}{field}"),
                Value::Null,
            ))
            .await;
        failed(
            &wire,
            &marker,
            if field == "operation" {
                "operation"
            } else {
                "metadata"
            },
        );
        assert!(fs::metadata(&path).unwrap().accessed().unwrap() == before);
    }
    client.stop().await;
}

#[tokio::test]
async fn parent_swap_does_not_redirect_either_operation() {
    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().join("real");
    let other = dir.path().join("other");
    let held = dir.path().join("held");
    fs::create_dir(&real).unwrap();
    fs::create_dir(&other).unwrap();
    let marker = marker();
    private_file(&real.join("secret"), marker.as_bytes());
    private_file(&other.join("secret"), b"other");
    let client = Client::start(&marker, &real).await;
    fs::rename(&real, &held).unwrap();
    symlink(&other, &real).unwrap();
    succeeded(
        &client.call(request(json!({"entry":"secret"}))).await,
        &marker,
    );
    assert!(client.call(replace("new")).await["_meta"][OUTCOME] == "succeeded");
    assert_eq!(fs::read(held.join("secret")).unwrap(), b"new");
    assert_eq!(fs::read(other.join("secret")).unwrap(), b"other");
    client.stop().await;
}

fn replace(value: &str) -> CallToolRequestParams {
    let mut wire = serde_json::to_value(request(json!({"entry":"secret"}))).unwrap();
    wire["name"] = json!("set-secret.v1");
    wire["arguments"] = json!({"value":value});
    wire["_meta"]
        .as_object_mut()
        .unwrap()
        .remove(&format!("{PREFIX}conduit"));
    wire["_meta"][format!("{PREFIX}operation")] = json!(secrets_file::SET);
    serde_json::from_value(wire).unwrap()
}

#[tokio::test]
async fn wrong_binding_surplus_arguments_and_invalid_entries_do_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let marker = marker();
    let client = Client::start(&marker, dir.path()).await;
    let mut call = replace(&marker);
    call.arguments
        .as_mut()
        .unwrap()
        .insert("entry".into(), json!("bad"));
    failed(&client.call(call).await, &marker, "only value");
    for (key, value) in [("operation", json!(OPERATION)), ("conduit", json!("grant"))] {
        let wire = client
            .call(with_meta(
                replace(&marker),
                &format!("{PREFIX}{key}"),
                value,
            ))
            .await;
        failed(
            &wire,
            &marker,
            if key == "operation" {
                "operation"
            } else {
                "metadata"
            },
        );
    }
    for entry in [
        "",
        "X",
        "a.b",
        "/name",
        "x/../y",
        "x\n",
        "a\0b",
        "α",
        "-a",
        "_a",
        "%61",
        &"x".repeat(128),
    ] {
        let wire = client
            .call(with_meta(
                replace(&marker),
                &format!("{PREFIX}config"),
                json!({"entry":entry}),
            ))
            .await;
        failed(&wire, &marker, "configuration");
    }
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    client.stop().await;
}

#[tokio::test]
async fn descriptor_is_mandatory_and_independent_processes_serialize_replacements() {
    let marker = marker();
    let absent = Client::spawn(&marker, None).await;
    failed(
        &absent.call(replace(&marker)).await,
        &marker,
        "directory unavailable",
    );
    failed(
        &absent.call(request(json!({"entry":"secret"}))).await,
        &marker,
        "directory unavailable",
    );
    absent.stop().await;
    serialize_replacements(&marker).await;
}

// Two independent provider processes replace one entry at once while a third reads it, in a
// new directory, so the first pair also races to create the entry's lock file. They share one
// temporary name, so both succeeding with a whole value left means the lock serialized them.
async fn serialize_replacements(marker: &str) {
    let dir = tempfile::tempdir().unwrap();
    let a = Client::start(marker, dir.path()).await;
    let b = Client::start(marker, dir.path()).await;
    let reader = Client::start(marker, dir.path()).await;
    let x = "a".repeat(MAX_VALUE_BYTES);
    let y = "β".repeat(MAX_VALUE_BYTES / 2);
    private_file(&dir.path().join("secret"), marker.as_bytes());
    private_file(&dir.path().join("other"), b"other");
    for _ in 0..8 {
        let (left, right, read) = tokio::join!(
            a.call(replace(&x)),
            b.call(replace(&y)),
            reader.call(request(json!({"entry":"secret"})))
        );
        for response in [left, right] {
            assert!(
                response["_meta"][OUTCOME] == "succeeded"
                    && response.get("structuredContent").is_none(),
                "a concurrent replacement was not serialized: {}",
                response["content"]
            );
        }
        let value = read["structuredContent"]["value"].as_str().unwrap();
        assert!(value == x || value == y || value == marker);
    }
    let value = fs::read(dir.path().join("secret")).unwrap();
    assert!(value == x.as_bytes() || value == y.as_bytes());
    assert_eq!(fs::read(dir.path().join("other")).unwrap(), b"other");
    let lock = fs::symlink_metadata(dir.path().join(".secret.lock")).unwrap();
    assert!(lock.is_file() && lock.permissions().mode() & 0o7777 == 0o600);
    let mut names: Vec<_> = fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    names.sort();
    assert_eq!(names, [".secret.lock", "other", "secret"]);
    for client in [a, b, reader] {
        client.stop().await;
    }
}

#[tokio::test]
async fn independent_processes_serialize_replacements_on_a_new_lock_file_fifty_times() {
    let marker = marker();
    for _ in 0..50 {
        serialize_replacements(&marker).await;
    }
}
