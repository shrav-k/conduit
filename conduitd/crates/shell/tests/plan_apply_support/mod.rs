pub mod cli;
// Support modules remain usable without a declaration in their including test.
#[allow(clippy::duplicate_mod)]
#[path = "../wait_support/mod.rs"]
mod wait_support;

use crate::package_target::package_target_dir;
use conduit_shell::{
    Config, Execution, Executor, MissingExecutor, RunIdentity, Shell, boundary, runner::Runner,
    server,
};
use rmcp::{
    RoleClient, ServiceExt,
    model::CallToolRequestParams,
    service::{RunningService, ServiceError},
    transport::{
        StreamableHttpClientTransport, streamable_http_client::StreamableHttpClientTransportConfig,
    },
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    net::{Ipv4Addr, TcpListener},
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, Ordering},
    },
};
use tokio::{sync::oneshot, task::JoinHandle};
use tokio_util::sync::CancellationToken;

const META: &str = "io.github.shrav-k.conduit/";

const FILESYSTEM: &str = "@modelcontextprotocol/server-filesystem";

pub fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

#[derive(Default)]
struct Filesystem {
    runs: Mutex<BTreeSet<String>>,
    fail_setup: Arc<AtomicBool>,
}

struct AgentPrograms {
    wrapper: PathBuf,
    client: PathBuf,
}

fn scripted_agents() -> BTreeMap<&'static str, AgentPrograms> {
    ["claude-code", "codex"]
        .into_iter()
        .map(|kind| {
            let name = format!("agent-{kind}");
            let directory = repository().join("packages").join(&name);
            let output = Command::new("cargo")
                .current_dir(&directory)
                .envs(package_target_dir(&directory).map(|dir| ("CARGO_TARGET_DIR", dir)))
                .args([
                    "build",
                    "--offline",
                    "--locked",
                    "--release",
                    "--bin",
                    &name,
                    "--bin",
                    "scripted-client",
                    "--message-format=json",
                ])
                .output()
                .expect("could not build scripted Agent");
            assert!(
                output.status.success(),
                "offline scripted Agent build failed for {kind}"
            );
            let artifacts: BTreeMap<_, _> = output
                .stdout
                .split(|byte| *byte == b'\n')
                .filter_map(|line| serde_json::from_slice::<Value>(line).ok())
                .filter_map(|line| {
                    (line["reason"] == "compiler-artifact")
                        .then(|| {
                            Some((
                                line["target"]["name"].as_str()?.to_owned(),
                                PathBuf::from(line["executable"].as_str()?),
                            ))
                        })
                        .flatten()
                })
                .collect();
            (
                kind,
                AgentPrograms {
                    wrapper: artifacts[&name].clone(),
                    client: artifacts["scripted-client"].clone(),
                },
            )
        })
        .collect()
}

struct ReplayExecutor {
    filesystem: Filesystem,
    runner: Arc<dyn Executor>,
    programs: BTreeMap<&'static str, AgentPrograms>,
    agents: Mutex<BTreeSet<String>>,
    shell: Weak<Shell>,
}

impl ReplayExecutor {
    fn agent(&self, id: &Value) -> bool {
        self.agents
            .lock()
            .unwrap()
            .contains(id.as_str().unwrap_or(""))
    }

    fn selected(&self, subject: &Value) -> conduit_shell::Result<(bool, bool)> {
        let shell = self.shell.upgrade().ok_or("replay shell stopped")?;
        let state = shell.state()?;
        let items = state
            .objects
            .iter()
            .find(|object| object["id"] == *subject)
            .and_then(|object| object["resolved_implementations"].as_object());
        let Some(items) = items else {
            return Ok((false, false));
        };
        Ok((
            items
                .values()
                .any(|selection| selection["item"]["command"][0] == "s1-scripted-agent"),
            items
                .values()
                .any(|selection| selection["item"]["package"]["identifier"] == FILESYSTEM),
        ))
    }
}

impl Executor for ReplayExecutor {
    fn builtin_runner(
        &self,
        intent: &Value,
        identity: Option<&RunIdentity>,
    ) -> conduit_shell::Result<Execution> {
        let command = &intent["inputs"]["item"]["command"];
        if command[0] == "s1-scripted-agent" {
            let program = self
                .programs
                .get(command[1].as_str().unwrap_or(""))
                .ok_or("unknown scripted Agent fixture command")?;
            let mut intent = intent.clone();
            intent["inputs"]["item"]["command"] =
                json!([program.wrapper, "--client-program", program.client]);
            self.agents
                .lock()
                .unwrap()
                .insert(intent["subject"].as_str().unwrap().into());
            self.runner.builtin_runner(&intent, identity)
        } else if self.agent(&intent["subject"]) {
            self.runner.builtin_runner(intent, identity)
        } else {
            let (agent, filesystem) = self.selected(&intent["subject"])?;
            if agent {
                self.runner.builtin_runner(intent, identity)
            } else if filesystem {
                self.filesystem.builtin_runner(intent, identity)
            } else {
                Ok(Execution::Missing)
            }
        }
    }

