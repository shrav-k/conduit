mod wait_support;
use conduit_linear::{
    CONTRACTS, EXTENSION, OPERATIONS, OUTCOME, PREFIX, REASON, REQUIREMENT, RESTRICTION, valid,
};
use linear_stand_in::{IssueFixture, Stub, StubConfig, SyntheticToken};
use rmcp::{
    RoleClient, ServiceExt,
    service::{RunningService, ServiceError},
    transport::TokioChildProcess,
};
use serde_json::{Value, json};
use std::{process::Stdio, time::Duration};

struct Process {
    client: RunningService<RoleClient, ()>,
    stderr: tempfile::NamedTempFile,
    forbidden: Vec<String>,
}
impl Process {
    async fn start(endpoint: &str, key: &SyntheticToken, control: &SyntheticToken) -> Self {
        let stderr = tempfile::NamedTempFile::new().unwrap();
        let mut command = tokio::process::Command::new(env!("CARGO_BIN_EXE_conduit-linear"));
        command
            .env_clear()
            .env("LINEAR_BASE_URL", endpoint)
            .env("LINEAR_API_KEY", key.expose())
            .stderr(Stdio::from(stderr.reopen().unwrap()));
        let client = wait_support::future(
            "MCP initialize handshake",
            wait_support::HANG,
            ().serve(TokioChildProcess::new(command).unwrap()),
        )
        .await
        .unwrap_or_else(|_| panic!("stdio startup failed"));
        Self {
            client,
            stderr,
            forbidden: vec![key.expose().to_owned(), control.expose().to_owned()],
        }
    }
    fn clean(&self, value: &Value) {
        let text = value.to_string();
        assert!(
            self.forbidden.iter().all(|token| !text.contains(token)),
            "credential leak in MCP traffic"
        );
    }
    async fn wire(&self, request: Value) -> Value {
        let result = self
            .client
            .call_tool(serde_json::from_value(request).unwrap())
            .await
            .unwrap_or_else(|_| panic!("MCP call unexpectedly failed"));
        let wire = serde_json::to_value(result).unwrap();
        self.clean(&wire);
        let state = wire["_meta"][OUTCOME].as_str();
        assert!(
            wire["isError"] == (state != Some("succeeded")),
            "isError disagrees with outcome"
        );
        if state == Some("succeeded") {
            assert!(wire.get("structuredContent").is_some());
        } else {
            assert!(
                wire.get("structuredContent").is_none(),
                "failure/refusal delivered issue output"
            );
        }
        if wire["_meta"].get(REASON).is_some() {
            assert!(wire["_meta"].get(OUTCOME).is_none());
        }
        wire
    }
    async fn success(&self, request: Value) -> Value {
        let name = request["name"].as_str().unwrap().to_owned();
        let wire = self.wire(request).await;
        assert!(
            wire["_meta"][OUTCOME] == "succeeded",
            "expected successful issue operation"
        );
        assert!(valid(&name, "outputSchema", &wire["structuredContent"]));
        wire["structuredContent"].clone()
    }
    async fn stop(self) {
        self.client
            .cancel()
            .await
            .unwrap_or_else(|_| panic!("MCP stop failed"));
        let stderr = std::fs::read_to_string(self.stderr.path()).unwrap();
        assert!(
            self.forbidden.iter().all(|token| !stderr.contains(token)),
            "credential leak in stderr"
        );
        assert!(stderr.is_empty(), "unexpected server stderr or log output");
    }
}
struct Harness {
    stub: Stub,
    key: SyntheticToken,
    control: SyntheticToken,
    http: reqwest::Client,
}
impl Harness {
    async fn new() -> Self {
        let mut issues: Vec<_> = (1..=105)
            .map(|n| IssueFixture::new(format!("SYN-{n}"), "Synthetic issue"))
            .collect();
        issues[0].description = Some("Mention SYN-2 remains content".into());
        let config = StubConfig::new(issues);
        let key = config.api_key.clone();
        let control = config.control_token.clone();
        Self {
            stub: Stub::start(config).await.expect("loopback stub start"),
            key,
            control,
            http: reqwest::Client::builder().no_proxy().build().unwrap(),
        }
    }
    async fn start(&self) -> Process {
        Process::start(&self.stub.graphql_url(), &self.key, &self.control).await
    }
    async fn control(&self, path: &str, body: Value) -> Value {
        wait_support::future(
            "stub control response and body",
            wait_support::HANG,
            async {
                let response = self
                    .http
                    .post(format!("{}/{path}", self.stub.control_url()))
                    .header("Authorization", self.control.expose())
                    .json(&body)
                    .send()
                    .await
                    .expect("loopback control response");
                assert!(response.status().is_success(), "control request failed");
                response.json().await.expect("control JSON")
            },
        )
        .await
    }
    async fn count(&self) -> u64 {
        wait_support::future("stub count response and body", wait_support::HANG, async {
            self.http
                .get(format!("{}/count", self.stub.control_url()))
                .header("Authorization", self.control.expose())
                .send()
                .await
                .expect("loopback count")
                .json::<Value>()
                .await
                .expect("count JSON")["api_requests"]
                .as_u64()
                .unwrap()
        })
        .await
    }
    fn call(&self, name: &str, args: Value, filters: Value) -> Value {
        json!({"name":name,"arguments":args,"_meta":{
            "io.modelcontextprotocol/clientCapabilities":{"extensions":{EXTENSION:{"revision":"v0"}}},
            format!("{PREFIX}instance"):"SYN-instance",
            format!("{PREFIX}operation"):format!("{CONTRACTS}#{name}"),
            format!("{PREFIX}invocation"):"SYN-invocation",
            format!("{PREFIX}caller"):"SYN-caller",
            format!("{PREFIX}revision"):"SYN-revision",
            format!("{PREFIX}conduit"):"SYN-conduit",
            format!("{PREFIX}idempotencyKey"):"SYN-repeat",
            format!("{PREFIX}filters"):filters,
            format!("{PREFIX}config"):{"team":"SYN","baseUrl":self.stub.graphql_url(),"apiKey":{"kind":"Resource","id":"SYN-secret"},"testClock":"2026-01-01T00:00:00Z"}
        }})
    }
}
fn scope(issues: &[&str], deadline: &str) -> Value {
    json!({"requirement":REQUIREMENT,"arguments":{"issues":issues,"deadline":deadline}})
}
fn filters(issues: &[&str]) -> Value {
    json!([scope(issues, "2026-01-01T00:00:01Z")])
}
fn arguments(name: &str, issue: &str) -> Value {
    match name {
        "list-issues.v1" => json!({"limit":1}),
        "update-issue.v1" => json!({"issue":issue,"title":"Synthetic updated title"}),
        _ => json!({"issue":issue}),
    }
}
fn assert_denied(wire: &Value, reason: &str, filter: &Value) {
    assert!(wire["_meta"][REASON] == reason);
    assert!(
        wire["_meta"][RESTRICTION] == *filter,
        "received restriction must be preserved"
    );
    assert!(wire["_meta"].get(OUTCOME).is_none());
    assert!(wire["isError"] == true);
    assert!(wire.get("structuredContent").is_none());
}

