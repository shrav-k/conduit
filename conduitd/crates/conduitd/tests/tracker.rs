//! Tracker roles through the controller, with a fresh loopback stand-in and store.
mod conduitd_support;
#[path = "conduitd_support/launch.rs"]
mod launch;
mod wait_support;

use axum::{
    Router,
    body::{Body, to_bytes},
    extract::Request,
    http::{StatusCode, header},
    response::Response,
    routing::any,
};
use chrono::{DateTime, Utc};
use conduitd::{Config, Shell, boundary};
use futures_util::StreamExt;
use rmcp::{
    ClientHandler, RoleClient, ServiceExt,
    model::{ClientConfig, ProtocolVersion},
    service::{NotificationContext, RunningService},
    transport::{
        StreamableHttpClientTransport, streamable_http_client::StreamableHttpClientTransportConfig,
    },
};
use serde_json::{Value, json};
use std::{
    fs::{self, OpenOptions},
    io::Write,
    net::TcpListener,
    ops::Deref,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process::{Output, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, BufReader},
    process::{Child, Command},
    time::sleep,
};

const API: &str = "github.com/shrav-k/conduit/v0";
const CORE: &str = "github.com/shrav-k/conduit/core";
const FILE: &str = "example.org/conduit/secrets-file";
const RULES: &str = "example.org/conduit/tracker";
const LINEAR: &str = "example.org/conduit/linear";
const META: &str = "io.github.shrav-k.conduit/";

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()
        .unwrap()
}

// Use the same USTAR members, modes and deterministic gzip header as the
// package builders. Linear pins the digest of the contracts-only archive.
fn archive(directory: &Path, name: &str, program: Option<(&str, &str)>) -> (PathBuf, String) {
    let root = repo().join("packages").join(name);
    let gzip = flate2::GzBuilder::new()
        .mtime(0)
        .operating_system(255)
        .write(Vec::new(), flate2::Compression::default());
    let mut tar = tar::Builder::new(gzip);
    let mut append = |member: &str, path: &Path, mode| {
        let bytes = fs::read(path).unwrap();
        let mut header = tar::Header::new_ustar();
        header.set_size(bytes.len() as u64);
        header.set_mode(mode);
        header.set_uid(0);
        header.set_gid(0);
        header.set_mtime(0);
        header.set_cksum();
        tar.append_data(&mut header, member, bytes.as_slice())
            .unwrap();
    };
    if let Some((binary, path)) = program {
        append(&format!("bin/{binary}"), Path::new(path), 0o755);
    }
    for document in ["conduit.yaml", "contracts.yaml", "README.md"] {
        append(document, &root.join(document), 0o644);
    }
    let bytes = tar.into_inner().unwrap().finish().unwrap();
    let path = directory.join(format!("{name}.tar.gz"));
    fs::write(&path, &bytes).unwrap();
    (path, conduit_controller::packages::bytes_digest(&bytes))
}

#[derive(Default)]
struct Audit {
    markers: Mutex<Vec<String>>,
    inbound_leak: AtomicBool,
}
impl Audit {
    fn add(&self, marker: String) {
        assert!(!marker.is_empty());
        let escaped = serde_json::to_string(&marker).unwrap();
        let escaped = &escaped[1..escaped.len() - 1];
        let mut markers = self.markers.lock().unwrap();
        if escaped != marker {
            markers.push(escaped.to_owned());
        }
        markers.push(marker);
    }
    fn bytes(&self, bytes: &[u8], source: &str) {
        assert!(!self.contains_marker(bytes), "synthetic marker in {source}");
    }
    fn contains_marker(&self, bytes: &[u8]) -> bool {
        contains_marker(bytes, &self.markers.lock().unwrap())
    }
    fn inbound(&self, payload: &[u8]) {
        let forbidden = |bytes: &[u8]| self.contains_marker(bytes);
        let decoded = serde_json::from_slice::<Value>(payload).ok();
        if forbidden(payload)
            || decoded.is_some_and(|value| forbidden(value.to_string().as_bytes()))
        {
            // A panic in a transport task alone would not fail its scenario.
            self.inbound_leak.store(true, Ordering::SeqCst);
        }
    }
    fn value(&self, value: &impl serde::Serialize, source: &str) {
        self.bytes(&serde_json::to_vec(value).unwrap(), source);
    }
    fn scan(&self, directory: &Path) {
        for entry in fs::read_dir(directory).unwrap() {
            let entry = entry.unwrap();
            let kind = entry.file_type().unwrap();
            if kind.is_dir() {
                self.scan(&entry.path());
            } else if kind.is_file() {
                self.bytes(&fs::read(entry.path()).unwrap(), "store file");
            } else if kind.is_symlink() {
                self.bytes(
                    fs::read_link(entry.path())
                        .unwrap()
                        .as_os_str()
                        .as_encoded_bytes(),
                    "store symlink",
                );
            }
        }
    }
}