    fn dispatch(&self, intent: &Value) -> conduit_shell::Result<Execution> {
        if intent["implementation"]["selection"] == "example.org/conformance/value-cli#setup-probe"
        {
            let result = if intent["call"]["method"] == "server/discover" {
                json!({"capabilities":{"extensions":{format!("{META}implementation-interface"): {"revision":"v0"}}}})
            } else {
                let failed = self.filesystem.fail_setup.swap(false, Ordering::SeqCst);
                json!({"isError":failed,"content":[],"_meta":{format!("{META}outcome"):if failed {"failed"} else {"succeeded"}}})
            };
            return Ok(Execution::Complete(
                json!({"kind":"result","result":result}),
            ));
        }
        if self.agent(&intent["target"]) {
            self.runner.dispatch(intent)
        } else {
            self.filesystem.dispatch(intent)
        }
    }

    fn refresh_tools_and_call(&self, intent: &Value) -> conduit_shell::Result<Execution> {
        if self.agent(&intent["target"]) {
            self.runner.refresh_tools_and_call(intent)
        } else {
            self.filesystem.refresh_tools_and_call(intent)
        }
    }
}

struct OwnedRunner(Option<Runner>);

impl Drop for OwnedRunner {
    fn drop(&mut self) {
        let runner = self.0.take();
        std::thread::spawn(move || drop(runner)).join().unwrap();
    }
}

impl Executor for Filesystem {
    fn builtin_runner(
        &self,
        intent: &Value,
        _: Option<&RunIdentity>,
    ) -> conduit_shell::Result<Execution> {
        let subject = intent["subject"].as_str().unwrap_or("");
        let mut runs = self.runs.lock().unwrap();
        let report = match intent["operation"]
            .as_str()
            .and_then(|op| op.rsplit('#').next())
        {
            Some("run.v1") if intent["inputs"]["item"]["package"]["identifier"] == FILESYSTEM => {
                if self.fail_setup.swap(false, Ordering::SeqCst) {
                    return Ok(Execution::SetupReport(
                        json!({"kind":"run","outcome":"failed"}),
                    ));
                }
                runs.insert(subject.into());
                json!({"kind":"run","outcome":"succeeded"})
            }
            Some("inspect-run.v1") => {
                json!({"kind":"inspect-run","state":if runs.contains(subject) {"running"} else {"stopped"}})
            }
            Some("stop.v1") if runs.remove(subject) => json!({"kind":"stop","outcome":"succeeded"}),
            _ => return Ok(Execution::Missing),
        };
        Ok(Execution::SetupReport(report))
    }

    fn dispatch(&self, intent: &Value) -> conduit_shell::Result<Execution> {
        if !self
            .runs
            .lock()
            .unwrap()
            .contains(intent["target"].as_str().unwrap_or(""))
        {
            return Ok(Execution::Missing);
        }
        let result = match intent["call"]["method"].as_str() {
            Some("server/discover") => json!({"capabilities":{"extensions":
                intent["call"]["params"]["_meta"]["io.modelcontextprotocol/clientCapabilities"]["extensions"]}}),
            Some("tools/list") => {
                json!({"tools":(["read_file","write_file","list_directory"].map(|name| {
                    json!({"name":name,"inputSchema":{"type":"object"}})
                }))})
            }
            _ => return Ok(Execution::Missing),
        };
        Ok(Execution::Complete(
            json!({"kind":"result","result":result}),
        ))
    }

    fn refresh_tools_and_call(&self, intent: &Value) -> conduit_shell::Result<Execution> {
        self.dispatch(intent)
    }
}

pub struct Engine {
    root: RunningService<RoleClient, ()>,
    shutdown: CancellationToken,
    server: JoinHandle<conduit_shell::Result<()>>,
    _runner: OwnedRunner,
    _store: tempfile::TempDir,
    fail_setup: Arc<AtomicBool>,
    shell: Arc<Shell>,
}

impl Engine {
    pub fn directory(&self) -> PathBuf {
        self._store.path().join("store")
    }

    pub fn fail_next_setup(&self) {
        self.fail_setup.store(true, Ordering::SeqCst);
    }

    pub fn write_requests(&self) -> usize {
        self.shell
            .state()
            .unwrap()
            .records
            .iter()
            .filter(|record| {
                record["type"] == "access-decision"
                    && record["data"]["operation"]
                        .as_str()
                        .is_some_and(|operation| {
                            !operation.ends_with("#list.v1") && !operation.ends_with("#inspect.v1")
                        })
            })
            .count()
    }