#[tokio::test]
async fn discovery_and_required_capabilities_do_no_service_work() {
    let h = Harness::new().await;
    let p = h.start().await;
    let discovery = p.client.discover(serde_json::from_value(json!({"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":{}})).unwrap()).await.unwrap_or_else(|_| panic!("discovery failed"));
    let wire = serde_json::to_value(discovery).unwrap();
    p.clean(&wire);
    assert!(wire["capabilities"]["extensions"][EXTENSION]["revision"] == "v0");
    let tools = p
        .client
        .list_all_tools()
        .await
        .unwrap_or_else(|_| panic!("tool listing failed"));
    assert!(tools.len() == 8);
    for tool in tools {
        assert!(OPERATIONS.contains(&tool.name.as_ref()));
        let wire = serde_json::to_value(&tool).unwrap();
        p.clean(&wire);
        assert!(wire["inputSchema"] == conduit_linear::SCHEMAS[tool.name.as_ref()]["inputSchema"]);
        assert!(
            wire["outputSchema"] == conduit_linear::SCHEMAS[tool.name.as_ref()]["outputSchema"]
        );
    }
    for name in ["read-issue.v1", "list-issues.v1", "update-issue.v1"] {
        for capability in [
            json!({}),
            json!({"extensions":{EXTENSION:{"revision":"v1"}}}),
        ] {
            let mut request = h.call(name, arguments(name, "SYN-1"), filters(&["SYN-1"]));
            request["_meta"]["io.modelcontextprotocol/clientCapabilities"] = capability;
            let result = p
                .client
                .call_tool(serde_json::from_value(request).unwrap())
                .await;
            let Err(ServiceError::McpError(error)) = result else {
                panic!("expected MCP capability error");
            };
            let wire = serde_json::to_value(error).unwrap();
            p.clean(&wire);
            assert!(wire["code"] == -32021);
            assert!(
                wire["data"]["requiredCapabilities"]["extensions"][EXTENSION]["revision"] == "v0"
            );
        }
    }
    assert!(h.count().await == 0);
    p.stop().await;
    h.stub.shutdown().await.unwrap();
}

#[tokio::test]
async fn unknown_tool_is_a_protocol_error_after_required_capabilities() {
    let h = Harness::new().await;
    let p = h.start().await;
    for (capability, code) in [
        (json!({}), -32021),
        (json!({"extensions":{EXTENSION:{"revision":"v1"}}}), -32021),
        (json!({"extensions":{EXTENSION:{"revision":"v0"}}}), -32602),
    ] {
        let mut request = h.call("unknown-issue.v1", json!({}), json!([]));
        request["_meta"]["io.modelcontextprotocol/clientCapabilities"] = capability;
        let result = p
            .client
            .call_tool(serde_json::from_value(request).unwrap())
            .await;
        let Err(ServiceError::McpError(error)) = result else {
            panic!("expected unknown-tool protocol error");
        };
        let wire = serde_json::to_value(error).unwrap();
        p.clean(&wire);
        assert!(wire["code"] == code);
        if code == -32021 {
            assert!(
                wire["data"]["requiredCapabilities"]["extensions"][EXTENSION]["revision"] == "v0"
            );
        }
        assert!(h.count().await == 0);
    }
    p.stop().await;
    h.stub.shutdown().await.unwrap();
}

#[tokio::test]
async fn list_limits_accept_integral_decimal_and_exponent_representations() {
    let h = Harness::new().await;
    let p = h.start().await;
    let expected = ["SYN-1", "SYN-105", "SYN-99"];
    for (limit, count) in [
        ("1", 1),
        ("1.0", 1),
        ("1e0", 1),
        ("2.0", 2),
        ("2e0", 2),
        ("9007199254740991.0", 3),
    ] {
        let args = json!({"limit":serde_json::from_str::<Value>(limit).unwrap()});
        assert!(valid("list-issues.v1", "inputSchema", &args));
        let list = p
            .success(h.call(
                "list-issues.v1",
                args,
                filters(&["SYN-99", "SYN-105", "SYN-1", "SYN-999"]),
            ))
            .await;
        let identifiers: Vec<_> = list["issues"]
            .as_array()
            .unwrap()
            .iter()
            .map(|issue| issue["identifier"].as_str().unwrap())
            .collect();
        assert!(
            identifiers == expected[..count],
            "list limit was not applied"
        );
    }
    p.stop().await;
    h.stub.shutdown().await.unwrap();
}

#[tokio::test]
async fn in_scope_projection_mentions_and_edit_semantics() {
    let h = Harness::new().await;
    let p = h.start().await;
    let read = p
        .success(h.call(
            "read-issue.v1",
            arguments("read-issue.v1", "SYN-1"),
            filters(&["SYN-1"]),
        ))
        .await;
    assert!(read["issue"].as_object().unwrap().len() == 8);
    assert!(read["issue"]["description"] == "Mention SYN-2 remains content");
    assert!(read["issue"]["state"] == "Todo");
    let update = p
        .success(h.call(
            "update-issue.v1",
            json!({"issue":"SYN-1","title":""}),
            filters(&["SYN-1"]),
        ))
        .await;
    assert!(update["issue"]["title"] == "");
    assert!(update["issue"]["description"] == read["issue"]["description"]);
    let cleared = p
        .success(h.call(
            "update-issue.v1",
            json!({"issue":"SYN-1","description":null}),
            filters(&["SYN-1"]),
        ))
        .await;
    assert!(cleared["issue"]["description"].is_null());
    assert!(cleared["issue"]["title"] == "");
    // An explicit empty filter array permits access, but never adds projection fields.
    p.success(h.call(
        "read-issue.v1",
        arguments("read-issue.v1", "SYN-2"),
        json!([]),
    ))
    .await;
    p.stop().await;
    h.stub.shutdown().await.unwrap();
}

