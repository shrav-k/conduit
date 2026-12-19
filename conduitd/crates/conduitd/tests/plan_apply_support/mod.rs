pub mod cli;
// Support modules remain usable without a declaration in their including test.
#[allow(clippy::duplicate_mod)]
#[path = "../wait_support/mod.rs"]
mod wait_support;

use crate::package_target::package_target_dir;
use conduitd::{Config, Execution, Executor, RunIdentity, Shell, boundary, runner::Runner, server};
#[allow(clippy::duplicate_mod)]
#[path = "../conduitd_support/mod.rs"]
mod installation;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    net::{Ipv4Addr, TcpListener},
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex, Weak},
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

    fn selected(&self, subject: &Value) -> conduitd::Result<(bool, bool)> {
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
    ) -> conduitd::Result<Execution> {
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

    fn dispatch(&self, intent: &Value) -> conduitd::Result<Execution> {
        if self.agent(&intent["target"]) {
            self.runner.dispatch(intent)
        } else {
            self.filesystem.dispatch(intent)
        }
    }

    fn refresh_tools_and_call(&self, intent: &Value) -> conduitd::Result<Execution> {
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
    ) -> conduitd::Result<Execution> {
        let subject = intent["subject"].as_str().unwrap_or("");
        let mut runs = self.runs.lock().unwrap();
        let mut report = match intent["operation"]
            .as_str()
            .and_then(|op| op.rsplit('#').next())
        {
            Some("start-instance.v1")
                if intent["inputs"]["item"]["package"]["identifier"] == FILESYSTEM =>
            {
                runs.insert(subject.into());
                json!({"kind":"start-instance","outcome":"succeeded"})
            }
            Some("inspect-instance.v1") => {
                json!({"kind":"inspect-instance","state":if runs.contains(subject) {"running"} else {"gone"}})
            }
            Some("stop-instance.v1") if runs.remove(subject) => {
                json!({"kind":"stop-instance","outcome":"succeeded"})
            }
            _ => return Ok(Execution::Missing),
        };
        for key in ["instance", "object", "machine"] {
            report[key] = intent["inputs"][key].clone();
        }
        Ok(Execution::SetupReport(report))
    }

    fn dispatch(&self, intent: &Value) -> conduitd::Result<Execution> {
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

    fn refresh_tools_and_call(&self, intent: &Value) -> conduitd::Result<Execution> {
        self.dispatch(intent)
    }
}

pub struct Controller {
    shutdown: CancellationToken,
    server: JoinHandle<conduitd::Result<()>>,
    _runner: OwnedRunner,
    _store: tempfile::TempDir,
    shell: Arc<Shell>,
}

impl Controller {
    pub fn directory(&self) -> PathBuf {
        self._store.path().join("store")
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
        conduitd::install_crypto_provider();
        conduitd::client_api::fixture::via_program(env!("CARGO_BIN_EXE_fixture-installation"));
        let store = tempfile::tempdir_in(conduitd::store_checks::socket_root()).unwrap();
        let directory = store.path().join("store");
        let reserved = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let endpoint = format!("http://{}/mcp", reserved.local_addr().unwrap());
        let init = installation::command(&directory, "init", &["--url", &endpoint])
            .output()
            .unwrap();
        assert!(
            init.status.success(),
            "{}",
            String::from_utf8_lossy(&init.stderr)
        );
        assert_eq!(installation::first_reply(&init.stdout)["started"], true);
        let shell = Arc::new(
            Shell::open_with_role(
                &directory,
                boundary::context(&repository()).unwrap(),
                Config {
                    controller_url: endpoint.clone(),
                    initialize_timeout: wait_support::HANG,
                    call_timeout: wait_support::HANG,
                    ..Config::default()
                },
                Some(&store.path().join("config")),
            )
            .unwrap(),
        );
        let shutdown = CancellationToken::new();
        let runner = OwnedRunner(Some(
            Runner::for_test(&shell, PathBuf::from(env!("CARGO_BIN_EXE_conduit"))).unwrap(),
        ));
        let programs = tokio::task::spawn_blocking(scripted_agents).await.unwrap();
        let executor = Arc::new(server::ServingExecutor::new(Arc::new(ReplayExecutor {
            runner: runner.0.as_ref().unwrap().executor(),
            filesystem: Filesystem::default(),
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
        Self {
            shutdown,
            server,
            _runner: runner,
            _store: store,
            shell,
        }
    }

    pub async fn call(&self, tool: &str, arguments: Value, key: Option<&str>) -> Value {
        let mut command = tokio::process::Command::new(env!("CARGO_BIN_EXE_fixture-installation"));
        command
            .args(["call", "--store"])
            .arg(self.directory())
            .arg(tool)
            .arg(arguments.to_string())
            .env("HOME", self._store.path())
            .env("CONDUIT_CONFIG_DIR", self._store.path().join("config"))
            .kill_on_drop(true);
        if let Some(key) = key {
            command.args(["--idempotency-key", key]);
        }
        let output = wait_support::future(
            &format!("{tool} reply"),
            wait_support::HANG,
            command.output(),
        )
        .await
        .unwrap();
        serde_json::from_slice(&output.stdout)
            .unwrap_or_else(|_| panic!("{tool}: {}", String::from_utf8_lossy(&output.stderr)))
    }

    pub async fn close(self) {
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
