//! Shared by the tests: synthetic inputs and a provider served through the kit to an MCP client.
#![allow(dead_code)] // Each test target uses only the parts it needs.
use docker::{Ledger, Settings, local_hostname};
use rmcp::{
    RoleClient, ServiceExt,
    model::{CallToolRequestParams, CallToolResult},
    service::RunningService,
};
use runtime_provider_kit::{Options, RuntimeBackend, RuntimeServer, names, schemas};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

pub const OBJECT: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
pub const RUNTIME: &str = "runtime-1";
/// The worker image's base, pinned by digest.
pub const IMAGE: &str =
    "rust:1.97.1-bookworm@sha256:0e2bcaef56d041a486784e54104a81aebe0da44bd03019bd70bc0401e42e4a97";
pub const CONTROLLER_URL: &str = "https://controller.test/mcp";

/// A digest no Docker host holds.
pub fn absent_image() -> String {
    format!("conduit-absent@sha256:{}", "0".repeat(64))
}

/// Docker's socket: `DOCKER_HOST` where it is a `unix://` path, else Docker Desktop's. Never
/// printed.
pub fn socket() -> PathBuf {
    std::env::var("DOCKER_HOST")
        .ok()
        .and_then(|host| host.strip_prefix("unix://").map(PathBuf::from))
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").expect("HOME is set"))
                .join(".docker/run/docker.sock")
        })
}

pub fn settings(home: &Path, socket: &Path) -> Settings {
    Settings {
        home: home.to_owned(),
        socket: socket.to_owned(),
        max_lifetime: Duration::from_secs(600),
    }
}

pub fn config(image: &str) -> Value {
    json!({"socket":"/unused-by-calls","image":image,"maxLifetime":600})
}

pub fn machine() -> Value {
    json!({"hostname":local_hostname().unwrap(),"labels":{}})
}

/// Synthetic identity: every file the schema names, none of it real material.
pub fn identity() -> Value {
    let files: serde_json::Map<String, Value> = schemas::identity_file_names()
        .into_iter()
        .map(|name| (name.to_owned(), json!(format!("synthetic {name}\n"))))
        .collect();
    json!({
        "workload":files,
        "gate":{"objectUri":"synthetic","jwks.json":"synthetic","controller-id":"synthetic","tls.crt":"synthetic","tls.key":"synthetic"}
    })
}

pub fn run_args(command: &[&str]) -> Value {
    json!({
        "object":OBJECT,
        "machine":"guest","facts":machine(),"instance":"i","runtimeIdentity":RUNTIME,
        "item":{"implements":[format!("{}#example.v1",names::CORE_PACKAGE)],"command":command},
        "identity":identity()
    })
}

pub fn call(name: &str, arguments: Value, config: Value) -> CallToolRequestParams {
    serde_json::from_value(json!({
        "name":name,
        "arguments":arguments,
        "_meta":{
            names::key("operation"):format!("{}#{name}",names::CORE_PACKAGE),names::key("object"):"p",
            names::key("config"):config,
            names::key("revision"):"r1",
            "io.modelcontextprotocol/clientCapabilities":{"extensions":{names::extension():{"revision":"v0"}}}
        }
    }))
    .unwrap()
}

pub fn text(result: &CallToolResult) -> String {
    serde_json::to_value(result).unwrap()["content"][0]["text"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

pub fn outcome(result: &CallToolResult) -> String {
    serde_json::to_value(result).unwrap()["_meta"][names::key("outcome")]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

/// A provider served through the kit, as the program serves it, to an MCP client.
pub struct Served {
    pub client: RunningService<RoleClient, ()>,
    task: tokio::task::JoinHandle<runtime_provider_kit::Result<()>>,
}

// Only used by tests that must fail before a channel opens. No real credential is needed.
struct NoChannel;
#[async_trait::async_trait]
impl runtime_provider_kit::Gate for NoChannel {
    const VERIFY_CREDENTIALS: bool = false;
    async fn open(
        &self,
        _: runtime_provider_kit::Channel,
        _: &runtime_provider_kit::Identity,
        _: &tokio_util::sync::CancellationToken,
    ) -> runtime_provider_kit::Result<Arc<dyn runtime_provider_kit::GateHandle>> {
        panic!("a rejected command reached the gate")
    }
}
impl Served {
    pub async fn new<B: RuntimeBackend>(backend: Arc<B>, ledger: Arc<Ledger>) -> Self {
        let options = Options {
            max_lifetime: Duration::from_secs(600),
            drain_interval: Duration::from_secs(1),
        };
        let gate = Arc::new(NoChannel);
        let server = RuntimeServer::new(backend, ledger, gate, options)
            .await
            .expect("the provider serves");
        let (client, transport) = tokio::io::duplex(65536);
        let task = tokio::spawn(async move { server.serve_transport(transport).await });
        let client = ().serve(client).await.unwrap();
        Self { client, task }
    }

    pub async fn call(&self, name: &str, arguments: Value, config: Value) -> CallToolResult {
        self.client
            .call_tool(call(name, arguments, config))
            .await
            .unwrap()
    }

    pub async fn finish(self) {
        let _ = self.shutdown().await;
    }

    pub async fn shutdown(self) -> runtime_provider_kit::Result<()> {
        self.client.cancel().await.unwrap();
        tokio::time::timeout(Duration::from_secs(30), self.task)
            .await
            .expect("the provider shut down")
            .unwrap()
    }
}
