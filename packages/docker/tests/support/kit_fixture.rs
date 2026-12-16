//! Installed only by the role integration test. No Docker socket or workload process.
//! The transport, gate, recipient validation and restart ledger are the production ones.
use async_trait::async_trait;
use runtime_provider_kit::{
    gate::{GateConfig, TlsGate},
    *,
};
use serde_json::{Value, json};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio_util::sync::CancellationToken;

#[derive(Default)]
struct Fixture(Mutex<Option<RunRecord>>);
impl Fixture {
    fn target(c: &CallContext, o: &str) -> RunRecord {
        RunRecord {
            object: o.into(),
            context: c.clone(),
            state: RunState::Running,
            owed_stop: false,
        }
    }
}
#[async_trait]
impl RuntimeBackend for Fixture {
    type Staged = ();
    fn declaration(&self) -> Declaration {
        Declaration {
            command: true,
            packaged_programs: false,
            registry_types: vec![],
            transports: vec![],
            machines: vec![MachineSelector {
                hostname: None,
                labels: Default::default(),
            }],
        }
    }
    async fn inventory(&self) -> Result<Vec<RunRecord>> {
        Ok(self.0.lock().unwrap().iter().cloned().collect())
    }
    async fn stage(&self, c: &CallContext, input: &RunInput, _: &CancellationToken) -> Result<()> {
        if c.runtime_identity != "synthetic"
            || c.config["maxLifetime"] != 600
            || !input.environment.is_empty()
            || input.item["command"][0] != "/usr/bin/python3"
        {
            return Err(Unavailable);
        }
        Ok(())
    }
    async fn start(
        &self,
        c: &CallContext,
        o: &str,
        _: (),
        _: &CancellationToken,
        _: Duration,
    ) -> std::result::Result<Channel, StartFailed> {
        if c.runtime_identity != "synthetic" {
            return Err(Unavailable.into());
        }
        *self.0.lock().unwrap() = Some(Self::target(c, o));
        let (client, workload) = tokio::io::duplex(65536);
        tokio::spawn(async move {
            let mut lines = BufReader::new(workload);
            loop {
                let mut line = String::new();
                if !matches!(lines.read_line(&mut line).await, Ok(1..)) {
                    break;
                }
                let Ok(msg) = serde_json::from_str::<Value>(&line) else {
                    break;
                };
                if msg.get("id").is_none() {
                    continue;
                }
                let result = match msg["method"].as_str() {
                    Some("initialize") => {
                        json!({"protocolVersion":msg["params"]["protocolVersion"],"serverInfo":{"name":"fixture","version":"1"},"capabilities":{"tools":{}}})
                    }
                    Some("tools/call") if msg["params"]["name"] == "ping.v1" => {
                        json!({"content":[],"structuredContent":{"ping":true}})
                    }
                    _ => json!({}),
                };
                let answer = json!({"jsonrpc":"2.0","id":msg["id"],"result":result});
                if lines
                    .get_mut()
                    .write_all(format!("{answer}\n").as_bytes())
                    .await
                    .is_err()
                {
                    break;
                }
            }
        });
        Ok(Box::new(client))
    }
    async fn deliver(&self, _: &mut Channel, identity: &Identity) -> Result<()> {
        if !identity.files.keys().map(String::as_str).eq([
            "ca.crt",
            "controller-id",
            "jwks.json",
            "token",
        ]) {
            return Err(Unavailable);
        }
        Ok(())
    }
    async fn observe(&self, c: &CallContext, o: &str) -> Result<Observation> {
        if c.runtime_identity != "synthetic" {
            return Err(Unavailable);
        }
        Ok(
            if self
                .0
                .lock()
                .unwrap()
                .as_ref()
                .is_some_and(|r| r.same_run(&Self::target(c, o)))
            {
                Observation {
                    presence: Cleanup::Present,
                    ..RunState::Running.into()
                }
            } else {
                Observation {
                    presence: Cleanup::Absent,
                    ..RunState::Stopped.into()
                }
            },
        )
    }
    async fn stop(&self, c: &CallContext, o: &str) -> Result<()> {
        if c.runtime_identity != "synthetic" {
            return Err(Unavailable);
        }
        self.0
            .lock()
            .unwrap()
            .take_if(|r| r.same_run(&Self::target(c, o)));
        Ok(())
    }
}
#[tokio::main(worker_threads = 2)]
async fn main() {
    if std::env::args().nth(1).as_deref() == Some("--mixed") {
        return mixed_provider().await;
    }
    let settings = docker::Settings::from_variables(|name| std::env::var_os(name)).unwrap();
    let ledger = Arc::new(docker::Ledger::open(&settings.home).unwrap());
    RuntimeServer::new(
        Arc::new(Fixture::default()),
        ledger,
        Arc::new(TlsGate::new(GateConfig::default())),
        Options {
            max_lifetime: settings.max_lifetime,
            drain_interval: Duration::from_secs(1),
        },
    )
    .await
    .unwrap()
    .serve_stdio()
    .await
    .unwrap();
}

// A package offering another capability must receive an ordinary authorized request
// over its supervised stream. This fixture accepts only discovery and that one tool.
async fn mixed_provider() {
    let mut input = BufReader::new(tokio::io::stdin()).lines();
    let mut output = tokio::io::stdout();
    let mut discovered = false;
    while let Ok(Some(line)) = input.next_line().await {
        let request: Value = serde_json::from_str(&line).unwrap();
        let Some(id) = request.get("id") else {
            continue;
        };
        let result = match request["method"].as_str() {
            Some("initialize") => {
                json!({"protocolVersion":"2026-07-28","capabilities":{"tools":{}},"serverInfo":{"name":"mixed","version":"1"}})
            }
            Some("server/discover") => {
                discovered = true;
                json!({"supportedVersions":["2026-07-28"],"capabilities":{"extensions":{names::extension():{"revision":"v0"}}}})
            }
            Some("tools/list") => {
                json!({"tools":[{"name":"health.v1","inputSchema":{"type":"object"}}]})
            }
            Some("tools/call") if discovered && request["params"]["name"] == "health.v1" => {
                let meta = &request["params"]["_meta"];
                assert!(
                    meta[names::key("operation")]
                        .as_str()
                        .unwrap()
                        .ends_with("#health.v1")
                );
                for key in ["invocation", "conduit", "caller", "object", "revision"] {
                    assert!(meta[names::key(key)].is_string());
                }
                json!({"content":[],"structuredContent":{"healthy":true},"_meta":{names::key("outcome"):"succeeded"},"isError":false})
            }
            _ => panic!("unexpected request on mixed provider"),
        };
        let answer = json!({"jsonrpc":"2.0","id":id,"result":result});
        output
            .write_all(format!("{answer}\n").as_bytes())
            .await
            .unwrap();
        output.flush().await.unwrap();
    }
}