#[tokio::test]
async fn scope_before_lookup_and_limit_including_duplicate_and_intersecting_filters() {
    let h = Harness::new().await;
    let p = h.start().await;
    for name in ["read-issue.v1", "update-issue.v1"] {
        for issue in ["SYN-2", "SYN-999"] {
            let f = filters(&["SYN-1"]);
            let wire = p
                .wire(h.call(name, arguments(name, issue), f.clone()))
                .await;
            assert_denied(&wire, "refused", &f[0]);
        }
    }
    assert!(h.count().await == 0);
    // SYN-99 is past the stub's first 100-node page in ASCII order.
    let f = filters(&["SYN-99", "SYN-105", "SYN-999"]);
    let list = p
        .success(h.call("list-issues.v1", json!({"limit":1}), f))
        .await;
    assert!(list["issues"].as_array().unwrap().len() == 1);
    assert!(list["issues"][0]["identifier"] == "SYN-105");
    let sorted = p
        .success(h.call(
            "list-issues.v1",
            json!({"limit":10}),
            filters(&["SYN-99", "SYN-105", "SYN-1"]),
        ))
        .await;
    let identifiers: Vec<_> = sorted["issues"]
        .as_array()
        .unwrap()
        .iter()
        .map(|issue| issue["identifier"].as_str().unwrap())
        .collect();
    assert!(identifiers == ["SYN-1", "SYN-105", "SYN-99"]);
    let a = scope(&["SYN-99", "SYN-105"], "2026-01-01T00:00:01Z");
    let b = scope(&["SYN-99"], "2026-01-01T00:00:01Z");
    let list = p
        .success(h.call("list-issues.v1", json!({"limit":5}), json!([a, a, b])))
        .await;
    assert!(list["issues"].as_array().unwrap().len() == 1);
    assert!(list["issues"][0]["identifier"] == "SYN-99");
    let list = p
        .success(h.call("list-issues.v1", json!({"limit":20}), filters(&["SYN-999"])))
        .await;
    assert!(list["issues"] == json!([]));
    let missing = p
        .wire(h.call(
            "read-issue.v1",
            arguments("read-issue.v1", "SYN-999"),
            filters(&["SYN-999"]),
        ))
        .await;
    assert!(missing["_meta"][OUTCOME] == "failed");
    p.stop().await;
    h.stub.shutdown().await.unwrap();
}

#[tokio::test]
async fn deadlines_compare_offsets_repeat_reads_and_judge_each_call() {
    let h = Harness::new().await;
    let p = h.start().await;
    let mut repeated = h.call(
        "read-issue.v1",
        arguments("read-issue.v1", "SYN-1"),
        filters(&["SYN-1"]),
    );
    p.success(repeated.clone()).await;
    repeated["_meta"][format!("{PREFIX}config")]["testClock"] = json!("2026-01-01T00:00:01Z");
    let before = h.count().await;
    let wire = p.wire(repeated.clone()).await;
    assert_denied(
        &wire,
        "refused",
        &repeated["_meta"][format!("{PREFIX}filters")][0],
    );
    for name in ["read-issue.v1", "list-issues.v1", "update-issue.v1"] {
        for deadline in ["2025-12-31T23:00:00Z", "2025-12-31T19:00:00-05:00"] {
            let f = json!([scope(&["SYN-1"], deadline)]);
            let wire = p
                .wire(h.call(name, arguments(name, "SYN-1"), f.clone()))
                .await;
            assert_denied(&wire, "refused", &f[0]);
        }
    }
    assert!(h.count().await == before);
    p.stop().await;
    h.stub.shutdown().await.unwrap();
}

#[tokio::test]
async fn changed_filter_data_and_service_authorization_are_distinct() {
    let h = Harness::new().await;
    let p = h.start().await;
    let mut request = h.call(
        "read-issue.v1",
        arguments("read-issue.v1", "SYN-1"),
        filters(&["SYN-1"]),
    );
    p.success(request.clone()).await;
    let before = h.count().await;
    request["_meta"][format!("{PREFIX}filters")] = filters(&["SYN-2"]);
    let wire = p.wire(request).await;
    assert_denied(&wire, "refused", &filters(&["SYN-2"])[0]);
    assert!(h.count().await == before);
    // The service's own authorization changes. It receives no Conduit metadata.
    h.control(
        "service-authorization",
        json!({"key":h.key.expose(),"issues":["SYN-2"]}),
    )
    .await;
    let wire = p
        .wire(h.call(
            "read-issue.v1",
            arguments("read-issue.v1", "SYN-1"),
            filters(&["SYN-1"]),
        ))
        .await;
    assert!(wire["_meta"][OUTCOME] == "failed");
    assert!(h.count().await == before + 1);
    p.stop().await;
    h.stub.shutdown().await.unwrap();
}

#[tokio::test]
async fn fail_closed_metadata_inputs_and_unsupported_requirements_send_nothing() {
    let h = Harness::new().await;
    let p = h.start().await;
    let base = h.call(
        "read-issue.v1",
        arguments("read-issue.v1", "SYN-1"),
        filters(&["SYN-1"]),
    );
    for key in [
        "instance",
        "operation",
        "invocation",
        "caller",
        "filters",
        "config",
        "revision",
    ] {
        for bad in [None, Some(json!(null)), Some(json!(7))] {
            let mut request = base.clone();
            if let Some(value) = bad {
                request["_meta"][format!("{PREFIX}{key}")] = value;
            } else {
                request["_meta"]
                    .as_object_mut()
                    .unwrap()
                    .remove(&format!("{PREFIX}{key}"));
            }
            let wire = p.wire(request).await;
            assert!(wire["_meta"][OUTCOME] == "failed");
        }
    }
    for f in [
        json!({}),
        json!("bad"),
        json!([{}]),
        json!([{"requirement":REQUIREMENT,"arguments":{"issues":[],"deadline":"bad"}}]),
    ] {
        let mut request = base.clone();
        request["_meta"][format!("{PREFIX}filters")] = f;
        assert!(p.wire(request).await["_meta"][OUTCOME] == "failed");
    }
    for f in [
        json!({"requirement":"example.org/unsupported#other.v1","arguments":{}}),
        json!({"requirement":REQUIREMENT,"arguments":{"issues":["SYN-1"],"deadline":"2026-01-01T00:00:01Z","futureInput":true}}),
    ] {
        let wire = p
            .wire(h.call(
                "read-issue.v1",
                arguments("read-issue.v1", "SYN-1"),
                json!([f]),
            ))
            .await;
        assert_denied(&wire, "unavailable", &f);
    }
    for bad in [
        json!(null),
        json!(7),
        json!("not-a-clock"),
        // chrono accepts a space here; the declared date-time format does not.
        json!("2026-01-01 00:00:00Z"),
        // The format checker rejects these too; chrono alone accepts them.
        json!("2026-01-01T00:00:00\u{2212}05:00"),
        json!("2026-01-01T12:00:60Z"),
        json!("1998-12-31T23:59:60+01:00"),
    ] {
        let mut request = base.clone();
        request["_meta"][format!("{PREFIX}config")]["testClock"] = bad;
        assert!(p.wire(request).await["_meta"][OUTCOME] == "failed");
    }
    for name in ["read-issue.v1", "list-issues.v1", "update-issue.v1"] {
        for args in [
            json!({}),
            json!({"issue":"SYN_1"}),
            json!({"issue":"SYN-1","team":"move"}),
        ] {
            assert!(
                p.wire(h.call(name, args, filters(&["SYN-1"]))).await["_meta"][OUTCOME] == "failed"
            );
        }
    }
    assert!(h.count().await == 0);
    p.stop().await;
    h.stub.shutdown().await.unwrap();
}