fn contains_marker(bytes: &[u8], markers: &[String]) -> bool {
    markers
        .iter()
        .any(|marker| memchr::memmem::find(bytes, marker.as_bytes()).is_some())
}

#[derive(Default)]
struct SseAudit {
    line: Vec<u8>,
    data: Vec<u8>,
    after_cr: bool,
}

impl SseAudit {
    fn receive(&mut self, chunk: &[u8], audit: &Audit) {
        for &byte in chunk {
            if std::mem::replace(&mut self.after_cr, byte == b'\r') && byte == b'\n' {
                continue;
            }
            if !matches!(byte, b'\r' | b'\n') {
                self.line.push(byte);
                continue;
            }
            let line = self
                .line
                .strip_prefix(b"\xef\xbb\xbf")
                .unwrap_or(&self.line);
            if line.is_empty() {
                audit.inbound(&self.data);
                self.data.clear();
            } else if line == b"data" {
                self.data.push(b'\n');
            } else if let Some(data) = line.strip_prefix(b"data:") {
                self.data
                    .extend_from_slice(data.strip_prefix(b" ").unwrap_or(data));
                self.data.push(b'\n');
            }
            self.line.clear();
        }
    }
}

// Let rmcp handle the protocol while the test has access to the raw response
// bodies, including any notification fields the typed transport discards.
struct AgentProxy(tokio::task::JoinHandle<()>);

impl Drop for AgentProxy {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl AgentProxy {
    async fn start(http: reqwest::Client, upstream: String, audit: Arc<Audit>) -> (Self, String) {
        let source = url::Url::parse(&upstream).unwrap();
        assert!(source.scheme() == "http" && source.host_str() == Some("127.0.0.1"));
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let address = listener.local_addr().unwrap();
        let router = Router::new().route(
            "/mcp",
            any(move |request: Request| {
                let (http, upstream, audit) = (http.clone(), upstream.clone(), audit.clone());
                async move {
                    relay(http, upstream, audit, request)
                        .await
                        .unwrap_or_else(|| {
                            Response::builder()
                                .status(StatusCode::BAD_GATEWAY)
                                .body(Body::empty())
                                .unwrap()
                        })
                }
            }),
        );
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        (Self(server), format!("http://{address}/mcp"))
    }
}

async fn relay(
    http: reqwest::Client,
    upstream: String,
    audit: Arc<Audit>,
    request: Request,
) -> Option<Response> {
    let (mut parts, body) = request.into_parts();
    for key in [header::HOST, header::CONNECTION, header::TRANSFER_ENCODING] {
        parts.headers.remove(key);
    }
    let body = to_bytes(body, 1 << 20).await.ok()?;
    let answer = wait_support::http(
        "proxied HTTP response",
        http.request(parts.method, upstream)
            .headers(parts.headers)
            .body(body)
            .send(),
    )
    .await
    .ok()?;
    let status = answer.status();
    let mut headers = answer.headers().clone();
    for key in [header::CONNECTION, header::TRANSFER_ENCODING] {
        headers.remove(key);
    }
    let body = if headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.split(';').next() == Some("text/event-stream"))
    {
        let mut events = SseAudit::default();
        Body::from_stream(answer.bytes_stream().map(move |chunk| {
            let chunk = wait_support::http_result("proxied HTTP event stream", chunk);
            if let Ok(bytes) = &chunk {
                events.receive(bytes, &audit);
            }
            chunk
        }))
    } else {
        let bytes = wait_support::http("proxied HTTP response body", answer.bytes())
            .await
            .ok()?;
        audit.inbound(&bytes);
        Body::from(bytes)
    };
    let mut response = Response::new(body);
    *response.status_mut() = status;
    *response.headers_mut() = headers;
    Some(response)
}

