#[path = "provider_calls/blocks.rs"]
mod blocks;
#[allow(dead_code)]
#[path = "../src/fixtures.rs"]
mod fixtures;
#[path = "provider_calls/inspection.rs"]
mod inspection;
mod run_v2;
mod runtime_support;
mod wait_support;
use conduitd::{Config, Executor, MissingExecutor, Shell, boundary, runner::Runner};
use runtime_support::*;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    io::{BufRead, Write},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};
fn repository() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..")
}
fn id(shell: &Shell, name: &str) -> String {
    shell
        .state()
        .unwrap()
        .objects
        .iter()
        .find(|o| o["name"] == name && o.get("spec").is_none())
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .into()
}
fn invoke(shell: &Shell, executor: &dyn Executor, tool: &str, arguments: Value) -> Value {
    let ticket = shell.begin(json!({"kind":"invoke","request":{"identity":{"kind":"object","id":id(shell,"root")},"tool":tool,"arguments":arguments}}), executor).unwrap();
    deadline("invoke: invocation reply", || {
        ticket.try_reply().unwrap().is_some()
    });
    ticket.try_reply().unwrap().unwrap()
}
fn outcome(shell: &Shell, result: &Value) -> String {
    result["_meta"][format!("{}outcome", shell.context.meta_prefix)]
        .as_str()
        .unwrap_or("")
        .into()
}
#[track_caller]
fn deadline(what: &str, ready: impl FnMut() -> bool) {
    wait_support::until(what, wait_support::HANG, Duration::from_millis(10), ready);
}
fn log(path: &Path) -> Vec<Value> {
    fs::read_to_string(path.join("messages"))
        .unwrap_or_default()
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect()
}
struct Fixture {
    // Fields drop in order. Runner shutdown needs the live shell and store
    // to wait for the provider's process group and record its stop.
    runner: Runner,
    shell: Arc<Shell>,
    temp: tempfile::TempDir,
}
impl Fixture {
    fn new(mode: &str) -> Self {
        Self::with_initialize_timeout(mode, wait_support::HANG)
    }
    fn with_initialize_timeout(mode: &str, initialize_timeout: Duration) -> Self {
        Self::with_store(mode, initialize_timeout, false, |_, shell| shell)
    }
    fn with_store(
        mode: &str,
        initialize_timeout: Duration,
        run_v2: bool,
        prepare: impl FnOnce(&Path, Shell) -> Shell,
    ) -> Self {
        assert!(std::env::var_os("CARGO_MANIFEST_DIR").is_some());
        let temp = tempfile::tempdir().unwrap();
        fs::write(temp.path().join("mode"), mode).unwrap();
        let shell = Shell::open(
            &temp.path().join("store"),
            boundary::context(&repository()).unwrap(),
            Config {
                controller_https_url: if mode == "no-https" {
                    None
                } else {
                    Some("https://controller.test/mcp".into())
                },
                pass_environment: vec!["CARGO_MANIFEST_DIR".into()],
                call_timeout: if mode == "inspect-table" {
                    Duration::from_secs(3)
                } else {
                    wait_support::HANG
                },
                initialize_timeout,
                ..Config::default()
            },
        )
        .unwrap();
        shell.submit(json!({"kind":"first-start","machine":conduitd::local_machine(BTreeMap::new()).unwrap()}), &MissingExecutor).unwrap();
        let shell = Arc::new(prepare(temp.path(), shell));
        let run_v2_operation = format!("{}#run.v2", shell.context.core_package);
        let base = fixtures::cases().join("conventions/setup/review-relative-provider");
        let mut documents: Value =
            serde_json::from_slice(&fs::read(base.join("documents.json")).unwrap()).unwrap();
        for doc in documents.as_array_mut().unwrap() {
            if doc["metadata"]["name"] == "provider.v1" {
                doc["spec"]["schema"] = json!({"type":"object","properties":{"root":{"type":"string"}},"required":["root"]});
                if mode.starts_with("inspect-") {
                    // Retain outputs so this test can detect an invented state or leaked text.
                    doc["spec"]["records"] = json!({"outputs":true});
                }
                if run_v2 {
                    doc["spec"]["requires"] = json!([run_v2_operation]);
                    doc["spec"]["implementation"][&run_v2_operation] = json!("#provider-server");
                    doc["spec"]["records"] = json!({"inputs":true});
                }
            }
            if doc["metadata"]["name"] == "test.v1" {
                doc["spec"]["schema"] = json!({"type":"object","properties":{"binding":{"type":"string"}},"required":["binding"]});
            }
            if doc["metadata"]["name"] == "provider-template" {
                doc["spec"]["config"] = json!({"root":temp.path().to_str().unwrap()});
            }
            if doc["metadata"]["name"] == "agent" {
                doc["spec"]["config"] = json!({"binding":"own-only"});
            }
        }
        let api = documents[0]["apiVersion"].clone();
        documents.as_array_mut().unwrap().extend([
            json!({"apiVersion":api,"kind":"Conduit","metadata":{"name":"test-call"},"spec":{"protocol":"mcp","operations":["#ping.v1"]}}),
            json!({"apiVersion":api,"kind":"Conduit","metadata":{"name":"runtime-test"},"from":"test-call","consumer":{"kind":"Interface","name":"root"},"target":{"kind":"Agent","name":"a"}}),
        ]);
        let mut manifest = boundary::value(&base.join("manifest.json")).unwrap();
        if run_v2 {
            manifest["implementations"]["provider-server"]["implements"]
                .as_array_mut()
                .unwrap()
                .push(json!(run_v2_operation));
        }
        manifest["implementations"]["provider-server"]["command"] = json!([
            std::env::current_exe().unwrap().to_str().unwrap(),
            "--exact",
            "scripted_runtime_provider",
            "--ignored",
            "--nocapture"
        ]);
        manifest["implementations"]["provider-server"]["environment"] =
            json!({"TEST_PROVIDER_DIR":"/root"});
        manifest["implementations"]["relative"]["command"] = json!(["/unused-test-program"]);
        manifest["implementations"]["relative"]["environment"] = json!({"VISIBLE":"/binding"});
        let state = shell.state().unwrap();
        let root = id(&shell, "root");
        let route = state
            .objects
            .iter()
            .find(|o| o["local_name"] == "management" && o["consumer"] == root)
            .unwrap();
        let reply = shell.submit(json!({"kind":"register-project","snapshots":[],"builtin":shell.context.builtin,
            "project":{"manifest":manifest,"documents":documents,"directory":null},
            "request":{"sender":root,"caller":root,"conduit":route["id"],"target":route["target"],"operation":format!("{}#register.v1",shell.context.core_package)}}), &MissingExecutor).unwrap();
        assert_eq!(reply["accepted"], true, "{reply}");
        let runner =
            Runner::for_test(&shell, PathBuf::from(env!("CARGO_BIN_EXE_conduit"))).unwrap();
        let reply = invoke(
            &shell,
            &runner,
            "core.set-up.v1",
            json!({"object":{"kind":"Resource","name":"provider"}}),
        );
        assert_eq!(
            outcome(&shell, &reply),
            "succeeded",
            "{reply}; {:?}",
            runner.diagnostics()
        );
        let reply = invoke(
            &shell,
            &runner,
            "management.set-up.v1",
            json!({"object":{"kind":"Fleet","name":"s1"}}),
        );
        assert_eq!(outcome(&shell, &reply), "succeeded", "{reply}");
        let reply = invoke(
            &shell,
            &runner,
            "access.open.v1",
            json!({"conduit":"runtime-test"}),
        );
        assert_eq!(outcome(&shell, &reply), "succeeded", "{reply}");
        Self {
            temp,
            shell,
            runner,
        }
    }
    fn setup(&self) -> Value {
        invoke(
            &self.shell,
            &self.runner,
            "s1.set-up.v1",
            json!({"object":{"kind":"Agent","name":"a"}}),
        )
    }
    fn call(&self) -> Value {
        invoke(&self.shell, &self.runner, "runtime-test.ping.v1", json!({}))
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
struct InspectionReply {
    response: Option<Value>,
    eof: bool,
}

#[test]
#[ignore = "stdio runtime provider fixture; spawned by provider tests"]
fn scripted_runtime_provider() {
    assert!(
        std::env::var(&conduit_controller::run_variables()["isolationVariable"]).as_deref()
            == Ok("none")
    );
    conduitd::install_crypto_provider();
    let directory = PathBuf::from(std::env::var_os("TEST_PROVIDER_DIR").unwrap());
    // The parent writes the sequence after starting the provider, before the first inspection.
    let mut replies = std::cell::LazyCell::new(|| {
        let bytes = fs::read(directory.join("replies")).unwrap();
        serde_json::from_slice::<Vec<InspectionReply>>(&bytes)
            .unwrap()
            .into_iter()
    });
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let prefix = "io.github.shrav-k.conduit/";
    let mut gate: Option<Gate> = None;
    let mut last_auth: Option<(String, String, Value)> = None;
    let mut last_gate_options: Option<GateOptions> = None;
    // Keep a discarded or retired synthetic leaf in this double alone to
    // model a listener replaying it. Never log either key or fingerprint.
    let mut other_start: Option<GateOptions> = None;
    for line in std::io::stdin().lock().lines() {
        let Ok(value) = serde_json::from_str::<Value>(&line.unwrap()) else {
            continue;
        };
        let mode = fs::read_to_string(directory.join("mode")).unwrap();
        if mode == "ended-session"
            && let Some(gate) = &gate
        {
            gate.ended.store(true, std::sync::atomic::Ordering::SeqCst);
        }

        let method = value["method"].as_str().unwrap_or("");
        let mut recorded = value.clone();
        if method == "tools/call"
            && matches!(value["params"]["name"].as_str(), Some("run.v1" | "run.v2"))
        {
            let identity = &value["params"]["arguments"]["identity"];
            let files = identity["files"].as_object().unwrap();
            let expected = [
                "ca.crt",
                "jwks.json",
                "controller-id",
                "token",
                "tls.crt",
                "tls.key",
            ];
            assert!(files.len() == 6 && expected.iter().all(|n| files.contains_key(*n)));
            assert!(identity["environment"]["CONDUIT_URL"] == "https://controller.test/mcp");
            assert!(identity["environment"].as_object().unwrap().len() == 2);
            let token = files["token"].as_str().unwrap();
            use base64::Engine;
            let claims: Value = serde_json::from_slice(
                &base64::engine::general_purpose::URL_SAFE_NO_PAD
                    .decode(token.split('.').nth(1).unwrap())
                    .unwrap(),
            )
            .unwrap();
            let object = claims["sub"].as_str().unwrap().to_owned();
            let (cert, key) = if mode == "self-signed" {
                TestAuthority::self_signed(&object)
            } else {
                (
                    files["tls.crt"].as_str().unwrap().into(),
                    files["tls.key"].as_str().unwrap().into(),
                )
            };
            last_auth = Some((
                files["controller-id"].as_str().unwrap().into(),
                object,
                serde_json::from_str(files["jwks.json"].as_str().unwrap()).unwrap(),
            ));
            let options = GateOptions {
                cert,
                key,
                client_root: None,
                auth: last_auth.clone(),
                redirect: None,
                sse: true,
                count_file: Some(directory.join("gate-count")),
                get_events: false,
                delay_first: false,
                block_initialize: mode == "blocked-initialize",
                prime_events: false,
                hold_initialize_body: false,
            };
            if let Some(previous) = &last_gate_options {
                assert!(previous.cert != options.cert && previous.key != options.key);
            }
            if mode == "repeat" {
                other_start = Some(options);
            } else {
                let address = if mode == "replace" {
                    let old = gate.take().unwrap();
                    let port = url::Url::parse(&old.url).unwrap().port().unwrap();
                    runtime.block_on(old.shutdown());
                    (std::net::Ipv4Addr::LOCALHOST, port).into()
                } else {
                    "127.0.0.1:0".parse().unwrap()
                };
                other_start = last_gate_options.replace(options.clone());
                gate = Some(runtime.block_on(Gate::start_on(options, address, false)));
            }
            recorded["params"]["arguments"]["identity"]["environment"] = json!(
                identity["environment"]
                    .as_object()
                    .unwrap()
                    .keys()
                    .map(|name| (name.clone(), "redacted"))
                    .collect::<BTreeMap<_, _>>()
            );
            recorded["params"]["arguments"]["identity"]["files"] = json!(
                expected
                    .into_iter()
                    .map(|n| (n, "redacted"))
                    .collect::<BTreeMap<_, _>>()
            );
        }
        let mut log = fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(directory.join("messages"))
            .unwrap();
        writeln!(log, "{recorded}").unwrap();
        let result = match method {
            "initialize" => {
                json!({"protocolVersion":value["params"]["protocolVersion"],"serverInfo":{"name":"provider-test","version":"1"},"capabilities":{"tools":{}}})
            }
            "server/discover" => {
                json!({"supportedVersions":["2026-07-28"],"serverInfo":{"name":"provider-test","version":"1"},"capabilities":{"extensions":if mode == "no-extension" { json!({}) } else { json!({format!("{prefix}implementation-interface"):{"revision":"v0"}}) }}})
            }
            "tools/call" => {
                let name = value["params"]["name"].as_str().unwrap();
                if name == "inspect-run.v1" && mode == "inspect-table" {
                    // Log Silent before its timeout, but take its reply only after
                    // the parent has selected Lost. A mutable script would now give us EOF.
                    let hold = directory.join("hold-inspection");
                    deadline("parent selected the next inspection", || {
                        !hold.try_exists().unwrap()
                    });
                    let row = replies
                        .next()
                        .expect("inspection beyond the scripted replies");
                    if let Some(mut response) = row.response {
                        if response.get("id").is_none() {
                            response["id"] = value["id"].clone();
                        }
                        println!("{response}");
                        std::io::stdout().flush().unwrap();
                    }
                    if row.eof {
                        std::process::exit(0);
                    }
                    continue;
                }
                let mut outputs = json!({});
                let mut stated = "succeeded";
                let mut error = false;
                if name == "inspect-run.v1" && mode.starts_with("inspect-")
                    || matches!(
                        (name, mode.as_str()),
                        ("stop.v1", "stop-missing-capability")
                            | ("run.v1", "run-missing-capability")
                    )
                {
                    let mode = if name == "inspect-run.v1" {
                        mode.as_str()
                    } else {
                        "inspect-missing-capability"
                    };
                    let mut response = inspection::answer(mode, prefix, false);
                    response["jsonrpc"] = json!("2.0");
                    response["id"] = value["id"].clone();
                    println!("{response}");
                    std::io::stdout().flush().unwrap();
                    continue;
                }
                match name {
                    "inspect-run.v1" => {
                        if matches!(mode.as_str(), "relocate" | "replay") {
                            let mut options = if mode == "replay" {
                                other_start.clone().unwrap()
                            } else {
                                last_gate_options.clone().unwrap()
                            };
                            options.count_file = Some(directory.join(format!("{mode}-count")));
                            gate = Some(runtime.block_on(Gate::start(options)));
                        }
                        if matches!(mode.as_str(), "reused-unproved" | "failed-mcp-initialize") {
                            let old = gate.take().unwrap();
                            let url = url::Url::parse(&old.url).unwrap();
                            let previous_address =
                                (std::net::Ipv4Addr::LOCALHOST, url.port().unwrap()).into();
                            runtime.block_on(old.shutdown());
                            let mut options = last_gate_options.clone().unwrap();
                            options.count_file = Some(directory.join("replacement-count"));
                            let fail_initialize = mode == "failed-mcp-initialize";
                            let address = if fail_initialize {
                                "127.0.0.1:0".parse().unwrap()
                            } else {
                                (options.cert, options.key) =
                                    TestAuthority::self_signed(&last_auth.as_ref().unwrap().1);
                                previous_address
                            };
                            gate = Some(runtime.block_on(Gate::start_on(
                                options,
                                address,
                                fail_initialize,
                            )));
                        }
                        if mode == "bad-inspect" {
                            let (cert, key) =
                                TestAuthority::self_signed(&last_auth.as_ref().unwrap().1);
                            gate = Some(runtime.block_on(Gate::start(GateOptions {
                                cert,
                                key,
                                client_root: None,
                                auth: last_auth.clone(),
                                redirect: None,
                                sse: true,
                                count_file: Some(directory.join("bad-gate-count")),
                                get_events: false,
                                delay_first: false,
                                block_initialize: false,
                                prime_events: false,
                                hold_initialize_body: false,
                            })));
                        }
                        if mode == "orphan" {
                            let url = fs::read_to_string(directory.join("orphan-url")).unwrap();
                            outputs = json!({"state":"running","url":url});
                        } else if mode == "cached" {
                            outputs = json!({"state":"running"});
                        } else if let Some(gate) = &gate {
                            outputs = json!({"state":"running","url":gate.url});
                        } else {
                            outputs = json!({"state":"stopped"});
                        }
                    }
                    "run.v1" | "run.v2" => {
                        outputs = json!({"url":gate.as_ref().unwrap().url});
                        if mode == "failed" || mode == "unknown" {
                            stated = if mode == "failed" {
                                "failed"
                            } else {
                                "unknown"
                            };
                            error = true;
                        }
                        if mode == "contradiction" {
                            error = true;
                        }
                        if mode == "no-url" {
                            outputs = json!({});
                        } else if mode == "unreachable" {
                            outputs = json!({"url":"https://127.0.0.1:1/mcp"});
                        }
                    }
                    "stop.v1" => {
                        gate.take();
                        if mode == "stop-failed" {
                            outputs =
                                json!({"diagnostics":[{"message":{"text":"private child text"}}]});
                            stated = "failed";
                            error = true;
                        }
                    }
                    _ => {}
                }
                if name == "run.v1"
                    && let Some(reason) = mode.strip_prefix("reason-")
                {
                    json!({"content":[{"type":"text","text":"private provider detail"}],"isError":true,"_meta":{format!("{prefix}reason"):reason}})
                } else {
                    json!({"content":[],"structuredContent":outputs,"isError":error,"_meta":{format!("{prefix}outcome"):stated}})
                }
            }
            _ => continue,
        };
        if value.get("id").is_some() {
            println!(
                "{}",
                json!({"jsonrpc":"2.0","id":value["id"],"result":result})
            );
            std::io::stdout().flush().unwrap();
        }
        if let Some(gate) = &gate {
            fs::write(
                directory.join("gate-count"),
                gate.received.lock().unwrap().len().to_string(),
            )
            .unwrap();
        }
    }
}
#[test]
fn runtime_provider_setup_discovers_materializes_bridges_and_drop_ends_bridge() {
    let fixture = Fixture::new("success");
    let reply = fixture.setup();
    assert_eq!(
        outcome(&fixture.shell, &reply),
        "succeeded",
        "{reply}; {:?}",
        fixture.runner.diagnostics()
    );
    let messages = log(fixture.temp.path());
    let discovered = messages
        .iter()
        .position(|m| m["method"] == "server/discover")
        .unwrap();
    let calls = messages
        .iter()
        .enumerate()
        .filter(|(_, m)| m["method"] == "tools/call")
        .collect::<Vec<_>>();
    assert!(discovered < calls[0].0);
    assert_eq!(calls[0].1["params"]["name"], "inspect-run.v1");
    assert_eq!(calls[1].1["params"]["name"], "run.v1");
    let prefix = &fixture.shell.context.meta_prefix;
    assert_eq!(
        messages
            .iter()
            .filter(|m| m["method"] == "server/discover")
            .count(),
        1
    );
    let state = fixture.shell.state().unwrap();
    let provider_records: Vec<_> = state
        .records
        .iter()
        .filter(|r| r["type"] == "provider-call")
        .map(|r| (&r["data"]["operation"], &r["data"]["phase"]))
        .collect();
    let inspect = json!(format!(
        "{}#inspect-run.v1",
        fixture.shell.context.core_package
    ));
    let run = json!(format!("{}#run.v1", fixture.shell.context.core_package));
    let made = json!("made");
    let ended = json!("ended");
    assert_eq!(
        provider_records,
        [
            (&inspect, &made),
            (&inspect, &ended),
            (&run, &made),
            (&run, &ended)
        ]
    );
    for (_, call) in &calls {
        let keys = call["params"]["_meta"]
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect::<std::collections::BTreeSet<_>>();
        let mut expected = [
            "object",
            "operation",
            "config",
            "revision",
            "invocation",
            "caller",
        ]
        .map(|n| format!("{prefix}{n}"))
        .into_iter()
        .collect::<std::collections::BTreeSet<_>>();
        expected.insert("io.modelcontextprotocol/clientCapabilities".into());
        expected.insert("io.modelcontextprotocol/protocolVersion".into());
        assert_eq!(keys, expected);
        assert_eq!(
            call["params"]["_meta"]["io.modelcontextprotocol/clientCapabilities"]["extensions"]
                [format!("{prefix}implementation-interface")]["revision"],
            "v0"
        );
    }
    assert_eq!(
        calls[1].1["params"]["arguments"]["environment"],
        json!({"VISIBLE":"own-only"})
    );
    assert!(fixture.runner.running_count() >= 2);
    assert_private(&fixture);
    let encoded = serde_json::to_string(&fixture.shell.state().unwrap()).unwrap();
    assert!(
        !encoded.contains("BEGIN CERTIFICATE")
            && !encoded.contains("PRIVATE KEY")
            && !encoded.contains("eyJhbGci")
    );
    let reply = fixture.call();
    assert_eq!(
        outcome(&fixture.shell, &reply),
        "succeeded",
        "{reply}; {:?}",
        fixture.runner.diagnostics()
    );
    let groups = groups(&fixture);
    drop(fixture.runner);
    deadline(
        "runtime_provider_setup_discovers_materializes_bridges_and_drop_ends_bridge: process exit",
        || groups.iter().all(|pid| unsafe { libc::kill(*pid, 0) } != 0),
    );
}
#[test]
fn runtime_provider_reason_reads_as_unknown() {
    for mode in ["reason-refused", "reason-unavailable"] {
        let fixture = Fixture::new(mode);
        let reply = fixture.setup();
        assert_eq!(outcome(&fixture.shell, &reply), "unknown", "{mode}");
        let diagnostics = fixture.runner.diagnostics();
        assert_eq!(
            diagnostics
                .iter()
                .filter(|d| d.contains("IFC-026") && d.contains("IFC-055"))
                .count(),
            1
        );
        assert!(
            !diagnostics
                .iter()
                .any(|d| d.contains("private provider detail"))
        );
    }
}

macro_rules! provider_failures {
    ($($name:ident: $mode:literal => $expected:literal),+) => {
        $(
            #[test]
            fn $name() {
                check_provider_failure($mode, $expected);
            }
        )+
    };
}

provider_failures!(
    runtime_provider_failed: "failed" => "failed",
    runtime_provider_unknown: "unknown" => "unknown",
    runtime_provider_contradiction: "contradiction" => "unknown",
    runtime_provider_no_url: "no-url" => "unknown",
    runtime_provider_self_signed: "self-signed" => "unknown",
    runtime_provider_no_extension: "no-extension" => "failed",
    runtime_provider_no_https: "no-https" => "failed"
);

fn check_provider_failure(mode: &str, expected: &str) {
    let fixture = Fixture::new(mode);
    let reply = fixture.setup();
    assert_eq!(
        outcome(&fixture.shell, &reply),
        expected,
        "{mode}: {reply}; {:?}",
        fixture.runner.diagnostics()
    );
    let messages = log(fixture.temp.path());
    if mode == "failed" {
        assert_provider_outcome(&fixture, &id(&fixture.shell, "a"), "run.v1", "failed");
    }
    if mode == "no-extension" {
        assert_eq!(
            messages
                .iter()
                .filter(|m| m["method"] == "server/discover")
                .count(),
            1
        );
        assert!(!messages.iter().any(|m| m["method"] == "tools/call"));
        let state = fixture.shell.state().unwrap();
        let records: Vec<_> = state
            .records
            .iter()
            .filter(|r| r["type"] == "provider-call")
            .collect();
        assert_eq!(records.len(), 1);
        let record = &records[0]["data"];
        assert_eq!(record["phase"], "ended");
        assert_eq!(record["reason"], "unavailable");
        assert_eq!(record["ruleId"], "IFC-037");
        assert_eq!(
            record["missingExtension"],
            format!(
                "{}implementation-interface",
                fixture.shell.context.meta_prefix
            )
        );
        assert_eq!(record["extensionRevision"], "v0");
        let setup = state
            .invocations
            .iter()
            .find(|v| v["id"] == record["invocation"])
            .unwrap();
        assert!(
            setup["setup"]["parts"]
                .as_array()
                .unwrap()
                .iter()
                .any(|part| part["name"] == "run" && part["outcome"] == "unavailable")
        );
    }
    if mode == "no-https" {
        assert!(!messages.iter().any(|m| m["params"]["name"] == "run.v1"));
    }
    if mode == "self-signed" {
        let state = fixture.shell.state().unwrap();
        let agent = state
            .objects
            .iter()
            .find(|o| o["id"] == id(&fixture.shell, "a"))
            .unwrap();
        let part = agent["status"]["setup"]["parts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|part| part["name"] == "run")
            .unwrap();
        assert_eq!(part["outcome"], "unavailable");
        assert_eq!(part["diagnostics"][0]["ruleId"], "IFC-060");
        assert!(
            fixture
                .runner
                .diagnostics()
                .iter()
                .any(|s| s.contains("certificate did not prove the Instance"))
        );
        assert_eq!(
            fs::read_to_string(fixture.temp.path().join("gate-count")).unwrap(),
            "0"
        );
    }
}

#[test]
fn runtime_provider_distinguishes_unreachable_missing_and_unstarted_gates() {
    let f = Fixture::new("unreachable");
    f.setup();
    assert_provider_end(&f, "run.v1");
    let status = provider_status(&f);
    assert_eq!(run_part(&status)["outcome"], "unavailable");
    assert_eq!(run_part(&status)["diagnostics"][0]["ruleId"], "IFC-060");
    assert!(f.runner.diagnostics().iter().any(|s| s.ends_with(
        ": run.v1: the gate at the reported address could not be reached over TLS (IFC-017)"
    )));
    fs::write(f.temp.path().join("mode"), "cached").unwrap();
    f.setup();
    assert!(f.runner.diagnostics().iter().any(|s| s.ends_with(
        ": inspect-run.v1: running provider run has no URL to prove the Instance (IFC-060)"
    )));

    let blocked = Fixture::new("success");
    fs::write(blocked.temp.path().join("store/http-bridges"), b"blocked").unwrap();
    blocked.setup();
    assert!(
        blocked
            .runner
            .diagnostics()
            .iter()
            .any(|s| s.ends_with(": run.v1: TLS proof process could not be started"))
    );
    for fixture in [&f, &blocked] {
        assert!(
            !fixture
                .runner
                .diagnostics()
                .iter()
                .any(|s| s.contains("certificate did not prove"))
        );
    }
}

#[test]
fn runtime_provider_unproved_url_reports_the_part_unavailable() {
    let fixture = Fixture::new("self-signed");
    fixture.setup();
    assert_eq!(
        fs::read_to_string(fixture.temp.path().join("gate-count")).unwrap(),
        "0"
    );
    let subject = id(&fixture.shell, "a");
    let state = fixture.shell.state().unwrap();
    let agent = state.objects.iter().find(|o| o["id"] == subject).unwrap();
    let part = agent["status"]["setup"]["parts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "run")
        .unwrap();
    assert_eq!(part["outcome"], "unavailable");
    let diagnostic = &part["diagnostics"][0];
    assert_eq!(diagnostic["ruleId"], "IFC-060");
    assert_provider_end(&fixture, "run.v1");
    let message = diagnostic["message"]["text"].as_str().unwrap();
    assert!(message.contains(&subject));
    assert!(
        message.ends_with("no TLS connection proved the certificate issued for the Instance under IFC-060 and IFC-017.")
    );
    assert!(!message.contains("://"));
    assert!(
        agent["status"]["conditions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["type"] == "running" && c["status"] == "true")
    );
    let instance = fixture.runner.test_instance(&subject);
    assert!(!fixture.runner.test_renewal(300, 300, false));
    deadline("provider cleanup", || {
        fixture.runner.test_renewal(301, 301, true)
    });
    assert_eq!(
        log(fixture.temp.path())
            .iter()
            .filter(|v| v["params"]["name"] == "stop.v1")
            .count(),
        1
    );
    let label = instance.unwrap().to_string();
    assert!(
        fixture
            .runner
            .diagnostics()
            .iter()
            .any(|s| s.contains(&label)
                && s.contains(&subject)
                && s.contains("certificate")
                && !s.contains("://"))
    );
}

fn groups(fixture: &Fixture) -> Vec<i32> {
    fs::read_dir(fixture.temp.path().join("store/run-groups"))
        .unwrap()
        .map(|e| {
            let value: Value =
                serde_json::from_slice(&fs::read(e.unwrap().path()).unwrap()).unwrap();
            value["group"].as_i64().unwrap() as i32
        })
        .collect()
}
#[test]
fn a_provider_runs_identity_copy_and_bridge_entry_are_removed() {
    let fixture = Fixture::new("success");
    let names = |directory: &str| -> std::collections::BTreeSet<_> {
        fs::read_dir(fixture.temp.path().join("store").join(directory))
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect()
    };
    let runs = names("runs");
    let groups = names("run-groups");
    assert_eq!(outcome(&fixture.shell, &fixture.setup()), "succeeded");
    assert_eq!(names("runs"), runs);
    let with_bridge = names("run-groups");
    assert!(groups.is_subset(&with_bridge));
    assert_eq!(with_bridge.len(), groups.len() + 1);
    let reply = invoke(
        &fixture.shell,
        &fixture.runner,
        "s1.retire.v1",
        json!({"object":{"kind":"Agent","name":"a"}}),
    );
    assert_eq!(outcome(&fixture.shell, &reply), "succeeded");
    let end = Instant::now() + Duration::from_secs(60);
    while names("run-groups") != groups {
        assert!(Instant::now() < end, "bridge cleanup deadline");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(names("runs"), runs);
}

#[test]
fn runtime_provider_inspection_failure_keeps_its_outcome_without_inventing_a_state() {
    for mode in ["inspect-failed", "inspect-missing-capability"] {
        check_inspection(mode, "failed");
    }
}

// Each real-child case takes seconds, so this reader's transport runs the generated rows the
// SDK alone reads as a content block, which only Conduit's own check refuses. runner.rs's
// reading tests run every row through this reader's provider_result, and the machine role's
// reader runs every row through its transport.
fn runs_row(block: &Value) -> bool {
    <rmcp::model::ContentBlock as serde::Deserialize>::deserialize(block).is_ok()
}

fn check_cases<const N: usize>(cases: [inspection::Case; N]) {
    let fixture = Fixture::new("inspect-table");
    let provider = id(&fixture.shell, "provider");
    // A timeout can return before the child reads its reply. Give it the whole sequence once.
    let replies = cases.map(|case| InspectionReply {
        response: case.reply(false),
        eof: case.eof(),
    });
    fs::write(
        fixture.temp.path().join("replies"),
        serde_json::to_vec(replies.as_slice()).unwrap(),
    )
    .unwrap();

    let hold = fixture.temp.path().join("hold-inspection");
    let delay_first = replies[0].response.is_none() && !replies[0].eof;
    if delay_first {
        fs::write(&hold, []).unwrap();
    }

    // Only new evidence can satisfy the next case, even for successive identical outcomes.
    let mut records = 0;
    let mut messages = 0;
    for (index, case) in cases.into_iter().enumerate() {
        let held_peer = (delay_first && index == 1).then(|| {
            let peer = fixture.runner.test_instance(&provider).unwrap();
            fs::remove_file(&hold).unwrap();
            peer
        });
        let _reply = fixture.setup();
        let data = assert_provider_outcome_since(
            &fixture,
            &id(&fixture.shell, "a"),
            "inspect-run.v1",
            case.outcome(),
            records,
        );
        case.check(&data, &data["outputs"]);
        if let Some(peer) = held_peer {
            // A replacement peer could otherwise hide a premature EOF on Silent.
            assert_eq!(
                fixture.runner.test_instance(&provider),
                Some(peer),
                "Silent and Lost must use the same peer"
            );
        }
        let calls = log(fixture.temp.path());
        assert_eq!(
            calls[messages..]
                .iter()
                .filter(|m| m["params"]["name"] == "inspect-run.v1")
                .count(),
            1,
            "{case:?}"
        );
        assert!(
            !calls.iter().any(|m| m["params"]["name"] == "run.v1"),
            "{case:?}"
        );
        records = fixture.shell.state().unwrap().records.len();
        messages = calls.len();
        if case.eof() {
            // The peer can exit while another process still holds its output pipe.
            deadline("inspection reader observed EOF", || {
                fixture.runner.test_transport_closed(&provider)
            });
        }
    }
}

fn check_inspection(mode: &str, expected: &str) {
    let fixture = Fixture::new(mode);
    let _reply = fixture.setup();
    let data = assert_provider_outcome(
        &fixture,
        &id(&fixture.shell, "a"),
        "inspect-run.v1",
        expected,
    );
    inspection::check(&data, expected, mode);
    let outputs = if expected == "succeeded" {
        json!({"state":"unknown"})
    } else {
        json!({})
    };
    assert_eq!(data["outputs"], outputs);
    assert!(
        !log(fixture.temp.path())
            .iter()
            .any(|m| m["params"]["name"] == "run.v1")
    );
}

#[test]
fn recheck_extension_run() {
    let fixture = Fixture::new("run-missing-capability");
    let _reply = fixture.setup();
    let data = assert_provider_outcome(&fixture, &id(&fixture.shell, "a"), "run.v1", "failed");
    assert_eq!(data["extensionRevision"], "v0");
}

#[test]
fn runtime_provider_retirement_stops_bridge_and_keeps_provider_stop_outcome() {
    for mode in ["success", "stop-failed", "stop-missing-capability"] {
        check_retirement(mode);
    }
}

#[test]
fn recheck_extension_retirement() {
    check_retirement("stop-missing-capability");
}

fn check_retirement(mode: &str) {
    let fixture = Fixture::new("success");
    assert_eq!(outcome(&fixture.shell, &fixture.setup()), "succeeded");
    let subject = id(&fixture.shell, "a");
    let groups = groups(&fixture);
    assert_eq!(groups.len(), 2);
    fs::write(fixture.temp.path().join("mode"), mode).unwrap();
    let reply = invoke(
        &fixture.shell,
        &fixture.runner,
        "s1.retire.v1",
        json!({"object":{"kind":"Agent","name":"a"}}),
    );
    assert_eq!(
        outcome(&fixture.shell, &reply),
        if mode == "success" {
            "succeeded"
        } else {
            "failed"
        },
        "{reply}; {:?}",
        fixture.runner.diagnostics()
    );
    let data = assert_provider_outcome(
        &fixture,
        &subject,
        "stop.v1",
        if mode == "success" {
            "succeeded"
        } else {
            "failed"
        },
    );
    check_stop_revision(&data, mode);
    let messages = log(fixture.temp.path());
    let stop = messages
        .iter()
        .find(|m| m["params"]["name"] == "stop.v1")
        .unwrap();
    let run = messages
        .iter()
        .find(|m| m["params"]["name"] == "run.v1")
        .unwrap();
    assert_eq!(
        stop["params"]["arguments"]["machine"],
        run["params"]["arguments"]["machine"]
    );
    let machine = &run["params"]["arguments"]["machine"];
    assert_eq!(machine.as_object().unwrap().len(), 2);
    assert!(machine["hostname"].is_string() && machine["labels"].is_object());
    assert_eq!(stop["params"]["arguments"]["object"], subject);
    deadline(
        "runtime_provider_retirement_stops_bridge_and_keeps_provider_stop_outcome: process exit",
        || fixture.runner.running_count() == 1,
    );
    deadline(
        "runtime_provider_retirement_stops_bridge_and_keeps_provider_stop_outcome: process exit",
        || groups.iter().any(|pid| unsafe { libc::kill(*pid, 0) } != 0),
    );
}
#[test]
fn runtime_provider_inspection_repairs_ended_session_and_refuses_changed_unproved_url() {
    let fixture = Fixture::new("success");
    assert_eq!(outcome(&fixture.shell, &fixture.setup()), "succeeded");
    let object = id(&fixture.shell, "a");
    let original = fixture.runner.test_instance(&object).unwrap();
    let reply = fixture.call();
    assert_eq!(outcome(&fixture.shell, &reply), "succeeded", "{reply}");
    // A provider-side session close is observed as a 404 by the next bridge POST.
    fs::write(fixture.temp.path().join("mode"), "ended-session").unwrap();
    let reply = fixture.setup();
    assert_eq!(outcome(&fixture.shell, &reply), "succeeded", "{reply}");
    let reply = fixture.call();
    assert_eq!(outcome(&fixture.shell, &reply), "unknown", "{reply}");
    deadline(
        "runtime_provider_inspection_repairs_ended_session_and_refuses_changed_unproved_url: bridge session cleanup",
        || fixture.runner.running_count() == 1,
    );
    fs::write(fixture.temp.path().join("mode"), "success").unwrap();
    let reply = fixture.setup();
    assert_eq!(
        outcome(&fixture.shell, &reply),
        "succeeded",
        "{reply}; {:?}",
        fixture.runner.diagnostics()
    );
    let reply = fixture.call();
    assert_eq!(outcome(&fixture.shell, &reply), "succeeded", "{reply}");
    assert_eq!(
        log(fixture.temp.path())
            .iter()
            .filter(|m| m["params"]["name"] == "run.v1")
            .count(),
        1
    );
    assert_eq!(fixture.runner.test_instance(&object), Some(original));
    fs::write(fixture.temp.path().join("mode"), "bad-inspect").unwrap();
    let reply = fixture.setup();
    assert!(
        ["failed", "unknown"].contains(&outcome(&fixture.shell, &reply).as_str()),
        "{reply}"
    );
    assert!(
        fixture
            .runner
            .diagnostics()
            .iter()
            .any(|s| s.contains("certificate did not prove the Instance"))
    );
    assert!(!fixture.temp.path().join("bad-gate-count").exists());
    deadline(
        "runtime_provider_inspection_repairs_ended_session_and_refuses_changed_unproved_url: bridge session cleanup",
        || fixture.runner.running_count() == 1,
    );
    assert_eq!(fixture.runner.test_instance(&object), Some(original));
    let state = fixture.shell.state().unwrap();
    let object = state
        .objects
        .iter()
        .find(|o| o["id"] == id(&fixture.shell, "a"))
        .unwrap();
    let part = object["status"]["setup"]["parts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|part| part["name"] == "run")
        .unwrap();
    assert_eq!(part["outcome"], "unavailable");
    assert_eq!(part["diagnostics"][0]["ruleId"], "IFC-060");
    assert!(
        object["status"]["conditions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["type"] == "running" && c["status"] == "true")
    );
    assert_private(&fixture);
    let records = serde_json::to_string(&fixture.shell.state().unwrap()).unwrap();
    assert!(
        !records.contains("BEGIN CERTIFICATE")
            && !records.contains("PRIVATE KEY")
            && !records.contains("eyJhbGci")
    );
}
fn provider_status(fixture: &Fixture) -> Value {
    let subject = id(&fixture.shell, "a");
    fixture
        .shell
        .state()
        .unwrap()
        .objects
        .iter()
        .find(|o| o["id"] == subject)
        .unwrap()["status"]
        .clone()
}

fn running(status: &Value) -> &Value {
    status["conditions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|condition| condition["type"] == "running")
        .unwrap()
}

fn run_part(status: &Value) -> &Value {
    status["setup"]["parts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|part| part["name"] == "run")
        .unwrap()
}

const INSPECT_REFUSAL: &str =
    ": inspect-run.v1: certificate did not prove the Instance (IFC-060, IFC-017)";

#[test]
fn runtime_provider_reproves_an_explicitly_repeated_url() {
    let fixture = Fixture::new("success");
    assert_eq!(outcome(&fixture.shell, &fixture.setup()), "succeeded");
    assert_eq!(outcome(&fixture.shell, &fixture.call()), "succeeded");
    assert_eq!(fixture.runner.running_count(), 2);

    fs::write(fixture.temp.path().join("mode"), "reused-unproved").unwrap();
    fixture.setup();

    let status = provider_status(&fixture);
    assert_eq!(run_part(&status)["outcome"], "unavailable");
    assert_eq!(run_part(&status)["diagnostics"][0]["ruleId"], "IFC-060");
    assert_eq!(running(&status)["status"], "true");
    assert!(
        fixture
            .runner
            .diagnostics()
            .iter()
            .any(|s| s.ends_with(INSPECT_REFUSAL))
    );
    assert!(!fixture.temp.path().join("replacement-count").exists());
    deadline(
        "runtime_provider_reproves_an_explicitly_repeated_url: bridge session cleanup",
        || fixture.runner.running_count() == 1,
    );
}

#[test]
fn runtime_provider_preserves_running_when_proved_endpoint_fails_initialize() {
    let fixture = Fixture::new("success");
    assert_eq!(outcome(&fixture.shell, &fixture.setup()), "succeeded");
    let before = provider_status(&fixture);
    fs::write(fixture.temp.path().join("mode"), "failed-mcp-initialize").unwrap();
    fixture.setup();

    let status = provider_status(&fixture);
    assert_eq!(running(&status)["status"], "true");
    assert_eq!(
        running(&status)["lastTransitionTime"],
        running(&before)["lastTransitionTime"]
    );
    assert!(
        running(&status)["lastHeartbeatTime"].as_str()
            > running(&before)["lastHeartbeatTime"].as_str()
    );
    assert_eq!(run_part(&status)["outcome"], "unavailable");
    let diagnostic = &run_part(&status)["diagnostics"][0];
    assert_eq!(diagnostic["ruleId"], "IFC-017");
    let message = diagnostic["message"]["text"].as_str().unwrap();
    assert!(message.contains("MCP session could not be initialized"));
    assert!(!message.contains("https://"));
    assert!(fixture.temp.path().join("replacement-count").exists());
    deadline(
        "runtime_provider_preserves_running_when_proved_endpoint_fails_initialize: bridge session cleanup",
        || fixture.runner.running_count() == 1,
    );
}

#[test]
fn runtime_provider_cancelled_setup_sends_nothing_and_starts_no_bridge() {
    let fixture = Fixture::new("success");
    let invocation = "cancelled-provider-setup";
    let state = fixture.shell.state().unwrap();
    let subject = id(&fixture.shell, "a");
    let provider = id(&fixture.shell, "provider");
    let runtime = state.objects.iter().find(|o| o["id"] == provider).unwrap();
    let machine = &state
        .objects
        .iter()
        .find(|o| o["kind"] == "Machine" && o["name"] == "local" && o.get("spec").is_none())
        .unwrap()["status"];
    let schema = &fixture.shell.context.core_environment.scopes["core"].contracts["run.v1"]["spec"]
        ["inputSchema"]["properties"]["identity"]["properties"];
    let identity = fixture
        .shell
        .materialize_provider_identity(&json!({
            "materializeFor":subject,
            "environmentNames":schema["environment"]["required"],
            "fileNames":schema["files"]["required"]
        }))
        .unwrap()
        .unwrap();
    let intent = json!({
        "epoch":1,"kind":"provider-call", "subject":subject, "provider":provider,
        "operation":format!("{}#run.v1",fixture.shell.context.core_package),
        "invocation":invocation, "caller":id(&fixture.shell,"root"),
        "config":runtime["config"], "revision":runtime["revision"],
        "inputs":{
            "object":subject, "machine":machine,
            "item":{"command":[std::env::current_exe().unwrap(),"--exact","scripted_runtime_provider","--ignored","--nocapture"]},
            "environment":{"VISIBLE":"own-only"}, "packageArguments":{}
        }
    });
    fixture
        .runner
        .cancel_setup_parts(&json!({"epoch":1,"invocation":invocation}))
        .unwrap();
    let before = log(fixture.temp.path()).len();
    fixture
        .runner
        .provider_call(&intent, Some(&identity))
        .unwrap();
    // Queue a normal inspection/setup after cancellation, proving the runner remains usable.
    assert_eq!(outcome(&fixture.shell, &fixture.setup()), "succeeded");
    let messages = log(fixture.temp.path());
    assert!(!messages[before..].iter().any(|m| m["params"]["_meta"]
        [format!("{}invocation", fixture.shell.context.meta_prefix)]
        == invocation));
    assert_eq!(
        messages
            .iter()
            .filter(|m| m["params"]["name"] == "run.v1")
            .count(),
        1
    );
    assert_eq!(groups(&fixture).len(), 2);
    assert!(
        !fixture
            .runner
            .diagnostics()
            .iter()
            .any(|d| d.contains("no https"))
    );
}

#[test]
fn runtime_provider_cancel_during_bridge_initialize_ends_group_without_stopping_provider_run() {
    // Keep the initialization deadline longer than the cancellation assertion's bound.
    let fixture = Fixture::with_initialize_timeout("blocked-initialize", Duration::from_secs(30));
    let before_groups = groups(&fixture);
    let ticket = fixture
        .shell
        .begin(
            json!({
                "kind":"invoke", "request":{
                    "identity":{"kind":"object","id":id(&fixture.shell,"root")},
                    "tool":"s1.set-up.v1",
                    "arguments":{"object":{"kind":"Agent","name":"a"}}
                }
            }),
            &fixture.runner,
        )
        .unwrap();
    deadline(
        "runtime_provider_cancel_during_bridge_initialize_ends_group_without_stopping_provider_run: bridge initialization at the gate",
        || {
            fs::read_to_string(fixture.temp.path().join("gate-count"))
                .ok()
                .is_some_and(|count| count == "1")
        },
    );
    let bridge_group = *groups(&fixture)
        .iter()
        .find(|group| !before_groups.contains(group))
        .unwrap();
    assert_eq!(unsafe { libc::kill(-bridge_group, 0) }, 0);
    fixture
        .runner
        .cancel_setup_parts(&json!({"epoch":1,"invocation":ticket.invocation().unwrap()}))
        .unwrap();
    let end = Instant::now() + Duration::from_secs(10);
    while unsafe { libc::kill(-bridge_group, 0) } == 0 {
        assert!(Instant::now() < end, "cancelled bridge group did not end");
        std::thread::sleep(Duration::from_millis(10));
    }
    deadline(
        "runtime_provider_cancel_during_bridge_initialize_ends_group_without_stopping_provider_run: bridge session cleanup",
        || {
            fs::read_dir(fixture.temp.path().join("store/http-bridges"))
                .unwrap()
                .next()
                .is_none()
        },
    );
    assert_eq!(fixture.runner.running_count(), 1);
    assert!(
        !fixture
            .runner
            .diagnostics()
            .iter()
            .any(|s| s.contains(": run.v1:"))
    );
    let messages = log(fixture.temp.path());
    assert_eq!(
        messages
            .iter()
            .filter(|m| m["params"]["name"] == "run.v1")
            .count(),
        1
    );
    assert!(!messages.iter().any(|m| m["params"]["name"] == "stop.v1"));
    assert_eq!(
        fs::read_to_string(fixture.temp.path().join("gate-count")).unwrap(),
        "1"
    );
}

fn assert_private(fixture: &Fixture) {
    let export = fixture
        .shell
        .submit(json!({"kind":"export-records"}), &MissingExecutor)
        .unwrap();
    let inspection = invoke(
        &fixture.shell,
        &fixture.runner,
        "s1.inspect.v1",
        json!({"object":{"kind":"Agent","name":"a"}}),
    );
    assert_eq!(outcome(&fixture.shell, &inspection), "succeeded");
    for value in [export, inspection] {
        let text = serde_json::to_string(&value).unwrap();
        assert!(
            !text.contains("BEGIN CERTIFICATE")
                && !text.contains("PRIVATE KEY")
                && !text.contains("eyJhbGci")
        );
    }
}

#[test]
fn lease_lapse_stops_through_original_provider_and_detaches_bridge() {
    let fixture = Fixture::new("success");
    let runner = &fixture.runner;
    let object = id(&fixture.shell, "a");
    assert_eq!(outcome(&fixture.shell, &fixture.setup()), "succeeded");
    let instance = runner.test_instance(&object).unwrap();
    assert_eq!(outcome(&fixture.shell, &fixture.setup()), "succeeded");
    assert_eq!(runner.test_instance(&object), Some(instance));
    assert!(!runner.test_renewal(300, 30, false));
    deadline("provider stop and bridge cleanup", || {
        runner
            .diagnostics()
            .iter()
            .any(|s| s.contains("lost its bridge"))
    });
    assert_eq!(
        log(fixture.temp.path())
            .iter()
            .filter(|v| v["params"]["name"] == "stop.v1")
            .count(),
        1
    );
    let calls = log(fixture.temp.path());
    let stop = calls
        .iter()
        .find(|v| v["params"]["name"] == "stop.v1")
        .unwrap();
    let meta = &stop["params"]["_meta"];
    for field in ["caller", "invocation"] {
        assert!(
            meta.get(format!("{}{field}", fixture.shell.context.meta_prefix))
                .is_none()
        );
    }
    assert_provider_end(&fixture, "stop.v1");
    assert!(runner.test_instance(&object).is_none());
    assert!(
        !runner
            .diagnostics()
            .iter()
            .any(|s| s.contains(&instance.to_string()) && s.contains("ended (lease-ended)"))
    );
    for name in ["http-bridges", "run-groups", "runs", "work"] {
        deadline("all run-owned files removed", || {
            fs::read_dir(fixture.temp.path().join("store").join(name))
                .unwrap()
                .next()
                .is_none()
        });
    }
}

#[test]
fn lease_lapse_stops_the_run_behind_an_initializing_bridge() {
    let fixture = Fixture::with_initialize_timeout("blocked-initialize", Duration::from_secs(30));
    let ticket = fixture
        .shell
        .begin(
            json!({"kind":"invoke","request":{
                "identity":{"kind":"object","id":id(&fixture.shell,"root")},
                "tool":"s1.set-up.v1","arguments":{"object":{"kind":"Agent","name":"a"}}
            }}),
            &fixture.runner,
        )
        .unwrap();
    deadline("provider run reached bridge initialization", || {
        fs::read_to_string(fixture.temp.path().join("gate-count")).is_ok_and(|v| v == "1")
    });
    assert!(!fixture.runner.test_renewal(300, 300, false));
    let reply = ticket.wait().unwrap();
    assert_eq!(
        reply["error"]["data"]["diagnostics"][0]["ruleId"], "ACC-001",
        "{reply}"
    );
    deadline("provider stop at lease expiry", || {
        fixture
            .runner
            .diagnostics()
            .iter()
            .any(|line| line.contains("lost its initializing bridge"))
    });
    assert_eq!(
        log(fixture.temp.path())
            .iter()
            .filter(|v| v["params"]["name"] == "stop.v1")
            .count(),
        1
    );
    // Cleanup can unlink an entry between listing it and reading its group ID.
    // Wait for the directory itself to be empty.
    deadline("pending bridge cleanup", || {
        fs::read_dir(fixture.temp.path().join("store/run-groups"))
            .unwrap()
            .next()
            .transpose()
            .unwrap()
            .is_none()
    });
    assert_provider_end(&fixture, "run.v1");
}

#[test]
fn runtime_provider_autonomous_stop_keeps_the_failure_after_lease_loss() {
    for mode in ["stop-failed", "stop-missing-capability"] {
        check_lease_loss(mode);
    }
}

#[test]
fn recheck_extension_on_lease_loss() {
    check_lease_loss("stop-missing-capability");
}

fn check_stop_revision(data: &Value, mode: &str) {
    let revision = (mode == "stop-missing-capability").then(|| json!("v0"));
    assert_eq!(data.get("extensionRevision"), revision.as_ref());
}

fn check_lease_loss(mode: &str) {
    let fixture = Fixture::new("success");
    assert_eq!(outcome(&fixture.shell, &fixture.setup()), "succeeded");
    fs::write(fixture.temp.path().join("mode"), mode).unwrap();
    assert!(!fixture.runner.test_renewal(300, 30, false));
    deadline("autonomous stop report", || {
        fixture.shell.state().unwrap().records.iter().any(|r| {
            r["type"] == "provider-call"
                && r["data"]["phase"] == "ended"
                && r["data"]["operation"]
                    == format!("{}#stop.v1", fixture.shell.context.core_package)
        })
    });
    let data = assert_provider_outcome(&fixture, &id(&fixture.shell, "a"), "stop.v1", "failed");
    check_stop_revision(&data, mode);
}

fn assert_provider_end(f: &Fixture, op: &str) {
    assert_provider_outcome(f, &id(&f.shell, "a"), op, "succeeded");
}

fn assert_provider_outcome(f: &Fixture, subject: &str, op: &str, expected: &str) -> Value {
    assert_provider_outcome_since(f, subject, op, expected, 0)
}

fn assert_provider_outcome_since(
    f: &Fixture,
    subject: &str,
    op: &str,
    expected: &str,
    start: usize,
) -> Value {
    let state = f.shell.state().unwrap();
    let events = state.records[start..]
        .iter()
        .filter(|r| {
            r["type"] == "provider-call"
                && r["data"]["operation"] == format!("{}#{op}", f.shell.context.core_package)
        })
        .collect::<Vec<_>>();
    assert_eq!(events.len(), 2);
    assert_eq!(events[0]["data"]["phase"], "made");
    assert!(events[0]["data"].get("extensionRevision").is_none());
    assert_eq!(events[1]["data"]["phase"], "ended");
    assert_eq!(events[1]["data"]["outcome"], expected);
    assert!(!events[1].to_string().contains("private child text"));
    assert!(
        events
            .iter()
            .all(|r| r["epoch"] == 1 && r["subject"] == subject)
    );
    events[1]["data"].clone()
}

// Simulate an inspection made before a competing start finished. The actual
// run call (including discovery, issuance and TLS) still goes through Runner.
struct EarlierInspection<'a>(&'a Runner, std::sync::Mutex<String>);

impl Executor for EarlierInspection<'_> {
    fn provider_call(
        &self,
        intent: &Value,
        identity: Option<&conduitd::RunIdentity>,
    ) -> conduitd::Result<conduitd::Execution> {
        if intent["operation"]
            .as_str()
            .unwrap()
            .ends_with("#inspect-run.v1")
        {
            Ok(conduitd::Execution::SetupReport(
                json!({"kind":"inspect-run", "state":"stopped"}),
            ))
        } else {
            let issued = identity.unwrap();
            *self.1.lock().unwrap() = pin(&issued.files["tls.crt"]);
            self.0.provider_call(intent, identity)
        }
    }
}

#[test]
fn repeated_start_selects_the_instance_and_inspection_rejects_the_other_leaf() {
    let f = Fixture::new("success");
    let object = id(&f.shell, "a");
    let mode = |value: &str| fs::write(f.temp.path().join("mode"), value).unwrap();
    assert_eq!(outcome(&f.shell, &f.setup()), "succeeded");
    let original = f.runner.test_instance(&object).unwrap();
    for response in ["repeat", "replace"] {
        mode(response);
        let executor = EarlierInspection(&f.runner, Default::default());
        let result = invoke(
            &f.shell,
            &executor,
            "s1.set-up.v1",
            json!({"object":{"kind":"Agent","name":"a"}}),
        );
        assert_eq!(outcome(&f.shell, &result), "succeeded", "{response}");
        let selected = f.runner.test_instance(&object).unwrap();
        assert_eq!(selected == original, response == "repeat");
        assert_eq!(outcome(&f.shell, &f.call()), "succeeded");
        assert!(f.runner.test_renewal(301, 301, true));
        for inspect in ["success", "cached", "relocate"] {
            mode(inspect);
            assert_eq!(outcome(&f.shell, &f.setup()), "succeeded", "{inspect}");
            assert_eq!(f.runner.test_instance(&object), Some(selected));
            assert_eq!(outcome(&f.shell, &f.call()), "succeeded");
        }
        mode("replay");
        // On the second inspection only the provider still holds the Instance.
        for _ in 0..2 {
            let before = f.runner.diagnostics().len();
            f.setup();
            assert_eq!(
                run_part(&provider_status(&f))["diagnostics"][0]["ruleId"],
                "IFC-060"
            );
            assert_eq!(f.runner.running_count(), 1);
            assert!(!f.temp.path().join("replay-count").exists());
            assert_eq!(f.runner.test_instance(&object), Some(selected));
            let diagnostics = f.runner.diagnostics();
            let refusal = diagnostics[before..]
                .iter()
                .find(|s| s.ends_with(INSPECT_REFUSAL))
                .unwrap();
            assert!(refusal.contains(&format!("Instance {selected} (")));
        }
        mode("relocate");
        assert_eq!(outcome(&f.shell, &f.setup()), "succeeded");
        assert_eq!(f.runner.test_instance(&object), Some(selected));
        let private = executor.1.into_inner().unwrap();
        let private = private.trim_end();
        assert_eq!(private.len(), 64);
        for output in [
            result.to_string(),
            serde_json::to_string(&f.shell.state().unwrap()).unwrap(),
            serde_json::to_string(&log(f.temp.path())).unwrap(),
            f.runner.diagnostics().join(" "),
            invoke(
                &f.shell,
                &f.runner,
                "s1.inspect.v1",
                json!({"object":{"kind":"Agent","name":"a"}}),
            )
            .to_string(),
        ] {
            assert!(!output.contains(private));
        }
    }
    assert_eq!(
        log(f.temp.path())
            .iter()
            .filter(|m| m["params"]["name"] == "run.v1")
            .count(),
        3
    );
    assert_private(&f);
}

#[test]
fn restart_cannot_adopt_a_gate_by_object_name() {
    let Fixture {
        temp,
        shell,
        runner,
    } = Fixture::new("success");
    let subject = id(&shell, "a");
    let schema = &shell.context.core_environment.scopes["core"].contracts["run.v1"]["spec"]["inputSchema"]
        ["properties"]["identity"]["properties"];
    let issued = shell.materialize_provider_identity(&json!({"materializeFor":subject,
        "environmentNames":schema["environment"]["required"],"fileNames":schema["files"]["required"]})).unwrap().unwrap();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let gate = runtime.block_on(Gate::start(GateOptions {
        cert: issued.files["tls.crt"].clone(),
        key: issued.files["tls.key"].clone(),
        client_root: None,
        auth: None,
        redirect: None,
        sse: false,
        count_file: None,
        get_events: false,
        delay_first: false,
        block_initialize: false,
        prime_events: false,
        hold_initialize_body: false,
    }));
    drop(issued);
    drop(runner);
    drop(shell);
    fs::write(temp.path().join("orphan-url"), &gate.url).unwrap();
    fs::write(temp.path().join("mode"), "orphan").unwrap();
    let shell = Arc::new(
        Shell::open(
            &temp.path().join("store"),
            boundary::context(&repository()).unwrap(),
            Config {
                controller_https_url: Some("https://controller.test/mcp".into()),
                pass_environment: vec!["CARGO_MANIFEST_DIR".into()],
                ..Config::default()
            },
        )
        .unwrap(),
    );
    let runner = Runner::for_test(&shell, PathBuf::from(env!("CARGO_BIN_EXE_conduit"))).unwrap();
    let reply = invoke(
        &shell,
        &runner,
        "core.set-up.v1",
        json!({"object":{"kind":"Resource","name":"provider"}}),
    );
    assert_eq!(outcome(&shell, &reply), "succeeded");
    let f = Fixture {
        temp,
        shell,
        runner,
    };
    f.setup();
    assert_eq!(
        run_part(&provider_status(&f))["diagnostics"][0]["ruleId"],
        "IFC-060"
    );
    assert!(f.runner.test_instance(&subject).is_none());
    let unbound = format!(
        "object {subject}: inspect-run.v1: no gate certificate is bound to the running Instance (IFC-060)"
    );
    assert!(f.runner.diagnostics().contains(&unbound));
    assert!(gate.received.lock().unwrap().is_empty());
    fs::write(f.temp.path().join("mode"), "success").unwrap();
    assert_eq!(outcome(&f.shell, &f.setup()), "succeeded");
    assert_eq!(outcome(&f.shell, &f.call()), "succeeded");
    assert!(gate.received.lock().unwrap().is_empty());
}

#[test]
fn placement_close_after_identity_withholds_provider_start_but_keeps_the_provider() {
    struct BeforeSend {
        shell: Arc<Shell>,
        runner: Arc<dyn Executor>,
    }
    impl Executor for BeforeSend {
        fn provider_call(
            &self,
            intent: &Value,
            identity: Option<&conduitd::RunIdentity>,
        ) -> conduitd::Result<conduitd::Execution> {
            if intent["operation"].as_str().unwrap().ends_with("#run.v1") {
                assert!(identity.is_some());
                let state = self.shell.state()?;
                let grant = state
                    .objects
                    .iter()
                    .find(|p| p["local_name"] == "local")
                    .unwrap();
                let reply = invoke(
                    &self.shell,
                    &MissingExecutor,
                    "access.close.v1",
                    json!({"conduit":grant["name"]}),
                );
                assert_eq!(outcome(&self.shell, &reply), "succeeded", "{reply}");
            }
            self.runner.provider_call(intent, identity)
        }
    }
    let fixture = Fixture::new("success");
    let callback: Arc<dyn Executor> = Arc::new(BeforeSend {
        shell: fixture.shell.clone(),
        runner: fixture.runner.executor(),
    });
    fixture
        .runner
        .set_completion_executor(Arc::downgrade(&callback));
    let reply = fixture.setup();
    assert!(reply.to_string().contains("CON-036"), "{reply}");
    let calls = log(fixture.temp.path());
    assert!(
        calls
            .iter()
            .any(|m| m["params"]["name"] == "inspect-run.v1")
    );
    assert!(!calls.iter().any(|m| m["params"]["name"] == "run.v1"));
    assert_eq!(fixture.runner.running_count(), 1);
    let s = fixture.shell.state().unwrap();
    let object = id(&fixture.shell, "a");
    let p = s
        .records
        .iter()
        .find(|r| {
            r["type"] == "access-decision"
                && r["data"]["object"] == object
                && r["data"]["placement"].is_string()
                && r["data"]["operation"]
                    .as_str()
                    .unwrap()
                    .ends_with("#set-up.v1")
        })
        .unwrap();
    assert_eq!(p["data"]["permitted"], true);
    assert!(s.records.iter().any(|r| r["type"] == "request-ended"
        && r["data"]["dispatched"] == false
        && r["data"]["placement"] == p["data"]["placement"]));
    assert!(!s.records.iter().any(|r| {
        r["type"] == "provider-call"
            && r["data"]["operation"]
                .as_str()
                .is_some_and(|op| op.ends_with("#run.v1"))
    }));
}