    pub async fn start() -> Self {
        conduit_shell::install_crypto_provider();
        let store = tempfile::tempdir().unwrap();
        let directory = store.path().join("store");
        let reserved = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let endpoint = format!("http://{}/mcp", reserved.local_addr().unwrap());
        let shell = Arc::new(
            Shell::open(
                &directory,
                boundary::context(&repository()).unwrap(),
                Config {
                    engine_url: endpoint.clone(),
                    initialize_timeout: wait_support::HANG,
                    call_timeout: wait_support::HANG,
                    ..Config::default()
                },
            )
            .unwrap(),
        );
        let host = "plan-apply-fixture";
        let start = shell.submit(
            json!({"kind":"first-start","machine":{"hostname":host,"labels":{"kubernetes.io/hostname":host,"kubernetes.io/os":"linux","kubernetes.io/arch":"amd64"},"state":"reachable"}}),
            &MissingExecutor,
        ).unwrap();
        assert_eq!(start["started"], true, "first start refused");
        let id = shell
            .state()
            .unwrap()
            .objects
            .iter()
            .find(|object| {
                object["kind"] == "Interface"
                    && object["name"] == "root"
                    && object.get("spec").is_none()
            })
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned();
        shell
            .issue_client_token(&id)
            .expect("could not provision temporary root client");
        let shutdown = CancellationToken::new();
        let runner = OwnedRunner(Some(
            Runner::new(&shell, PathBuf::from(env!("CARGO_BIN_EXE_conduit"))).unwrap(),
        ));
        let programs = tokio::task::spawn_blocking(scripted_agents).await.unwrap();
        let fail_setup = Arc::new(AtomicBool::new(false));
        let executor = Arc::new(server::ServingExecutor::new(Arc::new(ReplayExecutor {
            runner: runner.0.as_ref().unwrap().executor(),
            filesystem: Filesystem {
                fail_setup: fail_setup.clone(),
                ..Filesystem::default()
            },
            agents: Mutex::default(),
            shell: Arc::downgrade(&shell),
            programs,
        })));
        let completion: Arc<dyn Executor> = executor.clone();
        runner
            .0
            .as_ref()
            .unwrap()
            .set_completion_executor(Arc::downgrade(&completion));
        let (ready, started) = oneshot::channel();
        let stop = shutdown.clone();
        drop(reserved);
        let server = tokio::spawn(server::serve_with_ready(
            shell.clone(),
            executor,
            stop,
            move || {
                let _ = ready.send(());
            },
        ));
        wait_support::future("server readiness", wait_support::HANG, started)
            .await
            .expect("server could not serve");
        let root = wait_support::future(
            "root MCP initialization",
            wait_support::HANG,
            ().serve(StreamableHttpClientTransport::with_client(
                reqwest::Client::builder()
                    .no_proxy()
                    .retry(reqwest::retry::never())
                    .build()
                    .unwrap(),
                StreamableHttpClientTransportConfig::with_uri(endpoint)
                    .auth_header(
                        fs::read_to_string(directory.join("client-tokens").join(id))
                            .expect("temporary root client unavailable"),
                    )
                    .reinit_on_expired_session(false),
            )),
        )
        .await
        .unwrap_or_else(|_| panic!("root MCP initialization failed"));
        Self {
            root,
            shutdown,
            server,
            _runner: runner,
            _store: store,
            fail_setup,
            shell,
        }
    }

    pub async fn call(&self, tool: &str, arguments: Value, key: Option<&str>) -> Value {
        let mut request = CallToolRequestParams::new(tool.to_owned())
            .with_arguments(arguments.as_object().unwrap().clone());
        if let Some(key) = key {
            request.meta = Some(
                serde_json::from_value(json!({
                    format!("{META}idempotencyKey"):key,
                    "io.modelcontextprotocol/clientCapabilities":{"extensions":{
                        format!("{META}implementation-interface"):{"revision":"v0"}
                    }}
                }))
                .unwrap(),
            );
        }
        match wait_support::future(
            &format!("{tool} reply"),
            wait_support::HANG,
            self.root.call_tool(request),
        )
        .await
        {
            Ok(result) => serde_json::to_value(result).unwrap(),
            Err(ServiceError::McpError(error)) => json!({"protocolError":error}),
            Err(_) => panic!("{tool}: transport failed"),
        }
    }

    pub async fn close(self) {
        let _ = self.root.cancel().await;
        self.shutdown.cancel();
        wait_support::future("server task end", wait_support::HANG, self.server)
            .await
            .unwrap()
            .expect("server failed");
    }
}

pub fn result(raw: &Value) -> Value {
    let mut result = raw
        .get("structuredContent")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    for key in ["invocation", "pendingAction"] {
        if let Some(value) = raw["_meta"].get(format!("{META}{key}")) {
            result.insert(key.into(), value.clone());
        }
    }
    let outcome = raw["_meta"]
        .get(format!("{META}outcome"))
        .or_else(|| raw["_meta"].get(format!("{META}reason")))
        .or_else(|| raw["protocolError"]["data"].get(format!("{META}reason")));
    result.insert("outcome".into(), outcome.cloned().unwrap_or(Value::Null));
    if let Some(value) = raw["protocolError"]["data"].get("diagnostics") {
        result.insert("diagnostics".into(), value.clone());
    }
    Value::Object(result)
}