#[derive(Clone)]
struct Consumer {
    notices: Arc<Mutex<usize>>,
}
impl ClientHandler for Consumer {
    fn get_info(&self) -> ClientConfig {
        let mut config = ClientConfig::default();
        config.protocol_version = ProtocolVersion::V_2025_06_18;
        config
    }
    async fn on_tool_list_changed(&self, _: NotificationContext<RoleClient>) {
        *self.notices.lock().unwrap() += 1;
    }
}
struct Session {
    service: RunningService<RoleClient, Consumer>,
    _proxy: AgentProxy,
}
impl Deref for Session {
    type Target = RunningService<RoleClient, Consumer>;

    fn deref(&self) -> &Self::Target {
        &self.service
    }
}

fn meta(value: &Value, key: &str) -> Value {
    value["_meta"][format!("{META}{key}")].clone()
}
fn named(kind: &str, name: &str) -> Value {
    json!({"kind":kind,"name":name})
}
fn doc(kind: &str, name: &str, body: Value) -> Value {
    let mut result = json!({"apiVersion":API,"kind":kind,"metadata":{"name":name}});
    result
        .as_object_mut()
        .unwrap()
        .extend(body.as_object().unwrap().clone());
    result
}
fn secret_conduit(name: &str, operations: &[&str], requirement: Option<Value>) -> Value {
    let mut spec = json!({"operations":operations});
    if let Some(requirement) = requirement {
        spec["requirements"] = json!({"limit":requirement});
    }
    doc("Conduit", name, json!({"spec":spec}))
}
fn private_file(path: &Path, value: &str) {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .unwrap()
        .write_all(value.as_bytes())
        .unwrap();
}
fn http() -> reqwest::Client {
    reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(wait_support::HANG)
        .build()
        .unwrap()
}