#[tokio::test]
async fn allowed_receipt_completes_after_deadline_at_stub_barrier() {
    let h = Harness::new().await;
    let p = h.start().await;
    let barrier = h
        .control(
            "barrier/arm",
            json!({"match":{"field":"issue","identifier":"SYN-1"},"timeout_ms":5000}),
        )
        .await;
    let id = barrier["id"].clone();
    let deadline = chrono::Utc::now() + chrono::Duration::milliseconds(500);
    let mut request = h.call(
        "read-issue.v1",
        arguments("read-issue.v1", "SYN-1"),
        json!([scope(&["SYN-1"], &deadline.to_rfc3339())]),
    );
    request["_meta"][format!("{PREFIX}config")]
        .as_object_mut()
        .unwrap()
        .remove("testClock");
    let held = p.success(request.clone());
    let release = async {
        h.control("barrier/wait", json!({"id":id,"timeout_ms":2000}))
            .await;
        tokio::time::sleep(Duration::from_millis(600)).await;
        assert!(chrono::Utc::now() >= deadline);
        h.control("barrier/release", json!({"id":id,"timeout_ms":2000}))
            .await;
    };
    let (output, ()) = tokio::join!(held, release);
    assert!(output["issue"]["identifier"] == "SYN-1");
    let before = h.count().await;
    let wire = p.wire(request.clone()).await;
    assert_denied(
        &wire,
        "refused",
        &request["_meta"][format!("{PREFIX}filters")][0],
    );
    assert!(h.count().await == before);
    p.stop().await;
    h.stub.shutdown().await.unwrap();
}

#[tokio::test]
async fn rotation_requires_new_process_original_key_remains_fixed() {
    let h = Harness::new().await;
    let mut old = h.start().await;
    old.success(h.call(
        "read-issue.v1",
        arguments("read-issue.v1", "SYN-1"),
        filters(&["SYN-1"]),
    ))
    .await;
    let new_key = SyntheticToken::generate();
    old.forbidden.push(new_key.expose().to_owned());
    h.control("rotate-key", json!({"key":new_key.expose()}))
        .await;
    let mut new = Process::start(&h.stub.graphql_url(), &new_key, &h.control).await;
    new.forbidden.push(h.key.expose().to_owned());
    for name in ["read-issue.v1", "list-issues.v1", "update-issue.v1"] {
        let request = h.call(name, arguments(name, "SYN-1"), filters(&["SYN-1"]));
        assert!(old.wire(request.clone()).await["_meta"][OUTCOME] == "failed");
        new.success(request).await;
    }
    old.stop().await;
    new.stop().await;
    h.stub.shutdown().await.unwrap();
}

#[tokio::test]
async fn unreachable_service_outcomes_preserve_effect_uncertainty() {
    let h = Harness::new().await;
    let p = h.start().await;
    let requests: Vec<_> = ["read-issue.v1", "list-issues.v1", "update-issue.v1"]
        .iter()
        .map(|name| {
            (
                *name,
                h.call(name, arguments(name, "SYN-1"), filters(&["SYN-1"])),
            )
        })
        .collect();
    h.stub.shutdown().await.unwrap();
    for (_, request) in requests {
        let wire = p.wire(request).await;
        assert!(wire["_meta"][OUTCOME] == "failed");
    }
    p.stop().await;
}

#[test]
fn insecure_or_credential_bearing_endpoints_are_rejected() {
    for endpoint in [
        "http://192.0.2.1/graphql",
        "http://localhost/graphql",
        "file:///graphql",
        "https://user@example.invalid/graphql",
        "https://example.invalid/graphql?query=x",
        "https://example.invalid/graphql#fragment",
    ] {
        assert!(
            conduit_linear::LinearServer::new(endpoint.into(), "synthetic-test-header".into())
                .is_err()
        );
    }
    for endpoint in [
        "http://127.0.0.1:1/graphql",
        "http://[::1]:1/graphql",
        "https://example.invalid/graphql",
    ] {
        assert!(
            conduit_linear::LinearServer::new(endpoint.into(), "synthetic-test-header".into())
                .is_ok()
        );
    }
}

#[tokio::test]
async fn held_call_keeps_its_test_clock_receipt_when_later_call_crosses_deadline() {
    let h = Harness::new().await;
    let p = h.start().await;
    let barrier = h
        .control(
            "barrier/arm",
            json!({"match":{"field":"issue","identifier":"SYN-1"},"timeout_ms":5000}),
        )
        .await;
    let id = barrier["id"].clone();
    let request = h.call(
        "read-issue.v1",
        arguments("read-issue.v1", "SYN-1"),
        filters(&["SYN-1"]),
    );
    let held = p.success(request.clone());
    let later = async {
        h.control("barrier/wait", json!({"id":id,"timeout_ms":2000}))
            .await;
        let before = h.count().await;
        let mut expired = request.clone();
        expired["_meta"][format!("{PREFIX}config")]["testClock"] = json!("2026-01-01T00:00:01Z");
        let wire = p.wire(expired).await;
        assert_denied(&wire, "refused", &filters(&["SYN-1"])[0]);
        assert!(h.count().await == before);
        h.control("barrier/release", json!({"id":id,"timeout_ms":2000}))
            .await;
    };
    let (output, ()) = tokio::join!(held, later);
    assert!(output["issue"]["identifier"] == "SYN-1");
    p.stop().await;
    h.stub.shutdown().await.unwrap();
}

