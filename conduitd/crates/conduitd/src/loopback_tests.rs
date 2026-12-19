use super::*;
use crate::server::{self, ServingExecutor};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use tokio_util::sync::CancellationToken;

#[test]
fn obsolete_listener_files_are_kept_without_reading() {
    let temp = temporary();
    drop(established(temp.path()));
    for name in ["controller-https-url.json", "controller-https-roots.pem"] {
        let file = temp.path().join(name);
        fs::write(&file, b"unused").unwrap();
        let fixed = Config::for_store(temp.path()).unwrap();
        drop(Shell::open(temp.path(), context(), fixed).unwrap());
        assert_eq!(fs::read(file).unwrap(), b"unused");
    }
}

fn claims(token: &str) -> Value {
    serde_json::from_slice(
        &URL_SAFE_NO_PAD
            .decode(token.split('.').nth(1).unwrap())
            .unwrap(),
    )
    .unwrap()
}

fn run_token(identity: &RunIdentity) -> String {
    fs::read_to_string(identity.directory.join("token")).unwrap()
}

#[test]
fn provider_audience_is_the_controller_and_helpers_stay_local() {
    let temp = temporary();
    let shell = established(temp.path());
    let id = actor(&shell, "agent-a");
    let desc = descriptor(&shell, &id);
    let own = shell.materialize_identity(&desc).unwrap();
    let state_before = crate::store_checks::mark(temp.path());
    let helper = temp.path().join("client-tokens").join(&id);
    assert_eq!(
        claims(&fs::read_to_string(&helper).unwrap())["aud"],
        json!([shell.config.controller_url])
    );
    let own_root = fs::read_to_string(own.directory.join("ca.crt")).unwrap();
    assert_eq!(
        own.environment
            .values()
            .filter(|v| *v == &shell.config.controller_url)
            .count(),
        1
    );
    assert_eq!(
        claims(&run_token(&own))["aud"],
        json!([shell.config.controller_url])
    );
    let provider = shell.materialize_provider_identity(&desc).unwrap().unwrap();
    assert!(provider.environment.values().all(|v| !v.contains("://")));
    assert_eq!(
        claims(&run_token(&provider))["aud"],
        json!([format!(
            "spiffe://{}/conduit/controller",
            shell.authority.trust_domain()
        )])
    );
    assert!(matches!(
        shell.verify_token(Some(&run_token(&provider))).unwrap(),
        conduit_controller::access::Identity::Unreadable
    ));
    assert_eq!(
        fs::read_to_string(provider.directory.join("ca.crt")).unwrap(),
        own_root
    );
    assert_eq!(
        claims(&fs::read_to_string(helper).unwrap())["aud"],
        json!([shell.config.controller_url])
    );
    assert!(crate::store_checks::unchanged(temp.path(), &state_before));
    let root = actor(&shell, "root");
    shell.issue_client_token(&root).unwrap();
    assert_eq!(
        claims(&fs::read_to_string(temp.path().join("client-tokens").join(&root)).unwrap())["aud"],
        json!([shell.config.controller_url])
    );
    assert!(
        shell
            .materialize_provider_identity(&descriptor(&shell, &root))
            .err()
            .unwrap()
            .contains("root cannot receive")
    );
}