struct Tracker {
    instances: std::collections::BTreeMap<String, String>,
    packages: Vec<(&'static str, PathBuf, String)>,
    temp: tempfile::TempDir,
    store: PathBuf,
    control_token: String,
    graphql: String,
    control_url: String,
    http: reqwest::Client,
    port: u16,
    controller: Option<(Child, tokio::task::JoinHandle<Vec<u8>>)>,
    stub: Child,
    audit: Arc<Audit>,
    serve_logs: Vec<(Vec<u8>, PathBuf)>,
    deadline: DateTime<Utc>,
}

impl Tracker {
    async fn new() -> Self {
        let temp = tempfile::tempdir_in(conduitd::store_checks::socket_root()).unwrap();
        let packages = [
            (
                FILE,
                "secrets-file",
                Some(("secrets-file", env!("CARGO_BIN_EXE_fixture-secrets-file"))),
            ),
            (RULES, "tracker", None),
            (
                LINEAR,
                "linear",
                Some(("conduit-linear", env!("CARGO_BIN_EXE_fixture-linear"))),
            ),
        ]
        .into_iter()
        .map(|(address, name, program)| {
            let (path, digest) = archive(temp.path(), name, program);
            (address, path, digest)
        })
        .collect();
        let store = temp.path().join("store");
        use std::os::unix::fs::DirBuilderExt;
        let secrets = temp.path().join("store-secrets");
        fs::DirBuilder::new().mode(0o700).create(&secrets).unwrap();
        let login = secrets.join("login");
        let issues = temp.path().join("issues.json");
        let connection = temp.path().join("stub.json");
        let fixture: Vec<_> = (1..=2)
            .map(|n| {
                json!({
                    "identifier":format!("SYN-{n}"), "title":format!("Synthetic {n}"),
                    "description":null, "state":"Todo", "updatedAt":"2026-01-01T00:00:00Z",
                    "team":"SYN"
                })
            })
            .collect();
        fs::write(&issues, serde_json::to_vec(&fixture).unwrap()).unwrap();
        let mut stub = Command::new(env!("CARGO_BIN_EXE_fixture-linear-stand-in"))
            .env_clear()
            .args([&issues, &connection])
            .stdin(Stdio::null())
            .stdout(fs::File::create(temp.path().join("stub.out")).unwrap())
            .stderr(fs::File::create(temp.path().join("stub.err")).unwrap())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let info: Value = wait_support::future("stand-in readiness", wait_support::HANG, async {
            loop {
                if let Ok(bytes) = fs::read(&connection)
                    && let Ok(info) = serde_json::from_slice(&bytes)
                {
                    break info;
                }
                assert!(
                    stub.try_wait().unwrap().is_none(),
                    "stand-in exited before readiness"
                );
                sleep(Duration::from_millis(10)).await;
            }
        })
        .await;
        let field = |name: &str| info[name].as_str().unwrap().to_owned();
        assert_eq!(info["interface_version"], 1);
        let audit = Arc::new(Audit::default());
        let key = field("api_key");
        let control_token = field("control_token");
        audit.add(key.clone());
        audit.add(control_token.clone());
        let graphql = field("graphql_url");
        let control_url = field("control_url");
        for (raw, path) in [(&graphql, "/graphql"), (&control_url, "/control/v1")] {
            let url = url::Url::parse(raw).expect("invalid stand-in URL");
            assert!(
                url.scheme() == "http"
                    && url.host_str() == Some("127.0.0.1")
                    && url.port().is_some()
                    && url.path() == path
                    && url.username().is_empty()
                    && url.password().is_none()
                    && url.query().is_none()
                    && url.fragment().is_none()
            );
        }
        private_file(&login, &key);
        fs::remove_file(connection).unwrap();
        let reservation = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = reservation.local_addr().unwrap().port();
        let mut h = Self {
            instances: Default::default(),
            packages,
            temp,
            store,
            control_token,
            graphql,
            control_url,
            http: http(),
            port,
            controller: None,
            stub,
            audit,
            serve_logs: vec![],
            deadline: Utc::now() + chrono::Duration::hours(1),
        };
        h.success("init", &["--url", &h.url()]).await;
        drop(reservation);
        h.start().await;
        for (_, archive, digest) in &h.packages {
            h.success("install", &[&format!("{}#{digest}", archive.display())])
                .await;
        }
        // Create the owners with the complete management contracts, then
        // hold just the built-ins needed for the tracker projects.
        h.create(
            "owners",
            vec![
                doc(
                    "Pool",
                    "tracker-pool",
                    json!({"from":format!("{CORE}#pool")}),
                ),
                doc(
                    "Fleet",
                    "tracker-fleet",
                    json!({"from":format!("{CORE}#fleet")}),
                ),
            doc("Conduit","pool-management",json!({"spec":{"protocol":"mcp","operations":[format!("{CORE}#set-up.v1")]}})),
            doc("Conduit","tracker-admin",json!({"from":"pool-management","consumer":named("Interface","root"),"target":named("Pool","tracker-pool")})),
            ],
        )
        .await;
        h.stop(true).await;
        let mut registration = Command::new(env!("CARGO_BIN_EXE_fixture-tracker-registration"));
        registration.arg(&h.store);
        h.serve(registration).await;
        h.create("pool", vec![
            doc("Resource", "login-template", json!({"spec":{
                "type":format!("{FILE}#file-secret.v1"),"config":{"entry":"login"}}})),
            secret_conduit("secret-read",
                &[&format!("{CORE}#get-secret.v1")], None),
            doc("Resource", "team-template", json!({"spec":{
                "type":format!("{LINEAR}#team.v1"),"config":{"baseUrl":h.graphql,"team":"SYN"},
                "inputs":{"source":{"schema":{"$ref":format!("{CORE}#secret-reference.v1")},
                    "to":["/config/apiKey","/conduits/login/target"]}},
                "conduits":{"login":{"from":"secret-read","optional":false}}
            }})),
            doc("Resource","login",json!({"from":"login-template","owner":"tracker-pool","machine":"local"})),
            doc("Resource","team",json!({"from":"team-template","owner":"tracker-pool","machine":"local","arguments":{"source":{"kind":"Resource","name":"login"}}})),
        ]).await;
        let before = h.state();
        let team = before.object("Resource", "team");
        let target = team["name"].as_str().unwrap();
        // The package owns the worker grant; its required inputs carry the scope.
        let mut documents = vec![doc(
            "Type",
            "scripted.v1",
            json!({"spec":{"family":"Agent","machine":{"kinds":["computer"],"platforms":["darwin/arm64","linux/amd64","linux/arm64"]},
                "schema":{"type":"object","additionalProperties":false},
                "offers":[],"requires":[],"records":{"inputs":false,"outputs":false}}}),
        )];
        for (agent, template) in [
            ("worker", format!("{RULES}#work")),
            ("coordinator", format!("{RULES}#coordinate")),
        ] {
            let mut tracker = json!({"from":template,"target":named("Resource",target)});
            if agent == "worker" {
                tracker["arguments"] =
                    json!({"issues":["SYN-1"],"deadline":h.deadline.to_rfc3339()});
            }
            let name = format!("{agent}-template");
            documents.push(doc(
                "Agent",
                &name,
                json!({"spec":{"type":"#scripted.v1",
                "conduits":{"tracker":tracker}}}),
            ));
            documents.push(doc(
                "Agent",
                agent,
                json!({"from":name,"machine":"local","owner":"tracker-fleet"}),
            ));
        }
        let missing_scope = vec![
            documents[0].clone(),
            doc(
                "Agent",
                "missing-scope-template",
                json!({"spec":{
                "type":"#scripted.v1","conduits":{"tracker":{
                    "from":format!("{RULES}#work"),"target":named("Resource",target)
                }}}}),
            ),
            doc(
                "Agent",
                "missing-scope",
                json!({
                    "from":"missing-scope-template","machine":"local","owner":"tracker-fleet"
                }),
            ),
        ];
        let rejected = h.submit("missing-scope", missing_scope).await;
        assert!(!conduitd::author::succeeded(&rejected));
        assert_eq!(meta(&rejected, "reason"), "invalid");
        let diagnostics = rejected["structuredContent"]["diagnostics"]
            .as_array()
            .unwrap();
        assert!(
            diagnostics.iter().any(|diagnostic| {
                diagnostic["ruleId"] == "TPL-104"
                    && diagnostic["locations"][0]["logicalLocations"][0]["fullyQualifiedName"]
                        == "/objects/missing-scope-template/spec/conduits/tracker"
                    && matches!(
                        diagnostic["message"]["text"].as_str(),
                        Some("missing-scope-template: missing required input issues. Supply it under arguments or values"
                            | "missing-scope-template: missing required input deadline. Supply it under arguments or values")
                    )
            }),
            "missing-scope diagnostics: {diagnostics:?}"
        );
        assert!(
            before.objects() == h.state().objects(),
            "rejected Agent registered objects"
        );
        let agents = h.submit("agents", documents).await;
        Self::assert_registered("agents", &agents);
        h.stop(true).await;
        {
            let shell = Shell::open_with_role(
                &h.store,
                boundary::context(&repo()).unwrap(),
                Config::for_store(&h.store).unwrap(),
                Some(&h.temp.path().join("config")),
            )
            .unwrap();
            let state = h.state();
            for name in ["worker", "coordinator"] {
                let object = state.object("Agent", name);
                let id = object["id"].as_str().unwrap();
                let token = conduitd::client_api::fixture::instance(&shell, id).unwrap();
                h.audit.add(token.clone());
                h.instances.insert(id.to_owned(), token);
            }
        }
        h.start().await;
        // An active restart never authorizes new work. Ask through the
        // admitted client after the restart. Leave team for the single
        // SEC-010 refusal below since it has no private launch receiver.
        for (kind, name) in [
            ("Pool", "tracker-pool"),
            ("Fleet", "tracker-fleet"),
            ("Resource", "login"),
            ("Agent", "worker"),
            ("Agent", "coordinator"),
        ] {
            let state = h.state();
            let object = state.object(kind, name);
            let root = state.object("Interface", "root");
            let path = conduit_controller::grants::implicit_route(
                state.objects(),
                &root["id"],
                conduitd::daemon::reference_id(&object["owner"]),
                &format!("{CORE}#set-up.v1"),
            )
            .and_then(conduitd::daemon::local_name)
            .unwrap_or("management");
            let result = h
                .root(
                    &format!("{path}.set-up.v1"),
                    json!({"object":{"kind":kind,"name":name}}),
                )
                .await;
            assert!(
                conduitd::author::succeeded(&result),
                "setup {name}: {}",
                result["structuredContent"]["diagnostics"]
            );
        }
        h
    }