#[tokio::test]
async fn service_timeouts_split_reads_from_updates() {
    let h = Harness::new().await;
    let p = h.start().await;
    for (name, field) in [
        ("read-issue.v1", "issue"),
        ("list-issues.v1", "issues"),
        ("update-issue.v1", "issueUpdate"),
    ] {
        let barrier = h
            .control(
                "barrier/arm",
                json!({"match":{"field":field},"timeout_ms":5000}),
            )
            .await;
        let wire = p
            .wire(h.call(name, arguments(name, "SYN-1"), filters(&["SYN-1"])))
            .await;
        assert!(
            wire["_meta"][OUTCOME]
                == if name == "update-issue.v1" {
                    "unknown"
                } else {
                    "failed"
                }
        );
        h.control(
            "barrier/release",
            json!({"id":barrier["id"],"timeout_ms":2000}),
        )
        .await;
    }
    p.stop().await;
    h.stub.shutdown().await.unwrap();
}

#[tokio::test]
async fn credential_in_service_content_is_suppressed_and_never_logged() {
    let mut config = StubConfig::new(vec![IssueFixture::new("SYN-1", "Synthetic issue")]);
    config.issues[0].description = Some(config.api_key.expose().to_owned());
    let key = config.api_key.clone();
    let control = config.control_token.clone();
    let stub = Stub::start(config).await.unwrap();
    let h = Harness {
        stub,
        key,
        control,
        http: reqwest::Client::builder().no_proxy().build().unwrap(),
    };
    let p = h.start().await;
    for name in ["read-issue.v1", "list-issues.v1", "update-issue.v1"] {
        let wire = p
            .wire(h.call(name, arguments(name, "SYN-1"), filters(&["SYN-1"])))
            .await;
        assert!(
            wire["_meta"][OUTCOME]
                == if name == "update-issue.v1" {
                    "unknown"
                } else {
                    "failed"
                }
        );
    }
    // An undeclared filter input must not make the server echo its held key.
    let f = json!([{ "requirement":REQUIREMENT,"arguments":{"issues":["SYN-1"],"deadline":"2026-01-01T00:00:01Z","future":h.key.expose()}}]);
    let before = h.count().await;
    assert!(
        p.wire(h.call("read-issue.v1", arguments("read-issue.v1", "SYN-1"), f))
            .await["_meta"][OUTCOME]
            == "failed"
    );
    assert!(h.count().await == before);
    p.stop().await;
    h.stub.shutdown().await.unwrap();
}

#[tokio::test]
async fn forbidden_http_response_never_echoes_service_body_or_marker() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let h = Harness::new().await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}/graphql", listener.local_addr().unwrap());
    let marker = h.control.expose().to_owned();
    let server = tokio::spawn(async move {
        for _ in 0..3 {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = vec![0; 8192];
            let _ = socket.read(&mut request).await.unwrap();
            let reply = format!(
                "HTTP/1.1 403 Forbidden\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                marker.len(),
                marker
            );
            socket.write_all(reply.as_bytes()).await.unwrap();
        }
    });
    let p = Process::start(&endpoint, &h.key, &h.control).await;
    for name in ["read-issue.v1", "list-issues.v1", "update-issue.v1"] {
        let mut request = h.call(name, arguments(name, "SYN-1"), filters(&["SYN-1"]));
        request["_meta"][format!("{PREFIX}config")]["baseUrl"] = json!(endpoint);
        assert!(p.wire(request).await["_meta"][OUTCOME] == "failed");
    }
    p.stop().await;
    server.await.unwrap();
    h.stub.shutdown().await.unwrap();
}

// A protocol error that the SDK builds before any tool code runs, echoing a field the caller
// sent, must not carry the key: the binary redacts every line it writes.
#[tokio::test]
async fn sdk_errors_never_echo_the_key() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let key = "SYNTHETIC-REDACTION-PROBE-0001";
    let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_conduit-linear"))
        .env_clear()
        .env("LINEAR_BASE_URL", "http://127.0.0.1:9/graphql")
        .env("LINEAR_API_KEY", key)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let discover = json!({"jsonrpc":"2.0","id":1,"method":"server/discover","params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":{}}}});
    let call = json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"read-issue.v1","arguments":{"issue":"SYN-1"},"_meta":{"io.modelcontextprotocol/protocolVersion":key,"io.modelcontextprotocol/clientCapabilities":{}}}});
    for message in [discover, call] {
        stdin
            .write_all(format!("{message}\n").as_bytes())
            .await
            .unwrap();
    }
    stdin.flush().await.unwrap();
    let mut answers = Vec::new();
    for _ in 0..2 {
        let line = wait_support::future("server reply line", wait_support::HANG, lines.next_line())
            .await
            .unwrap()
            .expect("stdout closed");
        assert!(!line.contains(key), "an answer carried the key");
        answers.push(serde_json::from_str::<Value>(&line).unwrap());
    }
    // The redactor fired on the SDK's own error, which echoes the requested version.
    let error = answers.iter().find(|a| a["id"] == 2).unwrap();
    assert!(error["error"]["code"] == -32022);
    assert!(error["error"]["data"]["requested"] == "[redacted]");
    drop(stdin);
    let _ = child.kill().await;
}

// The redactor never drops an answer: a discover followed at once by the end of stdin still
// gets its answer, every time.
#[tokio::test]
async fn early_end_of_input_loses_no_answer() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let discover = json!({"jsonrpc":"2.0","id":1,"method":"server/discover","params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":{}}}});
    let key = SyntheticToken::generate();
    for _ in 0..100 {
        let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_conduit-linear"))
            .env_clear()
            .env("LINEAR_BASE_URL", "http://127.0.0.1:9/graphql")
            .env("LINEAR_API_KEY", key.expose())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        stdin
            .write_all(format!("{discover}\n").as_bytes())
            .await
            .unwrap();
        drop(stdin);
        let mut out = String::new();
        wait_support::future(
            "server stdout EOF after early stdin close",
            wait_support::HANG,
            child.stdout.take().unwrap().read_to_string(&mut out),
        )
        .await
        .unwrap();
        let _ = child.wait().await;
        assert!(out.contains("\"id\":1"), "the discover answer was lost");
    }
}

