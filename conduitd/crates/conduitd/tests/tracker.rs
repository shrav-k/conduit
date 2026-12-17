//! Tracker roles through the controller, with a fresh loopback stand-in and store.
mod conduitd_support;
mod package_target;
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
use package_target::package_target_dir;
use rmcp::{
    ClientHandler, RoleClient, ServiceExt,
    model::{CallToolRequestParams, ClientConfig, ProtocolVersion},
    service::{NotificationContext, RunningService, ServiceError},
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
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{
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

// The shared helper accepts top-level packages only. Keep the nested stand-in
// in a child of Linear's cache without changing that helper or another package.
fn build_target(directory: &Path) -> Option<PathBuf> {
    if directory.ends_with("linear/stand-in") {
        package_target_dir(directory.parent().unwrap()).map(|dir| dir.join("stand-in"))
    } else {
        package_target_dir(directory)
    }
}

fn cargo(directory: &Path, args: &[&str]) {
    let log = tempfile::tempfile().unwrap();
    let mut child = std::process::Command::new("cargo")
        .current_dir(directory)
        .envs(build_target(directory).map(|dir| ("CARGO_TARGET_DIR", dir)))
        .env("CARGO_NET_OFFLINE", "true")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(log.try_clone().unwrap())
        .spawn()
        .unwrap();
    let status = wait_support::child(
        "offline package build",
        wait_support::BUILD_HANG,
        &mut child,
    );
    if !status.success() {
        use std::io::{Read, Seek};
        let mut log = log;
        let length = log.metadata().unwrap().len();
        log.seek(std::io::SeekFrom::Start(length.saturating_sub(4096)))
            .unwrap();
        let mut tail = String::new();
        log.read_to_string(&mut tail).unwrap();
        panic!("offline build failed in {}:\n{tail}", directory.display());
    }
}

struct Artifacts {
    stub: PathBuf,
    packages: Vec<(&'static str, PathBuf, String)>,
}
fn artifacts() -> &'static Artifacts {
    static CACHE: OnceLock<Artifacts> = OnceLock::new();
    CACHE.get_or_init(|| {
        let repo = repo();
        let packages = [
            (FILE, "secrets-file"),
            (RULES, "tracker"),
            (LINEAR, "linear"),
        ]
        .into_iter()
        .map(|(address, name)| {
            let directory = repo.join("packages").join(name);
            if address == LINEAR {
                cargo(
                    &directory,
                    &["build", "--offline", "--locked", "--release", "--bins"],
                );
            }
            cargo(
                &directory,
                &[
                    "run",
                    "--offline",
                    "--locked",
                    "--release",
                    "--bin",
                    "package",
                ],
            );
            let archive_name = if address == LINEAR {
                "conduit-linear"
            } else {
                name
            };
            let archive = directory
                .join("dist")
                .join(format!("{archive_name}.tar.gz"));
            let digest = conduit_controller::packages::bytes_digest(&fs::read(&archive).unwrap());
            (address, archive, digest)
        })
        .collect();
        let directory = repo.join("packages/linear/stand-in");
        cargo(
            &directory,
            &["build", "--offline", "--locked", "--release", "--bins"],
        );
        let target = build_target(&directory).unwrap_or_else(|| {
            std::env::var_os("CARGO_TARGET_DIR")
                .map(PathBuf::from)
                .map(|path| directory.join(path))
                .unwrap_or_else(|| directory.join("target"))
        });
        Artifacts {
            stub: target.join("release/linear-stand-in"),
            packages,
        }
    })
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
    markers.iter().any(|marker| {
        bytes
            .windows(marker.len())
            .any(|part| part == marker.as_bytes())
    })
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
fn filter(issues: &[&str], deadline: DateTime<Utc>) -> Value {
    json!({"requirement":format!("{RULES}#issue-scope.v1"),
        "arguments":{"issues":issues,"deadline":deadline.to_rfc3339()}})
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
    temp: tempfile::TempDir,
    store: PathBuf,
    control_token: String,
    graphql: String,
    control_url: String,
    http: reqwest::Client,
    port: u16,
    controller: Option<Child>,
    stub: Child,
    audit: Arc<Audit>,
    serve_logs: Vec<(PathBuf, PathBuf)>,
    deadline: DateTime<Utc>,
}

impl Tracker {
    async fn new() -> Self {
        let artifacts = artifacts();
        let temp = tempfile::tempdir_in(conduitd::store_checks::socket_root()).unwrap();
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
        let mut stub = Command::new(&artifacts.stub)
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
        let port = TcpListener::bind(("127.0.0.1", 0))
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let mut h = Self {
            instances: Default::default(),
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
        h.start().await;
        for (_, archive, digest) in &artifacts.packages {
            h.success("install", &[&format!("{}#{digest}", archive.display())])
                .await;
        }
        h.register("pool", vec![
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
            doc("Pool", "tracker-pool-template", json!({"spec":{
                "type":format!("{CORE}#pool.v1")}})),
            doc("Pool", "tracker-pool", json!({"from":"tracker-pool-template"})),
            doc("Resource","login",json!({"from":"login-template","owner":"tracker-pool","machine":"local"})),
            doc("Resource","team",json!({"from":"team-template","owner":"tracker-pool","machine":"local","arguments":{"source":{"kind":"Resource","name":"login"}}})),
        ]).await;
        let team = h.object("Resource", "team");
        let target = team["name"].as_str().unwrap();
        // The package owns the worker grant; its required inputs carry the scope.
        let mut documents = vec![
            doc(
                "Type",
                "scripted.v1",
                json!({"spec":{"family":"Agent","machine":{"kinds":["computer"],"platforms":["darwin/arm64","linux/amd64","linux/arm64"]},
                "schema":{"type":"object","additionalProperties":false},
                "offers":[],"requires":[],"records":{"inputs":false,"outputs":false}}}),
            ),
            doc(
                "Fleet",
                "tracker-fleet",
                json!({"from":format!("{CORE}#fleet")}),
            ),
        ];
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
            documents[1].clone(),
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
        let before = h.state();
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
            before["objects"] == h.state()["objects"],
            "rejected Agent registered objects"
        );
        h.register("agents", documents).await;
        h.stop(true).await;
        {
            let shell = Shell::open_with_role(
                &h.store,
                boundary::context(&repo()).unwrap(),
                Config::for_store(&h.store).unwrap(),
                Some(&h.temp.path().join("config")),
            )
            .unwrap();
            for name in ["worker", "coordinator"] {
                let object = h.object("Agent", name);
                let id = object["id"].as_str().unwrap();
                let token = conduitd::client_api::fixture::instance(&shell, id).unwrap();
                h.audit.add(token.clone());
                h.instances.insert(id.to_owned(), token);
            }
        }
        h.start().await;
        // An active restart never authorizes new work. Ask through the
        // admitted client after the restart so each launch happens once.
        for (kind, name) in [
            ("Pool", "tracker-pool"),
            ("Fleet", "tracker-fleet"),
            ("Resource", "login"),
            ("Resource", "team"),
            ("Agent", "worker"),
            ("Agent", "coordinator"),
        ] {
            let state = h.state();
            let object = h.object(kind, name);
            let root = h.object("Interface", "root");
            let path = conduit_controller::grants::implicit_route(
                state["objects"].as_array().unwrap(),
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
    async fn submit(&self, project: &str, documents: Vec<Value>) -> Value {
        let packages = artifacts()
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
        self.root("management.register.v1",json!({
            "manifest":{"apiVersion":API,"address":format!("example.org/tests/tracker/{project}"),"packages":packages},
            "documents":documents
        })).await
    }
    async fn register(&self, project: &str, documents: Vec<Value>) {
        let result = self.submit(project, documents).await;
        assert!(
            conduitd::author::succeeded(&result),
            "registration {project} failed: {}",
            result["structuredContent"]["diagnostics"]
        );
    }
    async fn start(&mut self) {
        let index = self.serve_logs.len();
        let stdout = self.temp.path().join(format!("serve-{index}.out"));
        let stderr = self.temp.path().join(format!("serve-{index}.err"));
        let mut child = Command::from(conduitd_support::command(&self.store, "serve", &[]))
            .env_clear()
            .env("CONDUIT_CONFIG_DIR", self.temp.path().join("config"))
            .stdout(fs::File::create(&stdout).unwrap())
            .stderr(fs::File::create(&stderr).unwrap())
            .stdin(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        wait_support::future("serve port", wait_support::HANG, async {
            while tokio::net::TcpStream::connect(("127.0.0.1", self.port))
                .await
                .is_err()
            {
                assert!(
                    child.try_wait().unwrap().is_none(),
                    "serve exited before readiness"
                );
                sleep(Duration::from_millis(10)).await;
            }
        })
        .await;
        self.serve_logs.push((stdout, stderr));
        self.controller = Some(child);
    }
    async fn stop(&mut self, startup_succeeded: bool) {
        let mut child = self.controller.take().unwrap();
        let pid = child.id().unwrap() as i32;
        assert_eq!(unsafe { libc::kill(pid, libc::SIGTERM) }, 0);
        let status =
            wait_support::async_child("serve child exit", wait_support::HANG, &mut child).await;
        assert_eq!(
            status.success(),
            startup_succeeded,
            "graceful SIGTERM stop exits successfully under OPS-037: {status}"
        );
        for (stdout, stderr) in &self.serve_logs {
            self.audit.bytes(&fs::read(stdout).unwrap(), "serve stdout");
            self.audit.bytes(&fs::read(stderr).unwrap(), "serve stderr");
        }
    }
    fn state(&self) -> Value {
        let state = conduitd::store_checks::committed_document(&self.store);
        self.audit
            .bytes(state.to_string().as_bytes(), "committed state");
        for file in conduitd::store_checks::store_files(&self.store) {
            self.audit.bytes(&fs::read(file).unwrap(), "store file");
        }
        state
    }
    fn find(&self, matches: impl Fn(&Value) -> bool) -> Value {
        self.state()["objects"]
            .as_array()
            .unwrap()
            .iter()
            .find(|o| o.get("spec").is_none() && matches(o))
            .cloned()
            .expect("object not found")
    }
    fn object(&self, kind: &str, name: &str) -> Value {
        self.find(|o| o["kind"] == kind && o["name"] == name)
    }
    fn route(&self, owner: &str, local: &str) -> Value {
        let agent = self.object("Agent", owner);
        self.find(|o| {
            o["kind"] == "Conduit"
                && o["nested"]["parent"] == agent["id"]
                && o["local_name"] == local
        })
    }
    async fn agent(&self, name: &str) -> (Session, Arc<Mutex<usize>>) {
        let id = self.object("Agent", name)["id"]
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
    async fn call(&self, agent: &Session, tool: &str, args: Value) -> Result<Value, Value> {
        let request = CallToolRequestParams::new(tool.to_owned())
            .with_arguments(args.as_object().unwrap().clone());
        match wait_support::future(
            &format!("Agent {tool} reply"),
            wait_support::HANG,
            agent.call_tool(request),
        )
        .await
        {
            Ok(result) => {
                self.audit.value(&result, "Agent MCP result");
                Ok(serde_json::to_value(result).unwrap())
            }
            Err(ServiceError::McpError(error)) => {
                self.audit.value(&error, "Agent MCP error");
                Err(serde_json::to_value(error).unwrap())
            }
            Err(_) => panic!("Agent call failed at the transport"),
        }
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
    fn records(&self) -> Vec<Value> {
        self.state()["records"].as_array().unwrap().clone()
    }
    async fn finish(mut self) {
        self.success("records", &[]).await;
        let pool = self.object("Pool", "tracker-pool");
        let team = self.object("Resource", "team");
        let login = self.object("Resource", "login");
        let objects = self.state()["objects"].as_array().unwrap().clone();
        for resource in [&team, &login] {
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
        assert_eq!(read["outcome"], "succeeded");
        assert!(read.get("inputs").is_none() && read.get("outputs").is_none());
        self.assert_secret_route(read);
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

    fn assert_secret_route(&self, read: &Value) {
        let team = self.object("Resource", "team");
        let login = self.object("Resource", "login");
        assert_eq!(team["config"]["apiKey"]["id"], login["id"]);
        let state = self.state();
        let routes: Vec<_> = state["objects"]
            .as_array()
            .unwrap()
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

    fn recorded(&self, since: usize, agent: &str, operation: &str, reason: Option<&str>) {
        let records = self.records();
        let caller = self.object("Agent", agent)["id"].clone();
        let ends: Vec<_> = records[since..]
            .iter()
            .filter(|r| r["type"] == "request-ended" && r["data"]["caller"] == caller)
            .collect();
        assert_eq!(ends.len(), 1, "each Agent request must be recorded");
        let data = &ends[0]["data"];
        if let Some(reason) = reason {
            assert_eq!(data["reason"], reason);
            assert!(data.get("outcome").is_none());
        } else {
            assert_eq!(data["outcome"], "succeeded");
        }
        assert!(
            data["operation"] == format!("{RULES}#{operation}"),
            "request record must name the requested tracker operation"
        );
        if reason == Some("refused") && data["ruleId"] == "ACC-001" {
            assert!(
                data["tool"] == format!("tracker.{operation}"),
                "pre-dispatch refusal record must name the requested tool"
            );
        }
    }
}

fn issue(value: &Value, id: &str) -> Value {
    assert_eq!(
        meta(value, "outcome"),
        "succeeded",
        "issue call result: {value}"
    );
    let issue = value["structuredContent"]["issue"].clone();
    assert_eq!(issue["identifier"], id);
    issue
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
    let before = h.records().len();
    let result = h
        .call(
            &worker,
            "tracker.comment-issue.v1",
            json!({"issue":"SYN-1","body":"Worker progress"}),
        )
        .await
        .unwrap();
    issue(&result, "SYN-1");
    h.recorded(before, "worker", "comment-issue.v1", None);
    // Read back through the unfiltered coordinator to prove the stand-in changed.
    let before = h.records().len();
    let result = h
        .call(
            &coordinator,
            "tracker.read-issue.v1",
            json!({"issue":"SYN-1"}),
        )
        .await
        .unwrap();
    issue(&result, "SYN-1");
    assert!(
        result["structuredContent"]["issue"]["comments"]
            .as_array()
            .unwrap()
            .iter()
            .any(|comment| comment["body"] == "Worker progress")
    );
    h.recorded(before, "coordinator", "read-issue.v1", None);

    let count = h.count().await;
    let before = h.records().len();
    let refused = h
        .call(
            &worker,
            "tracker.comment-issue.v1",
            json!({"issue":"SYN-2","body":"Outside scope"}),
        )
        .await
        .unwrap();
    assert_eq!(meta(&refused, "reason"), "refused");
    assert_eq!(
        meta(&refused, "restriction"),
        filter(&["SYN-1"], h.deadline)
    );
    assert_eq!(refused["isError"], true);
    assert!(refused["_meta"].get(format!("{META}outcome")).is_none());
    assert!(refused["structuredContent"].get("issue").is_none());
    assert_eq!(h.count().await, count);
    h.recorded(before, "worker", "comment-issue.v1", Some("refused"));

    for (operation, arguments) in [
        ("create-issue.v1", json!({"title":"Worker cannot create"})),
        (
            "close-issue.v1",
            json!({"issue":"SYN-1","resolution":"completed"}),
        ),
    ] {
        let before = h.records().len();
        let tool = format!("tracker.{operation}");
        let error = h.call(&worker, &tool, arguments).await.unwrap_err();
        check_refused(&error, &tool);
        eprintln!("worker {operation}: {}", error["message"]);
        assert_eq!(h.count().await, count);
        h.recorded(before, "worker", operation, Some("refused"));
        assert!(
            !h.records()[before..]
                .iter()
                .any(|r| r["type"] == "invocation-dispatched"),
            "unlisted worker operation was dispatched"
        );
    }
    let before = h.records().len();
    let created = h
        .call(
            &coordinator,
            "tracker.create-issue.v1",
            json!({"title":"Coordinator issue"}),
        )
        .await
        .unwrap();
    let new_issue = issue(&created, "SYN-3");
    assert_eq!(new_issue["closed"], false);
    h.recorded(before, "coordinator", "create-issue.v1", None);
    let before = h.records().len();
    let closed = h
        .call(
            &coordinator,
            "tracker.close-issue.v1",
            json!({"issue":new_issue["identifier"],"resolution":"completed"}),
        )
        .await
        .unwrap();
    assert_eq!(issue(&closed, "SYN-3")["closed"], true);
    h.recorded(before, "coordinator", "close-issue.v1", None);
    drop((worker, coordinator));
    h.finish().await;
}

fn check_refused(error: &Value, tool: &str) {
    assert_eq!(error["code"], -32602);
    assert_eq!(error["data"][format!("{META}reason")], "refused");
    assert_eq!(
        error["message"],
        format!(
            "No tool named {tool} is presented to this object. {tool} is refused under ACC-001: No open Conduit from the caller to the target as named lists the operation."
        )
    );
    assert!(error.get("result").is_none());
}