    fn url(&self) -> String {
        format!("http://127.0.0.1:{}/mcp", self.port)
    }
    async fn cli(&self, verb: &str, args: &[&str]) -> Output {
        let output = wait_support::async_output(
            &format!("conduit {verb} child exit"),
            wait_support::HANG,
            Command::from(conduitd_support::command(&self.store, verb, args))
                .env_clear()
                .env("CONDUIT_CONFIG_DIR", self.temp.path().join("config"))
                .stdin(Stdio::null())
                .kill_on_drop(true),
        )
        .await;
        self.audit.bytes(&output.stdout, "conduit stdout");
        self.audit.bytes(&output.stderr, "conduit stderr");
        output
    }
    async fn success(&self, verb: &str, args: &[&str]) -> Output {
        let output = self.cli(verb, args).await;
        assert!(
            output.status.success(),
            "conduit {verb} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        output
    }
    async fn root(&self, tool: &str, arguments: Value) -> Value {
        let output = self.cli("call", &[tool, &arguments.to_string()]).await;
        serde_json::from_slice(&output.stdout).unwrap_or_else(|_| {
            panic!(
                "root tool {tool} did not return a result: {}",
                String::from_utf8_lossy(&output.stderr)
            )
        })
    }
    fn project(&self, project: &str, documents: Vec<Value>) -> Value {
        let packages = self
            .packages
            .iter()
            .map(|(address, _, digest)| {
                let version = match *address {
                    RULES => "0.2.0",
                    LINEAR => "0.1.1",
                    FILE => "0.1.0",
                    _ => unreachable!("unexpected tracker test package"),
                };
                (
                    address.to_string(),
                    json!({"version":version,"digest":digest}),
                )
            })
            .collect::<serde_json::Map<_, _>>();
        json!({
            "manifest":{"apiVersion":API,"address":format!("example.org/tests/tracker/{project}"),"packages":packages},
            "documents":documents
        })
    }
    // The fixture client signs the controller's challenge for this exact revision.
    async fn create(&self, project: &str, documents: Vec<Value>) {
        let mut draft = self.project(project, documents);
        draft["action"] = json!("propose");
        let sent = self.root("management.propose-creation.v1", draft).await;
        let proposal = &sent["structuredContent"];
        assert_eq!(proposal["state"], "pending", "{project}: {proposal}");
        let result = self
            .root(
                "management.approve-creation.v1",
                json!({"action":"approve","proposalId":proposal["proposalId"],"revision":proposal["revision"]}),
            )
            .await;
        Self::assert_registered(project, &result);
        assert_eq!(result["structuredContent"]["state"], "applied");
    }
    async fn submit(&self, project: &str, documents: Vec<Value>) -> Value {
        self.root("management.register.v1", self.project(project, documents))
            .await
    }
    fn assert_registered(project: &str, result: &Value) {
        assert!(
            conduitd::author::succeeded(result),
            "registration {project} failed: {}",
            result["structuredContent"]["diagnostics"]
        );
    }
    async fn start(&mut self) {
        self.serve(Command::from(conduitd_support::command(
            &self.store,
            "serve",
            &[],
        )))
        .await;
    }
    async fn serve(&mut self, mut command: Command) {
        let index = self.serve_logs.len();
        let stderr = self.temp.path().join(format!("serve-{index}.err"));
        let mut child = command
            .env_clear()
            .env("CONDUIT_CONFIG_DIR", self.temp.path().join("config"))
            .stdout(Stdio::piped())
            .stderr(fs::File::create(&stderr).unwrap())
            .stdin(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        // A parallel test can answer on a recycled port. Wait for this
        // child to report its own private listener, then drain all output.
        let mut reader = BufReader::new(child.stdout.take().unwrap());
        let mut stdout = Vec::new();
        wait_support::future(
            "serve ready line",
            wait_support::HANG,
            reader.read_until(b'\n', &mut stdout),
        )
        .await
        .unwrap();
        assert!(
            child.try_wait().unwrap().is_none(),
            "serve exited before readiness"
        );
        let ready: Value = serde_json::from_slice(&stdout).expect("missing serve ready line");
        assert_eq!(
            ready["ready"]["socket"],
            json!(self.store.canonicalize().unwrap().join("client.sock"))
        );
        let drain = tokio::spawn(async move {
            reader.read_to_end(&mut stdout).await.unwrap();
            stdout
        });
        self.serve_logs.push((Vec::new(), stderr));
        self.controller = Some((child, drain));
    }
    async fn stop(&mut self, startup_succeeded: bool) {
        let (mut child, drain) = self.controller.take().unwrap();
        let pid = child.id().unwrap() as i32;
        assert_eq!(unsafe { libc::kill(pid, libc::SIGTERM) }, 0);
        let status =
            wait_support::async_child("serve child exit", wait_support::HANG, &mut child).await;
        assert_eq!(
            status.success(),
            startup_succeeded,
            "graceful SIGTERM stop exits successfully under OPS-037: {status}"
        );
        self.serve_logs.last_mut().unwrap().0 =
            wait_support::future("serve stdout", wait_support::HANG, drain)
                .await
                .unwrap();
        for (stdout, stderr) in &self.serve_logs {
            self.audit.bytes(stdout, "serve stdout");
            self.audit.bytes(&fs::read(stderr).unwrap(), "serve stderr");
        }
    }
    fn state(&self) -> Snapshot {
        let state = conduitd::store_checks::committed_document(&self.store);
        self.audit
            .bytes(state.to_string().as_bytes(), "committed state");
        for file in conduitd::store_checks::store_files(&self.store) {
            self.audit.bytes(&fs::read(file).unwrap(), "store file");
        }
        Snapshot(state)
    }
    async fn agent(&self, name: &str) -> (Session, Arc<Mutex<usize>>) {
        let id = self.state().object("Agent", name)["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let token = self.instances[&id].clone();
        let notices = Arc::new(Mutex::new(0));
        let (proxy, url) =
            AgentProxy::start(self.http.clone(), self.url(), self.audit.clone()).await;
        let service = wait_support::future(
            "Agent connection",
            wait_support::HANG,
            Consumer {
                notices: notices.clone(),
            }
            .serve(StreamableHttpClientTransport::with_client(
                self.http.clone(),
                StreamableHttpClientTransportConfig::with_uri(url).auth_header(&token),
            )),
        )
        .await
        .expect("Agent initialization failed");
        self.audit
            .value(&service.peer_info(), "Agent initialization result");
        (
            Session {
                service,
                _proxy: proxy,
            },
            notices,
        )
    }
    async fn tools(&self, agent: &Session) -> Vec<String> {
        let list = wait_support::future(
            "Agent tools/list reply",
            wait_support::HANG,
            agent.list_tools(None),
        )
        .await
        .unwrap();
        self.audit.value(&list, "Agent tool list");
        assert!(
            list.tools
                .iter()
                .all(|tool| !tool.name.contains("get-secret"))
        );
        list.tools
            .into_iter()
            .map(|t| t.name.into_owned())
            .collect()
    }
    async fn control(&self, path: &str, body: Option<Value>) -> Value {
        let url = format!("{}{path}", self.control_url);
        let request = match body {
            Some(body) => self.http.post(url).json(&body),
            None => self.http.get(url),
        };
        let reply = wait_support::http(
            "stub control HTTP response",
            request.header("Authorization", &self.control_token).send(),
        )
        .await
        .expect("stub request failed");
        assert!(
            reply.status().is_success(),
            "stub control {path} returned {}",
            reply.status()
        );
        let value: Value = wait_support::http("stub control response body", reply.json())
            .await
            .expect("stub control did not return JSON");
        self.audit.value(&value, "stand-in control reply");
        value
    }
    async fn count(&self) -> u64 {
        self.control("/count", None).await["api_requests"]
            .as_u64()
            .unwrap()
    }
    async fn finish(mut self) {
        self.success("records", &[]).await;
        self.state().assert_shared_login();
        self.stop(true).await;
        let pid = self.stub.id().unwrap() as i32;
        assert_eq!(unsafe { libc::kill(pid, libc::SIGINT) }, 0);
        assert!(
            wait_support::async_child("stand-in exit", wait_support::HANG, &mut self.stub)
                .await
                .success()
        );
        for path in ["stub.out", "stub.err"] {
            self.audit.bytes(
                &fs::read(self.temp.path().join(path)).unwrap(),
                "stand-in output",
            );
        }
        // Audits cover the store directory, every reply and Agent message, controller
        // serve/CLI output, and stand-in output. Provider stderr and non-JSON
        // stdout are discarded by the controller and are not observed here;
        // packages/linear's own tests cover their redaction.
        self.audit.scan(&self.store);
        assert!(
            !self.audit.inbound_leak.load(Ordering::SeqCst),
            "synthetic marker in inbound Agent message"
        );
    }
}

// Each observation reads and audits one committed image. Borrow all related
// objects and records from it, and take a fresh image across each action.
struct Snapshot(Value);

impl Snapshot {
    fn objects(&self) -> &[Value] {
        self.0["objects"].as_array().unwrap()
    }
    fn records(&self) -> &[Value] {
        self.0["records"].as_array().unwrap()
    }
    fn find(&self, matches: impl Fn(&Value) -> bool) -> &Value {
        self.objects()
            .iter()
            .find(|o| o.get("spec").is_none() && matches(o))
            .expect("object not found")
    }
    fn object(&self, kind: &str, name: &str) -> &Value {
        self.find(|o| o["kind"] == kind && o["name"] == name)
    }
    fn route(&self, owner: &str, local: &str) -> &Value {
        let agent = self.object("Agent", owner);
        self.find(|o| {
            o["kind"] == "Conduit"
                && o["nested"]["parent"] == agent["id"]
                && o["local_name"] == local
        })
    }

    fn assert_shared_login(&self) {
        let pool = self.object("Pool", "tracker-pool");
        let team = self.object("Resource", "team");
        let login = self.object("Resource", "login");
        let objects = self.objects();
        for resource in [team, login] {
            assert_eq!(resource["owner"]["id"], pool["id"]);
        }
        assert_eq!(
            objects
                .iter()
                .filter(|o| o["kind"] == "Resource"
                    && o["owner"]["id"] == pool["id"]
                    && o.get("spec").is_none())
                .count(),
            2
        );
        for agent in ["worker", "coordinator"] {
            let object = self.object("Agent", agent);
            assert_eq!(
                objects
                    .iter()
                    .filter(|o| o["kind"] == "Conduit"
                        && o["consumer"]["id"] == object["id"]
                        && o["state"] == "ready"
                        && o["open"] == true)
                    .count(),
                1
            );
            assert_eq!(self.route(agent, "tracker")["target"]["id"], team["id"]);
        }
        let records = self.records();
        let reads: Vec<_> = records
            .iter()
            .filter(|r| {
                r["type"] == "request-ended"
                    && r["data"]["operation"] == format!("{CORE}#get-secret.v1")
            })
            .collect();
        assert_eq!(reads.len(), 1);
        let read = &reads[0]["data"];
        assert_eq!(read["consumer"], team["id"]);
        assert_eq!(read["target"], login["id"]);
        assert_eq!(read["caller"], self.object("Interface", "root")["id"]);
        assert_eq!(read["dispatched"], false);
        assert_eq!(read["ruleId"], "SEC-025");
        assert!(
            !records
                .iter()
                .any(|r| r["subject"] == team["id"] && r["data"]["action"] == "instance-state")
        );
        assert!(read.get("inputs").is_none() && read.get("outputs").is_none());
        self.assert_secret_route(read);
    }
    fn assert_secret_route(&self, read: &Value) {
        let team = self.object("Resource", "team");
        let login = self.object("Resource", "login");
        assert_eq!(team["config"]["apiKey"]["id"], login["id"]);
        let routes: Vec<_> = self
            .objects()
            .iter()
            .filter(|object| {
                object["kind"] == "Conduit"
                    && object["consumer"]["id"] == team["id"]
                    && object["open"] == true
            })
            .collect();
        assert_eq!(routes.len(), 1, "the team has one secret-reading Conduit");
        let route = routes[0];
        assert_eq!(route["target"]["id"], login["id"]);
        assert!(route.get("protocol").is_none());
        assert_eq!(
            route["operations"],
            json!([format!("{CORE}#get-secret.v1")])
        );
        assert_eq!(read["conduit"], route["id"]);
    }
}

#[tokio::test]
async fn tracker_worker_and_coordinator_share_one_login() {
    let h = Tracker::new().await;
    let (worker, _) = h.agent("worker").await;
    let (coordinator, _) = h.agent("coordinator").await;
    let worker_tools = h.tools(&worker).await;
    assert_eq!(worker_tools.len(), 4);
    assert!(worker_tools.contains(&"tracker.comment-issue.v1".to_owned()));
    for operation in ["create-issue.v1", "close-issue.v1"] {
        assert!(!worker_tools.iter().any(|t| t.ends_with(operation)));
    }
    let coordinator_tools = h.tools(&coordinator).await;
    assert_eq!(coordinator_tools.len(), 7);
    for operation in ["create-issue.v1", "close-issue.v1"] {
        assert!(coordinator_tools.contains(&format!("tracker.{operation}")));
    }
    let open = h
        .root("access.open.v1", json!({"conduit":"tracker-admin"}))
        .await;
    assert!(conduitd::author::succeeded(&open), "{open}");
    for (tool, kind, name) in [
        ("management.set-up.v1", "Pool", "tracker-pool"),
        ("tracker-admin.set-up.v1", "Resource", "login"),
    ] {
        let result = h.root(tool, json!({"object":named(kind,name)})).await;
        assert!(conduitd::author::succeeded(&result), "{result}");
    }
    let result = h
        .root(
            "tracker-admin.set-up.v1",
            json!({"object":named("Resource","team")}),
        )
        .await;
    assert!(!conduitd::author::succeeded(&result));
    launch::assert_withheld(&h.state().0, &result, "team", "LINEAR_API_KEY", "login");
    assert_eq!(h.count().await, 0);
    drop(worker);
    drop(coordinator);
    h.finish().await;
}