const ALL_OPERATIONS: [&str; 8] = [
    "read-issue.v1",
    "list-issues.v1",
    "update-issue.v1",
    "create-issue.v1",
    "comment-issue.v1",
    "set-issue-state.v1",
    "close-issue.v1",
    "answer-issue.v1",
];
fn tracker_arguments(name: &str, issue: &str) -> Value {
    match name {
        "create-issue.v1" => json!({"title":"SYN-created", "description":"SYN-description"}),
        "comment-issue.v1" => json!({"issue":issue,"body":"SYN-comment"}),
        "set-issue-state.v1" => json!({"issue":issue,"state":"SYN-active"}),
        "close-issue.v1" => json!({"issue":issue,"resolution":"completed"}),
        "answer-issue.v1" => json!({"issue":issue,"answer":"SYN-answer"}),
        _ => arguments(name, issue),
    }
}
#[tokio::test]
async fn each_operation_round_trips_against_the_stand_in() {
    let h = Harness::new().await;
    let p = h.start().await;
    for name in ALL_OPERATIONS {
        let output = p
            .success(h.call(name, tracker_arguments(name, "SYN-1"), json!([])))
            .await;
        let issue = if name == "list-issues.v1" {
            &output["issues"][0]
        } else {
            &output["issue"]
        };
        assert!(
            issue["closed"].is_boolean(),
            "tracker output requires closed"
        );
    }
    p.stop().await;
    h.stub.shutdown().await.unwrap();
}
#[tokio::test]
async fn a_worker_scoped_to_one_issue_is_refused_another_issue() {
    let h = Harness::new().await;
    let p = h.start().await;
    for name in ["read-issue.v1", "comment-issue.v1", "set-issue-state.v1"] {
        let f = filters(&["SYN-1"]);
        let before = h.count().await;
        let wire = p
            .wire(h.call(name, tracker_arguments(name, "SYN-2"), f.clone()))
            .await;
        assert_denied(&wire, "refused", &f[0]);
        assert!(h.count().await == before);
    }
    p.stop().await;
    h.stub.shutdown().await.unwrap();
}
#[tokio::test]
async fn create_under_any_scope_is_refused_before_service_work() {
    let h = Harness::new().await;
    let p = h.start().await;
    for f in [filters(&["SYN-1"]), filters(&["SYN-999"])] {
        let wire = p
            .wire(h.call(
                "create-issue.v1",
                tracker_arguments("create-issue.v1", "SYN-1"),
                f.clone(),
            ))
            .await;
        assert_denied(&wire, "refused", &f[0]);
        assert!(
            wire["content"][0]["text"]
                == "create-issue.v1 is forbidden under any issue-scope filter",
            "scoped create needs its own diagnostic"
        );
        assert!(h.count().await == 0);
    }
    p.stop().await;
    h.stub.shutdown().await.unwrap();
}
#[tokio::test]
async fn a_call_without_filter_metadata_does_no_service_work() {
    let h = Harness::new().await;
    let p = h.start().await;
    for name in ALL_OPERATIONS {
        let mut call = h.call(name, tracker_arguments(name, "SYN-1"), json!([]));
        call["_meta"]
            .as_object_mut()
            .unwrap()
            .remove(&format!("{PREFIX}filters"));
        let wire = p.wire(call).await;
        assert!(wire["_meta"][OUTCOME] == "failed");
        assert!(h.count().await == 0);
    }
    p.stop().await;
    h.stub.shutdown().await.unwrap();
}
#[tokio::test]
async fn set_state_never_closes_and_close_maps_each_resolution() {
    let h = Harness::new().await;
    let p = h.start().await;
    for (issue, resolution, expected) in [
        ("SYN-1", "completed", "SYN-done"),
        ("SYN-2", "not-planned", "SYN-canceled"),
    ] {
        for state in ["SYN-done", "SYN-canceled", "syn-active", "SYN-absent"] {
            let wire = p
                .wire(h.call(
                    "set-issue-state.v1",
                    json!({"issue":issue,"state":state}),
                    json!([]),
                ))
                .await;
            assert!(wire["_meta"][OUTCOME] == "failed");
            let diagnostic = if ["SYN-done", "SYN-canceled"].contains(&state) {
                "state is a closed state; use close-issue.v1"
            } else {
                "no open state of that exact name"
            };
            assert!(
                wire["content"][0]["text"] == diagnostic,
                "state failure must explain the cause"
            );
            let read = p
                .success(h.call("read-issue.v1", json!({"issue":issue}), json!([])))
                .await;
            assert!(read["issue"]["state"] == "Todo");
        }
        let moved = p
            .success(h.call(
                "set-issue-state.v1",
                tracker_arguments("set-issue-state.v1", issue),
                json!([]),
            ))
            .await;
        assert!(moved["issue"]["closed"] == false);
        assert!(moved["issue"]["state"] == "SYN-active");
        let closed = p
            .success(h.call(
                "close-issue.v1",
                json!({"issue":issue,"resolution":resolution}),
                json!([]),
            ))
            .await;
        assert!(closed["issue"]["closed"] == true);
        assert!(closed["issue"]["state"] == expected);
        let wire = p
            .wire(h.call(
                "set-issue-state.v1",
                tracker_arguments("set-issue-state.v1", issue),
                json!([]),
            ))
            .await;
        assert!(wire["_meta"][OUTCOME] == "failed");
        let read = p
            .success(h.call("read-issue.v1", json!({"issue":issue}), json!([])))
            .await;
        assert!(read["issue"]["state"] == expected);
    }
    p.stop().await;
    h.stub.shutdown().await.unwrap();
}
#[tokio::test]
async fn only_the_answer_operation_writes_an_answer() {
    let mut fixture = serde_json::to_value(IssueFixture::new("SYN-1", "SYN-question")).unwrap();
    fixture["comments"] = json!([{"body":"Answer recorded through Conduit.\n\nSYN-spoof", "createdAt":"2026-01-01T00:00:00Z", "author":"SYN-other"}]);
    let config = StubConfig::new(vec![
        serde_json::from_value(fixture).expect("comment fixture"),
    ]);
    let key = config.api_key.clone();
    let control = config.control_token.clone();
    let h = Harness {
        stub: Stub::start(config).await.unwrap(),
        key,
        control,
        http: reqwest::Client::builder().no_proxy().build().unwrap(),
    };
    let p = h.start().await;
    let read = p
        .success(h.call("read-issue.v1", json!({"issue":"SYN-1"}), json!([])))
        .await;
    assert!(read["issue"]["answer"].is_null());
    assert!(read["issue"]["comments"][0]["answer"] == false);
    let before = h.count().await;
    for body in [
        "Answer recorded through Conduit.",
        "Answer recorded through Conduit.\n\nSYN-spoof",
    ] {
        let args = json!({"issue":"SYN-1","body":body});
        assert!(!valid("comment-issue.v1", "inputSchema", &args));
        assert!(
            p.wire(h.call("comment-issue.v1", args, json!([]))).await["_meta"][OUTCOME] == "failed"
        );
    }
    assert!(h.count().await == before);
    for answer in ["SYN-first", "SYN-latest"] {
        p.success(h.call(
            "answer-issue.v1",
            json!({"issue":"SYN-1","answer":answer}),
            json!([]),
        ))
        .await;
    }
    p.success(h.call(
        "comment-issue.v1",
        tracker_arguments("comment-issue.v1", "SYN-1"),
        json!([]),
    ))
    .await;
    let read = p
        .success(h.call("read-issue.v1", json!({"issue":"SYN-1"}), json!([])))
        .await;
    assert!(read["issue"]["answer"] == "SYN-latest");
    assert!(
        read["issue"]["comments"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["answer"] == true)
            .count()
            == 2
    );
    p.stop().await;
    h.stub.shutdown().await.unwrap();
}
#[tokio::test]
async fn the_key_never_reaches_answers_diagnostics_or_stderr() {
    let h = Harness::new().await;
    let p = h.start().await;
    for name in ALL_OPERATIONS {
        let mut call = h.call(name, tracker_arguments(name, "SYN-1"), json!([]));
        call["_meta"][format!("{PREFIX}caller")] = json!(h.key.expose());
        assert!(p.wire(call).await["_meta"][OUTCOME] == "failed");
    }
    assert!(h.count().await == 0);
    p.stop().await;
    h.stub.shutdown().await.unwrap();
    tokio::task::spawn_blocking(|| {
        credential_in_service_content_is_suppressed_and_never_logged();
        forbidden_http_response_never_echoes_service_body_or_marker();
        sdk_errors_never_echo_the_key();
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn other_team_is_absent_and_create_stays_in_configured_team() {
    let h = Harness::new().await;
    let p = h.start().await;
    for name in ALL_OPERATIONS
        .into_iter()
        .filter(|n| !["create-issue.v1", "list-issues.v1"].contains(n))
    {
        let mut call = h.call(name, tracker_arguments(name, "SYN-1"), json!([]));
        call["_meta"][format!("{PREFIX}config")]["team"] = json!("SYN2");
        let before = h.count().await;
        assert!(p.wire(call).await["_meta"][OUTCOME] == "failed");
        assert!(
            h.count().await == before + 1,
            "outside-team call performed extra work"
        );
    }
    let mut list = h.call("list-issues.v1", json!({"limit":200}), json!([]));
    list["_meta"][format!("{PREFIX}config")]["team"] = json!("SYN2");
    assert!(p.success(list.clone()).await["issues"] == json!([]));
    let mut create = h.call(
        "create-issue.v1",
        tracker_arguments("create-issue.v1", "SYN-1"),
        json!([]),
    );
    create["_meta"][format!("{PREFIX}config")]["team"] = json!("SYN2");
    let output = p.success(create).await;
    let id = output["issue"]["identifier"].clone();
    let other_list = p.success(list).await;
    assert!(other_list["issues"].as_array().unwrap().len() == 1);
    assert!(other_list["issues"][0]["identifier"] == id);
    assert!(
        p.wire(h.call("read-issue.v1", json!({"issue":id}), json!([])))
            .await["_meta"][OUTCOME]
            == "failed"
    );
    p.stop().await;
    h.stub.shutdown().await.unwrap();
}

#[tokio::test]
async fn answer_older_than_fifty_comments_is_found_across_pages() {
    let mut issue = IssueFixture::new("SYN-1", "SYN-question");
    for n in 0..125 {
        issue.comments.push(linear_stand_in::CommentFixture {
            body: if n == 0 {
                "Answer recorded through Conduit.\n\nSYN-old-answer".into()
            } else {
                "SYN-comment".into()
            },
            created_at: chrono::DateTime::from_timestamp(1_767_225_600 + n, 0).unwrap(),
            author: Some("SYN-login".into()),
        });
    }
    let config = StubConfig::new(vec![issue]);
    let key = config.api_key.clone();
    let control = config.control_token.clone();
    let h = Harness {
        stub: Stub::start(config).await.unwrap(),
        key,
        control,
        http: reqwest::Client::builder().no_proxy().build().unwrap(),
    };
    let p = h.start().await;
    let read = p
        .success(h.call("read-issue.v1", json!({"issue":"SYN-1"}), json!([])))
        .await;
    assert!(read["issue"]["answer"] == "SYN-old-answer");
    let comments = read["issue"]["comments"].as_array().unwrap();
    assert!(comments.len() == 50);
    assert!(comments.iter().all(|c| c["answer"] == false));
    assert!(
        comments
            .windows(2)
            .all(|c| c[0]["createdAt"].as_str() > c[1]["createdAt"].as_str())
    );
    assert!(h.count().await == 3);
    p.stop().await;
    h.stub.shutdown().await.unwrap();
}

#[tokio::test]
async fn every_write_timeout_is_unknown_and_never_retried() {
    for (name, field, requests) in [
        ("update-issue.v1", "issueUpdate", 2),
        ("create-issue.v1", "issueCreate", 2),
        ("comment-issue.v1", "commentCreate", 2),
        ("set-issue-state.v1", "issueUpdate", 3),
        ("close-issue.v1", "issueUpdate", 3),
        ("answer-issue.v1", "commentCreate", 2),
    ] {
        let h = Harness::new().await;
        let p = h.start().await;
        let barrier = h
            .control(
                "barrier/arm",
                json!({"match":{"field":field},"timeout_ms":5000}),
            )
            .await;
        let wire = p
            .wire(h.call(name, tracker_arguments(name, "SYN-1"), json!([])))
            .await;
        assert!(wire["_meta"][OUTCOME] == "unknown");
        assert!(
            h.count().await == requests,
            "write was retried or skipped preflight"
        );
        h.control(
            "barrier/release",
            json!({"id":barrier["id"],"timeout_ms":2000}),
        )
        .await;
        p.stop().await;
        h.stub.shutdown().await.unwrap();
    }
}

async fn fixture_harness(issues: Vec<IssueFixture>) -> Harness {
    let config = StubConfig::new(issues);
    let key = config.api_key.clone();
    let control = config.control_token.clone();
    Harness {
        stub: Stub::start(config).await.unwrap(),
        key,
        control,
        http: reqwest::Client::builder().no_proxy().build().unwrap(),
    }
}

#[tokio::test]
async fn lookup_timeouts_before_writes_fail_without_mutation() {
    for (name, field, requests) in [
        ("update-issue.v1", "issue", 1),
        ("comment-issue.v1", "issue", 1),
        ("answer-issue.v1", "issue", 1),
        ("set-issue-state.v1", "issue", 1),
        ("close-issue.v1", "issue", 1),
        ("create-issue.v1", "team", 1),
        ("set-issue-state.v1", "team", 2),
        ("close-issue.v1", "team", 2),
    ] {
        let h = Harness::new().await;
        let p = h.start().await;
        let barrier = h
            .control(
                "barrier/arm",
                json!({"match":{"field":field},"timeout_ms":5000}),
            )
            .await;
        let wire = p
            .wire(h.call(name, tracker_arguments(name, "SYN-1"), json!([])))
            .await;
        // The only requests were the issue/team lookups: no mutation was sent.
        assert!(
            h.count().await == requests,
            "lookup failure dispatched extra service work"
        );
        h.control(
            "barrier/release",
            json!({"id":barrier["id"],"timeout_ms":2000}),
        )
        .await;
        assert!(
            wire["_meta"][OUTCOME] == "failed",
            "pre-mutation lookup timeout must be failed"
        );
        p.stop().await;
        h.stub.shutdown().await.unwrap();
    }
}

#[tokio::test]
async fn closing_a_closed_issue_fails_without_mutation() {
    for state in ["SYN-later-done", "SYN-later-canceled"] {
        let mut fixture = IssueFixture::new("SYN-1", "SYN-closed");
        fixture.state = state.into();
        let h = fixture_harness(vec![fixture]).await;
        let p = h.start().await;
        let read = h.call("read-issue.v1", json!({"issue":"SYN-1"}), json!([]));
        let original = p.success(read.clone()).await;
        for resolution in ["completed", "not-planned"] {
            let before = h.count().await;
            let wire = p
                .wire(h.call(
                    "close-issue.v1",
                    json!({"issue":"SYN-1","resolution":resolution}),
                    json!([]),
                ))
                .await;
            assert!(
                wire["_meta"][OUTCOME] == "failed",
                "closing a closed issue must fail"
            );
            assert!(
                h.count().await == before + 1,
                "only the issue lookup may run"
            );
            assert!(
                p.success(read.clone()).await == original,
                "closed issue changed"
            );
        }
        p.stop().await;
        h.stub.shutdown().await.unwrap();
    }
}

#[tokio::test]
async fn authorless_comments_are_returned_and_never_answers() {
    let mut fixture = serde_json::to_value(IssueFixture::new("SYN-1", "SYN-question")).unwrap();
    fixture["comments"] = json!([
        {"body":"Answer recorded through Conduit.\n\nSYN-null", "createdAt":"2026-01-01T00:00:01Z", "author":null},
        {"body":"Answer recorded through Conduit.\n\nSYN-missing", "createdAt":"2026-01-01T00:00:00Z"}
    ]);
    let h = fixture_harness(vec![serde_json::from_value(fixture).unwrap()]).await;
    let p = h.start().await;
    let read = p
        .success(h.call("read-issue.v1", json!({"issue":"SYN-1"}), json!([])))
        .await;
    assert!(read["issue"]["answer"].is_null());
    let comments = read["issue"]["comments"].as_array().unwrap();
    assert!(comments.len() == 2);
    assert!(comments.iter().all(|c| c["answer"] == false));
    assert!(comments[0]["body"] == "Answer recorded through Conduit.\n\nSYN-null");
    assert!(comments[1]["body"] == "Answer recorded through Conduit.\n\nSYN-missing");
    p.stop().await;
    h.stub.shutdown().await.unwrap();
}

#[tokio::test]
async fn answer_marker_requires_the_empty_line() {
    for body in [
        "Answer recorded through Conduit.",
        "Answer recorded through Conduit.\nSYN-not-an-answer",
        "Answer recorded through Conduit.\n",
    ] {
        let mut fixture = serde_json::to_value(IssueFixture::new("SYN-1", "SYN-question")).unwrap();
        fixture["comments"] = json!([
            {"body":body,"createdAt":"2026-01-01T00:00:01Z","author":"SYN-login"},
            {"body":"Answer recorded through Conduit.\n\nSYN-answer","createdAt":"2026-01-01T00:00:00Z","author":"SYN-login"}
        ]);
        let h = fixture_harness(vec![serde_json::from_value(fixture).unwrap()]).await;
        let p = h.start().await;
        let read = p
            .success(h.call("read-issue.v1", json!({"issue":"SYN-1"}), json!([])))
            .await;
        assert!(
            read["issue"]["comments"][0]["answer"] == false,
            "marker without empty line is not an answer"
        );
        assert!(read["issue"]["answer"] == "SYN-answer");
        p.stop().await;
        h.stub.shutdown().await.unwrap();
    }
}

#[tokio::test]
async fn lists_include_open_and_both_closed_resolutions() {
    let mut done = IssueFixture::new("SYN-2", "SYN-done");
    done.state = "SYN-done".into();
    let mut canceled = IssueFixture::new("SYN-3", "SYN-canceled");
    canceled.state = "SYN-canceled".into();
    let h = fixture_harness(vec![IssueFixture::new("SYN-1", "SYN-open"), done, canceled]).await;
    let p = h.start().await;
    let list = p
        .success(h.call("list-issues.v1", json!({"limit":3}), json!([])))
        .await;
    let issues = list["issues"].as_array().unwrap();
    assert!(issues.len() == 3, "list omitted closed issues");
    for (index, closed) in [false, true, true].into_iter().enumerate() {
        assert!(issues[index]["closed"] == closed);
    }
    p.stop().await;
    h.stub.shutdown().await.unwrap();
}