struct Listener {
    _temp: tempfile::TempDir,
    shell: Arc<Shell>,
    stop: CancellationToken,
    task: tokio::task::JoinHandle<Result<()>>,
    first: String,
}
impl Listener {
    async fn start() -> Self {
        install_crypto_provider();
        let temp = temporary();
        drop(established(temp.path()));
        let first = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let controller_url = format!("http://{}/mcp", first.local_addr().unwrap());
        store::atomic_write(
            temp.path(),
            "controller-url.json",
            &serde_json::to_vec(&controller_url).unwrap(),
        )
        .unwrap();
        let shell = Arc::new(
            Shell::open(
                temp.path(),
                context(),
                Config {
                    controller_url: controller_url.clone(),
                    ..Config::default()
                },
            )
            .unwrap(),
        );
        drop(first);
        let stop = CancellationToken::new();
        let task = tokio::spawn(server::serve(
            shell.clone(),
            Arc::new(ServingExecutor::new(Arc::new(MissingExecutor))),
            stop.clone(),
        ));
        {
            let url = &controller_url;
            wait_support::future(
                "loopback fixture listener to bind",
                wait_support::HANG,
                async {
                    loop {
                        if reqwest::get(url).await.is_ok() {
                            break;
                        }
                        assert!(!task.is_finished(), "serve exited before binding");
                        tokio::time::sleep(Duration::from_millis(10)).await;
                    }
                },
            )
            .await;
        }
        Self {
            _temp: temp,
            shell,
            stop,
            task,
            first: controller_url,
        }
    }
    async fn finish(self) {
        self.stop.cancel();
        wait_support::future(
            "loopback fixture server task to finish",
            wait_support::HANG,
            self.task,
        )
        .await
        .unwrap()
        .unwrap();
    }
    fn request(&self, token: Option<&str>, body: &Value) -> reqwest::RequestBuilder {
        let url = &self.first;
        let mut request = reqwest::Client::new()
            .post(url)
            .header("accept", "application/json, text/event-stream")
            .header("mcp-protocol-version", "2025-06-18")
            .json(body);
        if let Some(token) = token {
            request = request.bearer_auth(token);
        }
        request
    }
    async fn initialize(&self, token: &str) -> String {
        let response = self.request(Some(token), &json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"https-test","version":"1"}}})).send().await.unwrap();
        assert_eq!(response.status(), 200);
        let session = response.headers()["mcp-session-id"]
            .to_str()
            .unwrap()
            .to_owned();
        let _ = response.text().await.unwrap();
        let response = self
            .request(
                Some(token),
                &json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
            )
            .header("mcp-session-id", &session)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 202);
        session
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn loopback_malformed_fallback_calls_require_credentials() {
    let test = Listener::start().await;
    let malformed = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{}});
    {
        let base = &test.first;
        for path in ["/", "/.well-known/oauth-protected-resource/mcp"] {
            let url = format!("{}{path}", base.strip_suffix("/mcp").unwrap());
            for token in [None, Some("invalid-token")] {
                let before = test.shell.state().unwrap().records.len();
                let mut request = reqwest::Client::new()
                    .post(&url)
                    .header("accept", "application/json, text/event-stream")
                    .json(&malformed);
                if let Some(token) = token {
                    request = request.bearer_auth(token);
                }
                let response = request.send().await.unwrap();
                assert_eq!(response.status(), 401, "{path}");
                assert_eq!(
                    response.headers()["www-authenticate"],
                    "Bearer error=\"invalid_token\""
                );
                assert_eq!(test.shell.state().unwrap().records.len(), before);
            }
        }
    }
    test.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn loopback_authenticated_fallback_records_one_invalid_request() {
    let test = Listener::start().await;
    let id = actor(&test.shell, "agent-a");
    let desc = descriptor(&test.shell, &id);
    let own = run_token(&test.shell.materialize_identity(&desc).unwrap());
    let call = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"project.file.read.v1","arguments":{"path":"hello.txt"}}});
    let malformed = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{}});
    {
        let token = &own;
        let base = &test.first;
        for path in ["/", "/.well-known/oauth-protected-resource/mcp"] {
            let url = format!("{}{path}", base.strip_suffix("/mcp").unwrap());
            for body in [None, Some(&call), Some(&malformed)] {
                let before = test.shell.state().unwrap().records.len();
                let client = reqwest::Client::new();
                let request = if let Some(body) = body {
                    client.post(&url).json(body)
                } else {
                    client.get(&url)
                };
                let request = request.bearer_auth(token);
                let response = request.send().await.unwrap();
                assert_eq!(response.status(), 404, "{path}");
                let state = test.shell.state().unwrap();
                for kind in ["access-decision", "request-ended"] {
                    let records: Vec<_> = state.records[before..]
                        .iter()
                        .filter(|r| r["type"] == kind)
                        .collect();
                    assert_eq!(records.len(), 1);
                    // IFC-036/OPS-023: a transport rejection precedes tool access.
                    assert_eq!(records[0]["data"]["reason"], "invalid");
                    assert_eq!(records[0]["data"]["caller"], id);
                }
            }
        }
    }
    test.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn loopback_malformed_mcp_calls_keep_protocol_errors_without_records() {
    let test = Listener::start().await;
    let desc = descriptor(&test.shell, &actor(&test.shell, "agent-a"));
    let token = run_token(&test.shell.materialize_identity(&desc).unwrap());
    let session = test.initialize(&token).await;
    let malformed = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{}});
    for token in [None, Some("invalid-token")] {
        let before = test.shell.state().unwrap().records.len();
        let response = test
            .request(token, &malformed)
            .header("mcp-session-id", &session)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        let text = response.text().await.unwrap();
        let data = text
            .lines()
            .filter_map(|line| line.strip_prefix("data:"))
            .find(|data| data.trim_start().starts_with('{'))
            .unwrap_or(&text);
        let error: Value = serde_json::from_str(data).unwrap();
        assert_eq!(error["error"]["code"], -32601);
        assert!(error["error"].get("data").is_none());
        assert_eq!(test.shell.state().unwrap().records.len(), before);
    }
    test.finish().await;
}
