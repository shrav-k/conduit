//! The direct role probes use an explicit test binding. The admission tests
//! obtain it through the signed controller path. Both use the private stdio double.
#[path = "provider_calls/admission.rs"]
mod admission;
mod conduitd_support;
use conduitd::runner::machine_provider::{
    Admission, Committed, Enclosing,
    Operation::{self, *},
    Provider, Report,
};
use uuid::Uuid;
#[path = "provider_calls/blocks.rs"]
mod blocks;
#[path = "../../controller/src/lifecycle/completion_fixture.rs"]
mod completion_fixture;
#[path = "provider_calls/inspection.rs"]
mod inspection;
mod run_v2;
mod runtime_support;
#[path = "provider_calls/source.rs"]
mod source;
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
    fs::read(path.join("messages"))
        .unwrap_or_default()
        .split_inclusive(|&byte| byte == b'\n')
        .filter(|line| line.ends_with(b"\n"))
        .map(|line| serde_json::from_slice(line).unwrap())
        .collect()
}

#[test]
fn log_ignores_a_partial_last_line() {
    let temp = tempfile::tempdir().unwrap();
    fs::write(
        temp.path().join("messages"),
        "{\"id\":1}\n{\"id\":2}\n{\"id\":",
    )
    .unwrap();
    assert_eq!(log(temp.path()), [json!({"id":1}), json!({"id":2})]);
}

struct Fixture {
    runner: Runner,
    shell: Arc<Shell>,
    temp: tempfile::TempDir,
}

impl Fixture {
    fn new(mode: &str) -> Self {
        Self::with_store(
            mode,
            if mode == "inspect-table" {
                Duration::from_secs(3)
            } else {
                wait_support::HANG
            },
            |_, s| s,
        )
    }

    fn with_store(
        mode: &str,
        initialize_timeout: Duration,
        prepare: impl FnOnce(&Path, Shell) -> Shell,
    ) -> Self {
        let temp = tempfile::tempdir().unwrap();
        fs::write(temp.path().join("mode"), mode).unwrap();
        let shell = Shell::open(
            &temp.path().join("store"),
            boundary::context(&repository()).unwrap(),
            Config {
                initialize_timeout,
                call_timeout: if mode == "inspect-table" {
                    Duration::from_secs(3)
                } else {
                    wait_support::HANG
                },
                ..Config::default()
            },
        )
        .unwrap();
        shell.submit(json!({"kind":"first-start","machine":conduitd::local_machine(BTreeMap::new()).unwrap()}), &MissingExecutor).unwrap();
        let shell = Arc::new(prepare(temp.path(), shell));
        Self::register(temp, shell)
    }

    fn register(temp: tempfile::TempDir, shell: Arc<Shell>) -> Self {
        let core = &shell.context.core_package;
        let ops = [
            "list-machines.v1",
            "start-instance.v1",
            "inspect-instance.v1",
            "stop-instance.v1",
        ]
        .map(|op| format!("{core}#{op}"));
        let api = "github.com/shrav-k/conduit/v0";
        let implementations = ops
            .iter()
            .map(|op| (op, "#provider-server"))
            .collect::<BTreeMap<_, _>>();
        let documents = json!([
            {"apiVersion":api,"kind":"Type","metadata":{"name":"test.v1"},"spec":{
                "family":"Agent","machine":{"kinds":["container-host"],"platforms":["linux/arm64"]},
                "schema":{"type":"object","properties":{"binding":{"type":"string"}},"required":["binding"]},
                "offers":["#test-cap.v1"],"implementation":{"#ping.v1":"#relative"}}},
            {"apiVersion":api,"kind":"Agent","metadata":{"name":"agent"},"spec":{"type":"#test.v1","config":{"binding":"own-only"}}},
            {"apiVersion":api,"kind":"Agent","metadata":{"name":"a"},"from":"agent","owner":"s1","machine":"guest"},
            {"apiVersion":api,"kind":"Type","metadata":{"name":"provider.v1"},"spec":{
                "family":"Resource","machine":{"kinds":["computer"],"platforms":["darwin/arm64","linux/amd64","linux/arm64"]},
                "schema":{"type":"object","properties":{"root":{"type":"string"}},"required":["root"]},
                "offers":[format!("{core}#machine-provider.v1")],"requires":[],"implementation":implementations,
                "records":{"inputs":true,"outputs":true}}},
            {"apiVersion":api,"kind":"Resource","metadata":{"name":"provider-template"},"spec":{"type":"#provider.v1","config":{"root":temp.path()}}},
            {"apiVersion":api,"kind":"Resource","metadata":{"name":"provider"},"from":"provider-template","owner":"core"},
            {"apiVersion":api,"kind":"Capability","metadata":{"name":"test-cap.v1"},"spec":{"operations":["#ping.v1"]}},
            {"apiVersion":api,"kind":"Operation","metadata":{"name":"ping.v1"},"spec":{"inputSchema":{"type":"object"},"outputSchema":{"type":"object"}}},
            {"apiVersion":api,"kind":"Fleet","metadata":{"name":"s1"},"from":format!("{core}#fleet")},
            {"apiVersion":api,"kind":"Type","metadata":{"name":"guest.v1"},"spec":{"family":"Machine","kind":"container-host","platforms":["linux/arm64"],"isolation":"container"}},
            {"apiVersion":api,"kind":"Machine","metadata":{"name":"guest-template"},"spec":{"type":"#guest.v1"}},
            {"apiVersion":api,"kind":"Machine","metadata":{"name":"guest"},"from":"guest-template","host":"local","platform":"linux/arm64"}
        ]);
        let mut manifest = json!({"apiVersion":api,"address":"example.org/registration",
            "implementations":{"relative":{"implements":["#ping.v1"]}}});
        // Strip libtest's banner. The private reader expects JSON starting at line one.
        manifest["implementations"]["provider-server"] = json!({"implements":ops,
            "environment":{"TEST_PROVIDER_DIR":"/root"},
            "command":["/bin/sh","-c",r#""$@" | while IFS= read -r line; do case "$line" in '{'*) printf '%s\n' "$line";; esac; done"#,
            "peer",std::env::current_exe().unwrap(),"--exact","scripted_runtime_provider","--ignored","--nocapture"]});
        manifest["implementations"]["relative"]["command"] = json!(["/unused-test-program"]);
        manifest["implementations"]["relative"]["environment"] = json!({"VISIBLE":"/binding"});
        let state = shell.state().unwrap();
        if state.trust.active().is_ok() {
            // The founded guest fixture needs signed creation of the provider
            // Resource before the independent Machine admission (PRP-001).
            let reply = conduitd::client_api::fixture::local(
                &shell,
                "management.register.v1",
                json!({"manifest":manifest,"documents":documents}),
            )
            .unwrap();
            assert_eq!(reply["isError"], false, "{reply}");
            assert_eq!(reply["structuredContent"]["state"], "applied", "{reply}");
        } else {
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
        }
        let runner =
            Runner::for_test(&shell, PathBuf::from(env!("CARGO_BIN_EXE_conduit"))).unwrap();

        Self {
            runner,
            shell,
            temp,
        }
    }

    fn mode(&self, value: &str) {
        fs::write(self.temp.path().join("mode"), value).unwrap();
    }
    fn admission(&self) -> Admission {
        Admission {
            machine: id(&self.shell, "guest"),
            host: id(&self.shell, "local"),
            platform: "linux/arm64".into(),
            isolation: "container".into(),
            runtime: "trial-runtime".into(),
        }
    }

    fn binding(&self, name: &str) -> Committed {
        let provider = id(&self.shell, "provider");
        let state = self.shell.state().unwrap();
        let p = state.objects.iter().find(|o| o["id"] == provider).unwrap();
        Committed {
            object: id(&self.shell, name),
            machine: id(&self.shell, "guest"),
            provider,
            revision: p["revision"].as_str().unwrap().into(),
            runtime: "trial-runtime".into(),
            epoch: self.shell.epoch().unwrap(),
            generation: self.runner.role_generation().unwrap(),
            instance: Uuid::now_v7().to_string(),
            attempt: Uuid::new_v4().to_string(),
        }
    }
    fn attach(&self, b: &Committed) -> Provider<'_> {
        self.runner
            .attach_provider(b.clone(), self.admission())
            .unwrap()
    }
    fn calls(&self) -> Vec<Value> {
        log(self.temp.path())
            .into_iter()
            .filter(|v| v["method"] == "tools/call")
            .map(|v| v["params"].clone())
            .collect()
    }
    fn send(&self, b: &Committed, op: Operation) -> Report {
        let root = id(&self.shell, "root");
        let r = self.attach(b).call(
            b,
            op,
            Some(Enclosing {
                invocation: "trial",
                caller: Some(&root),
            }),
        );
        let mapped =
            completion_fixture::Completion::from_role(r.record.clone(), r.observation.clone())
                .unwrap();
        let data = &mapped.record["data"];
        assert_eq!(r.record["subject"], b.object);
        assert_eq!(data["provider"], b.provider);
        assert_eq!(data["instance"], b.instance);
        assert_eq!(data["machine"], b.machine);
        assert_eq!(
            data["operation"],
            format!(
                "{}#{}-instance.v1",
                self.shell.context.core_package,
                match op {
                    Start => "start",
                    Inspect => "inspect",
                    Stop => "stop",
                }
            )
        );
        assert!(!r.record.to_string().contains("private child text"));
        r
    }
    fn ping(&self, b: &Committed, r: &Report) -> conduitd::Result<Value> {
        self.attach(b).bridge_call(b, r, "ping.v1", json!({}))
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
    if let Some(dir) = std::env::var_os("TEST_SOURCE_DIR") {
        return source::peer(Path::new(&dir));
    }
    assert!(
        std::env::var(&conduit_controller::run_variables()["isolationVariable"]).as_deref()
            == Ok("none")
    );
    conduitd::install_crypto_provider();
    let directory = PathBuf::from(std::env::var_os("TEST_PROVIDER_DIR").unwrap());
    // After EOF the next peer resumes at the first unconsumed row.
    let consumed = log(&directory)
        .iter()
        .filter(|v| v["params"]["name"] == "inspect-instance.v1")
        .count();
    let mut replies = std::cell::LazyCell::new(|| {
        let bytes = fs::read(directory.join("replies")).unwrap();
        serde_json::from_slice::<Vec<InspectionReply>>(&bytes)
            .unwrap()
            .into_iter()
            .skip(consumed)
    });
    fs::write(directory.join("peer"), std::process::id().to_string()).unwrap();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let prefix = "io.github.shrav-k.conduit/";
    let mut gate: Option<Gate> = None;
    let mut last_auth: Option<(String, String, Value)> = None;
    let mut last_gate_options: Option<GateOptions> = None;
    let mut previous = None;
    let mut replay: Option<Gate> = None;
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

        let args = &value["params"]["arguments"];
        let instance = &args["instance"];
        let provider = &value["params"]["_meta"][format!("{prefix}object")];
        if value["params"]["name"] == "start-instance.v1" {
            let identity = &args["identity"];
            let files = &identity["gate"];
            let workload = &identity["workload"];
            assert_eq!(workload.as_object().unwrap().len(), 4);
            assert!(workload.get("tls.key").is_none() && workload.get("CONDUIT_URL").is_none());
            assert!(files.get("token").is_none() && args.get("secrets").is_none());
            let object = files["objectUri"].as_str().unwrap().to_owned();
            if mode.starts_with("admitted-") {
                admission::check_delivery(args);
            }
            recorded["params"]["arguments"]
                .as_object_mut()
                .unwrap()
                .remove("identity");
            if mode != "repeat" && !mode.starts_with("admitted-reject-") {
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
                previous = last_gate_options.replace(options.clone());
                gate = Some(runtime.block_on(Gate::start(options)));
            }
        }
        let mut log = fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(directory.join("messages"))
            .unwrap();
        log.write_all(format!("{recorded}\n").as_bytes()).unwrap();
        let result = match method {
            "initialize" => {
                json!({"protocolVersion":value["params"]["protocolVersion"],"serverInfo":{"name":"provider-test","version":"1"},"capabilities":{"tools":{}}})
            }
            "server/discover" => {
                if mode == "admitted-hold-discovery" {
                    deadline("parent released discovery", || {
                        !directory.join("hold-discovery").try_exists().unwrap()
                    });
                }
                json!({"supportedVersions":["2026-07-28"],"serverInfo":{"name":"provider-test","version":"1"},"capabilities":{"extensions":if mode == "no-extension" { json!({}) } else { json!({format!("{prefix}implementation-interface"):{"revision":"v0"}}) }}})
            }
            "tools/call" => {
                let name = value["params"]["name"].as_str().unwrap();

                if let Some(cause) = mode.strip_prefix("admitted-reject-") {
                    assert_eq!(name, "start-instance.v1");
                    answer(
                        &value,
                        json!({"jsonrpc":"2.0","result":{"content":[],"isError":true,
                        "_meta":{format!("{prefix}outcome"):"failed",format!("{prefix}cause"):cause}}}),
                    );
                    continue;
                }
                if mode == "provider-eof" {
                    std::process::exit(0);
                }
                if name == "inspect-instance.v1" && mode == "inspect-table" {
                    // Log Silent before its timeout, but take its reply only after
                    // the parent has selected Lost. A mutable script would now give us EOF.
                    let hold = directory.join("hold-inspection");
                    deadline("parent selected the next inspection", || {
                        !hold.try_exists().unwrap()
                    });
                    let row = replies
                        .next()
                        .expect("inspection beyond the scripted replies");
                    if let Some(response) = row.response {
                        answer(&value, response);
                    }
                    if row.eof {
                        std::process::exit(0);
                    }
                    continue;
                }
                if (name == "inspect-instance.v1" && mode.starts_with("inspect-"))
                    || (name == "stop-instance.v1" && mode == "stop-missing-capability")
                    || (name == "start-instance.v1" && mode == "run-missing-capability")
                {
                    let scenario = if name == "inspect-instance.v1" {
                        mode.as_str()
                    } else {
                        "inspect-missing-capability"
                    };
                    let mut response = inspection::answer(scenario, prefix, true);
                    response["jsonrpc"] = json!("2.0");
                    answer(&value, response);
                    continue;
                }
                let mut stated = "succeeded";
                let mut error = false;
                let mut outputs;
                match name {
                    "inspect-instance.v1" => {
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

                        outputs = json!({"instance":instance,"source":provider,"observedAt":"2026-12-14T12:00:00Z","state":"stopped"});
                        if mode == "admitted-exited" {
                            gate.take();
                            outputs["exitCode"] = json!(0);
                        }
                        if mode == "admitted-held" {
                            deadline("parent released inspection", || {
                                !directory.join("hold-inspection").try_exists().unwrap()
                            });
                        }
                        if let Some(gate) = &gate {
                            outputs["state"] = json!("running");
                            if mode != "cached" {
                                outputs["url"] = json!(gate.url);
                            }
                            if mode == "replay" {
                                let mut old: GateOptions = previous.clone().unwrap();
                                old.count_file = Some(directory.join("replay-count"));
                                let wrong = replay
                                    .get_or_insert_with(|| runtime.block_on(Gate::start(old)));
                                outputs["url"] = json!(wrong.url);
                            }
                        } else if mode == "orphan" {
                            outputs["state"] = json!("running");
                            outputs["url"] =
                                json!(fs::read_to_string(directory.join("orphan-url")).unwrap());
                        }
                    }
                    "start-instance.v1" => {
                        outputs = json!({"instance":instance,"state":"running","existing":mode=="repeat"});
                        if mode != "no-url" {
                            outputs["url"] = json!(gate.as_ref().unwrap().url);
                        }
                        if mode == "unreachable" {
                            gate.take();
                        }
                        match mode.as_str() {
                            "failed" => {
                                stated = "failed";
                                error = true;
                            }
                            "unknown" => {
                                stated = "unknown";
                                error = true;
                            }
                            "contradiction" => error = true,
                            _ => {}
                        }
                    }
                    "stop-instance.v1" => {
                        outputs = json!({"instance":instance,"state":"stopped"});
                        gate.take();
                        if mode == "stop-failed" {
                            outputs =
                                json!({"diagnostics":[{"message":{"text":"private child text"}}]});
                            stated = "failed";
                            error = true;
                        }
                    }
                    _ => continue,
                }
                if name == "start-instance.v1"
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
    fs::write(directory.join("stdin-closed"), "").unwrap();
    if fs::read_to_string(directory.join("mode")).as_deref().ok() == Some("wait-on-eof") {
        // An uncooperative child exercises the role's bounded kill path.
        std::thread::park();
    }
}

// Keep the table's transport and envelope intact, including wrong IDs.
// Only replace the role unit test's shorthand IDs with this call's IDs.
fn answer(request: &Value, mut reply: Value) {
    if reply.get("id").is_none() {
        reply["id"] = request["id"].clone();
    }
    if reply["result"]["structuredContent"]["instance"] == "i" {
        let out = &mut reply["result"]["structuredContent"];
        out["instance"] = request["params"]["arguments"]["instance"].clone();
        out["source"] = request["params"]["_meta"]["io.github.shrav-k.conduit/object"].clone();
    }
    println!("{reply}");
    std::io::stdout().flush().unwrap();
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

// Keep one registered project per table. Each row still uses a new attempt,
// sends a real call and waits for EOF before replacing a closed session.
fn check_cases<const N: usize>(cases: [inspection::Case; N]) {
    let f = Fixture::new("inspect-table");
    // A timeout can return before the child reads its reply. Give it the whole sequence once.
    let replies = cases.map(|case| InspectionReply {
        response: case.reply(true),
        eof: case.eof(),
    });
    fs::write(
        f.temp.path().join("replies"),
        serde_json::to_vec(replies.as_slice()).unwrap(),
    )
    .unwrap();

    let hold = f.temp.path().join("hold-inspection");
    let delay_first = replies[0].response.is_none() && !replies[0].eof;
    if delay_first {
        fs::write(&hold, []).unwrap();
    }

    for (index, case) in cases.into_iter().enumerate() {
        let held_peer = (delay_first && index == 1).then(|| {
            let peer = peer_pid(&f);
            fs::remove_file(&hold).unwrap();
            peer
        });
        let r = f.send(&f.binding("a"), Inspect);
        case.check(&r.record["data"], &r.observation.unwrap_or(Value::Null));
        if let Some(peer) = held_peer {
            // A replacement peer could otherwise hide a premature EOF on Silent.
            assert_eq!(peer_pid(&f), peer, "Silent and Lost must use the same peer");
        }
        let calls = f.calls();
        assert_eq!(calls.len(), index + 1);
        assert_eq!(calls.last().unwrap()["name"], "inspect-instance.v1");
        if case.eof() {
            let pid = peer_pid(&f);
            // The filter can still hold stdout after the peer exits.
            deadline("inspection peer exited and reader observed EOF", || {
                gone(pid) && f.runner.test_machine_provider_closed()
            });
        }
    }
}

fn only_inspect(f: &Fixture) {
    let calls = f.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0]["name"], "inspect-instance.v1");
}
fn check_inspection(mode: &str, expected: &str) {
    let f = Fixture::new(mode);
    let b = f.binding("a");
    let r = f.send(&b, Inspect);
    inspection::check(&r.record["data"], expected, mode);
    assert_eq!(
        r.observation,
        (expected == "succeeded")
            .then(|| json!({"instance":b.instance,"source":b.provider,"state":"unknown"}))
    );
    only_inspect(&f);
}

fn expect(r: &Report, outcome: &str, rejection: bool) {
    let d = &r.record["data"];
    assert_eq!(d["outcome"], outcome, "{}", d["reason"]);
    assert_eq!(
        d.get("extensionRevision"),
        rejection.then_some(&json!("v0"))
    );
    assert!(!r.record.to_string().contains("private child text"));
    if outcome != "succeeded" {
        assert!(r.observation.is_none());
    }
}

fn private(f: &Fixture, r: &Report) {
    let export = f
        .shell
        .submit(json!({"kind":"export-records"}), &MissingExecutor)
        .unwrap();
    for output in [
        export.to_string(),
        serde_json::to_string(&f.shell.state().unwrap()).unwrap(),
        r.record.to_string(),
        json!(f.calls()).to_string(),
        f.runner.diagnostics().join(" "),
    ] {
        for marker in [
            "BEGIN CERTIFICATE",
            "PRIVATE KEY",
            "eyJhbGci",
            "private provider detail",
        ] {
            assert!(!output.contains(marker));
        }
    }
}

fn check_tuple(call: &Value, b: &Committed) {
    let args = &call["arguments"];
    assert_eq!(args["runtimeIdentity"], b.runtime);
    assert_eq!(args["machine"], b.machine);
    assert_eq!(args["object"], b.object);
    assert_eq!(args["instance"], b.instance);
}

#[test]
fn runtime_provider_setup_discovers_materializes_bridges_and_drop_ends_bridge() {
    let f = Fixture::new("success");
    let b = f.binding("a");
    let started = f.send(&b, Start);
    expect(&started, "succeeded", false);
    let inspected = f.send(&b, Inspect);
    expect(&inspected, "succeeded", false);
    let messages = log(f.temp.path());
    let methods: Vec<_> = messages
        .iter()
        .filter_map(|m| m["method"].as_str())
        .filter(|name| matches!(*name, "server/discover" | "tools/call"))
        .collect();
    assert_eq!(
        methods,
        [
            "server/discover",
            "tools/call",
            "server/discover",
            "tools/call"
        ]
    );
    let calls = f.calls();
    assert_eq!(calls[0]["name"], "start-instance.v1");
    assert_eq!(calls[1]["name"], "inspect-instance.v1");
    let prefix = &f.shell.context.meta_prefix;
    for call in &calls {
        check_tuple(call, &b);
        let meta = &call["_meta"];
        assert_eq!(meta.as_object().unwrap().len(), 8);
        assert_eq!(meta[format!("{prefix}object")], b.provider);
        assert_eq!(meta[format!("{prefix}revision")], b.revision);
        assert_eq!(meta[format!("{prefix}invocation")], "trial");
        assert_eq!(meta[format!("{prefix}caller")], id(&f.shell, "root"));
        assert_eq!(
            meta[format!("{prefix}config")]["root"],
            f.temp.path().to_str().unwrap()
        );
        assert_eq!(
            meta[format!("{prefix}operation")],
            format!(
                "{}#{}",
                f.shell.context.core_package,
                call["name"].as_str().unwrap()
            )
        );
        assert_eq!(
            meta["io.modelcontextprotocol/protocolVersion"],
            "2026-07-28"
        );
        assert_eq!(
            meta["io.modelcontextprotocol/clientCapabilities"]["extensions"]
                [format!("{prefix}implementation-interface")]["revision"],
            "v0"
        );
    }
    assert_eq!(
        calls[0]["arguments"]["environment"],
        json!({"VISIBLE":"own-only"})
    );
    assert_eq!(f.runner.running_count(), 0);
    assert!(
        f.ping(&b, &inspected)
            .unwrap()
            .get("structuredContent")
            .is_some()
    );
    private(&f, &started);
    let pid = peer_pid(&f);
    drop(f.runner);
    deadline("provider exited", || gone(pid));
}

fn peer_pid(f: &Fixture) -> i32 {
    fs::read_to_string(f.temp.path().join("peer"))
        .unwrap()
        .parse()
        .unwrap()
}
fn gone(pid: i32) -> bool {
    unsafe { libc::kill(pid, 0) != 0 }
}

#[test]
fn runtime_provider_reason_reads_as_unknown() {
    for mode in ["reason-refused", "reason-unavailable"] {
        let f = Fixture::new(mode);
        let r = f.send(&f.binding("a"), Start);
        expect(&r, "unknown", false);
        assert!(
            r.record["data"]["reason"]
                .as_str()
                .unwrap()
                .contains("OPS-007")
        );
        private(&f, &r);
    }
}

#[test]
fn runtime_provider_failures_discovery_and_tls_refusal_map_reports() {
    for (mode, expected) in [
        ("failed", "failed"),
        ("unknown", "unknown"),
        ("contradiction", "unknown"),
        ("no-url", "succeeded"),
        ("self-signed", "succeeded"),
        ("no-extension", "unavailable"),
    ] {
        let f = Fixture::new(mode);
        let b = f.binding("a");
        let r = f.send(&b, Start);
        expect(&r, expected, false);
        if mode == "no-extension" {
            assert!(f.calls().is_empty());
            assert_eq!(
                log(f.temp.path())
                    .iter()
                    .filter(|m| m["method"] == "server/discover")
                    .count(),
                1
            );
            assert!(
                r.record["data"]["reason"]
                    .as_str()
                    .unwrap()
                    .contains("implementation-interface v0")
            );
        }
        if expected == "succeeded" {
            assert!(f.ping(&b, &r).is_err());
            assert_eq!(r.observation.unwrap()["state"], "running");
            assert_eq!(
                fs::read_to_string(f.temp.path().join("gate-count")).unwrap(),
                "0"
            );
        }
    }
}

#[test]
fn runtime_provider_unproved_url_reports_the_part_unavailable() {
    let f = Fixture::new("self-signed");
    let b = f.binding("a");
    let r = f.send(&b, Start);
    expect(&r, "succeeded", false);
    let error = f.ping(&b, &r).unwrap_err();
    assert!(!error.contains("://"));
    assert_eq!(r.observation.as_ref().unwrap()["state"], "running");
    assert!(r.observation.as_ref().unwrap()["url"].is_string());
    assert_eq!(
        fs::read_to_string(f.temp.path().join("gate-count")).unwrap(),
        "0"
    );
    expect(&f.attach(&b).call(&b, Stop, None), "succeeded", false);
    assert_eq!(
        f.calls()
            .iter()
            .filter(|m| m["name"] == "stop-instance.v1")
            .count(),
        1
    );
}

#[test]
fn a_provider_runs_identity_copy_and_bridge_entry_are_removed() {
    let f = Fixture::new("success");
    let b = f.binding("a");
    let names = |name: &str| {
        fs::read_dir(f.temp.path().join("store").join(name))
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect::<std::collections::BTreeSet<_>>()
    };
    // The private child needs no native run directory.
    let run_dirs = || {
        f.temp
            .path()
            .join("store/runs")
            .exists()
            .then(|| names("runs"))
    };
    let runs = run_dirs();
    let before = groups(&f);
    let r = f.send(&b, Start);
    f.ping(&b, &r).unwrap();
    assert_eq!(run_dirs(), runs);
    expect(&f.send(&b, Stop), "succeeded", false);
    let end = Instant::now() + Duration::from_secs(60);
    while groups(&f) != before || !names("http-bridges").is_empty() {
        assert!(Instant::now() < end, "bridge cleanup deadline");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(run_dirs(), runs);
}

#[test]
fn recheck_extension_run() {
    let f = Fixture::new("run-missing-capability");
    expect(&f.send(&f.binding("a"), Start), "failed", true);
}

fn check_stop(mode: &str, autonomous: bool) {
    let f = Fixture::new("success");
    let b = f.binding("a");
    let r = f.send(&b, Start);
    expect(&r, "succeeded", false);
    if !autonomous {
        f.ping(&b, &r).unwrap();
    }
    f.mode(mode);
    // Explicitly call K while the lease is live. The separate lapse tests
    // check whether the runner actually delivers this cleanup on its own.
    let stopped = if autonomous {
        f.attach(&b).call(&b, Stop, None)
    } else {
        f.send(&b, Stop)
    };
    expect(
        &stopped,
        if mode == "success" {
            "succeeded"
        } else {
            "failed"
        },
        mode == "stop-missing-capability",
    );
    let calls = f.calls();
    assert_eq!(calls.len(), 2);
    let stop = &calls[1];
    assert_eq!(stop["name"], "stop-instance.v1");
    check_tuple(stop, &b);
    assert_eq!(
        stop["_meta"][format!("{}object", f.shell.context.meta_prefix)],
        b.provider
    );
    for k in ["invocation", "caller"] {
        assert_eq!(
            stop["_meta"]
                .get(format!("{}{k}", f.shell.context.meta_prefix))
                .is_none(),
            autonomous
        );
        assert_eq!(stopped.record["data"].get(k).is_none(), autonomous);
    }
    if autonomous {
        let mapped = completion_fixture::Completion::from_role(
            stopped.record.clone(),
            stopped.observation.clone(),
        )
        .unwrap();
        assert_eq!(mapped.extension_rejected, mode == "stop-missing-capability");
        assert!(!f.runner.test_renewal(300, 30, false));
        assert_eq!(
            stopped.record["data"]["operation"],
            format!("{}#stop-instance.v1", f.shell.context.core_package)
        );
    }
}

#[test]
fn runtime_provider_retirement_stops_bridge_and_keeps_provider_stop_outcome() {
    for mode in ["success", "stop-failed", "stop-missing-capability"] {
        check_stop(mode, false);
    }
}
#[test]
fn recheck_extension_retirement() {
    check_stop("stop-missing-capability", false);
}
#[test]
fn recheck_extension_on_lease_loss() {
    check_stop("stop-missing-capability", true);
}

#[test]
fn runtime_provider_inspection_repairs_ended_session_and_refuses_changed_unproved_url() {
    let f = Fixture::new("success");
    let b = f.binding("a");
    f.ping(&b, &f.send(&b, Start)).unwrap();
    f.mode("ended-session");
    let repaired = f.send(&b, Inspect);
    f.ping(&b, &repaired).unwrap();
    assert_eq!(repaired.observation.unwrap()["instance"], b.instance);
    f.mode("bad-inspect");
    let changed = f.send(&b, Inspect);
    assert!(f.ping(&b, &changed).is_err());
    assert!(!f.temp.path().join("bad-gate-count").exists());
    assert_eq!(changed.observation.as_ref().unwrap()["state"], "running");
    assert_eq!(
        f.calls()
            .iter()
            .filter(|m| m["name"] == "start-instance.v1")
            .count(),
        1
    );
    private(&f, &changed);
}
fn replacement(mode: &str, proved: bool) {
    let f = Fixture::new("success");
    let b = f.binding("a");
    let start = f.send(&b, Start);
    f.ping(&b, &start).unwrap();
    f.mode(mode);
    let r = f.send(&b, Inspect);
    expect(&r, "succeeded", false);
    assert!(f.ping(&b, &r).is_err());
    let observation = r.observation.as_ref().unwrap();
    assert_eq!(observation["state"], "running");
    assert!(observation["observedAt"].is_string());
    assert_eq!(
        observation["url"] == start.observation.unwrap()["url"],
        !proved
    );
    assert_eq!(f.temp.path().join("replacement-count").exists(), proved);
}
#[test]
fn runtime_provider_reproves_an_explicitly_repeated_url() {
    replacement("reused-unproved", false);
}
#[test]
fn runtime_provider_preserves_running_when_proved_endpoint_fails_initialize() {
    replacement("failed-mcp-initialize", true);
}

// These probes keep the original delivery/cleanup assertions. A red result
// identifies missing ownership in the trial, even if K parsed the reply.
fn stop_count(f: &Fixture) -> usize {
    f.calls()
        .iter()
        .filter(|m| m["name"] == "stop-instance.v1")
        .count()
}
#[test]
fn lease_end_closes_provider_stdin_then_waits_then_kills() {
    let f = Fixture::new("success");
    let b = f.binding("a");
    expect(&f.send(&b, Start), "succeeded", false);
    let pid = peer_pid(&f);
    f.mode("wait-on-eof");
    assert!(!f.runner.test_renewal(300, 30, false));
    deadline("old provider child exited after grace", || gone(pid));
    assert!(f.temp.path().join("stdin-closed").is_file());
    assert_eq!(stop_count(&f), 1);
}

#[test]
fn lease_lapse_stops_through_original_provider_and_detaches_bridge() {
    let f = Fixture::new("success");
    let b = f.binding("a");
    f.ping(&b, &f.send(&b, Start)).unwrap();
    let r = f.send(&b, Inspect);
    assert_eq!(r.observation.unwrap()["instance"], b.instance);
    let pid = peer_pid(&f);
    assert!(!f.runner.test_renewal(300, 30, false));
    deadline("old provider child exited", || gone(pid));
    assert!(
        fs::read_dir(f.temp.path().join("store/http-bridges"))
            .unwrap()
            .next()
            .is_none()
    );
    assert_eq!(
        stop_count(&f),
        1,
        "lease lapse must deliver one autonomous stop"
    );
    let calls = f.calls();
    let stop = calls.last().unwrap();
    check_tuple(stop, &b);
    for field in ["invocation", "caller"] {
        assert!(
            stop["_meta"]
                .get(format!("{}{field}", f.shell.context.meta_prefix))
                .is_none()
        );
    }
}
fn blocked_bridge(lapse: bool) {
    let f = Fixture::with_store("blocked-initialize", Duration::from_secs(30), |_, s| s);
    let b = f.binding("a");
    let r = f.send(&b, Start);
    expect(&r, "succeeded", false);
    let pid = peer_pid(&f);
    std::thread::scope(|scope| {
        let bridge = scope.spawn(|| f.ping(&b, &r));
        let reached =
            || fs::read_to_string(f.temp.path().join("gate-count")).is_ok_and(|v| v == "1");
        deadline("initialization at the gate", || {
            reached() || bridge.is_finished()
        });
        assert!(reached());
        if lapse {
            assert!(!f.runner.test_renewal(300, 300, false));
        } else {
            f.runner
                .cancel_setup_parts(&json!({"epoch":b.epoch,"invocation":"trial"}))
                .unwrap();
            let end = Instant::now() + Duration::from_secs(10);
            while !bridge.is_finished() {
                assert!(Instant::now() < end, "cancelled bridge did not end in 10s");
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        assert!(bridge.join().unwrap().is_err());
    });
    assert!(
        fs::read_dir(f.temp.path().join("store/http-bridges"))
            .unwrap()
            .next()
            .is_none()
    );
    if lapse {
        deadline("provider exit after lapse", || gone(pid));
    } else {
        assert!(!gone(pid));
    }
    assert_eq!(
        f.calls()
            .iter()
            .filter(|m| m["name"] == "start-instance.v1")
            .count(),
        1
    );
    assert_eq!(
        stop_count(&f),
        usize::from(lapse),
        "lease stop or cancellation"
    );
}
#[test]
fn lease_lapse_stops_the_run_behind_an_initializing_bridge() {
    blocked_bridge(true);
}
#[test]
fn runtime_provider_cancel_during_bridge_initialize_ends_group_without_stopping_provider_run() {
    blocked_bridge(false);
}

// V-16g (906684c7). A valid leaf for the same object can still be wrong.
#[test]
fn runtime_provider_distinguishes_unreachable_missing_and_unstarted_gates() {
    let f = Fixture::new("unreachable");
    let b = f.binding("a");
    let r = f.send(&b, Start);
    expect(&r, "succeeded", false);
    let unreachable = f.ping(&b, &r).unwrap_err();
    f.mode("success");
    let fresh = f.binding("a");
    f.ping(&fresh, &f.send(&fresh, Start)).unwrap();
    f.mode("cached");
    let missing = f.ping(&fresh, &f.send(&fresh, Inspect)).unwrap_err();
    let blocked = Fixture::new("success");
    let k = blocked.binding("a");
    fs::write(blocked.temp.path().join("store/http-bridges"), b"blocked").unwrap();
    let unstarted = blocked.ping(&k, &blocked.send(&k, Start)).unwrap_err();
    assert!(
        unreachable.contains("IFC-017")
            && missing.contains("IFC-060")
            && unstarted.contains("could not be started"),
        "distinct gate diagnoses required: {unreachable} / {missing} / {unstarted}"
    );
}
#[test]
fn repeated_start_selects_the_instance_and_inspection_rejects_the_other_leaf() {
    let f = Fixture::new("success");
    let first = f.binding("a");
    let start = f.send(&first, Start);
    assert_eq!(start.observation.as_ref().unwrap()["existing"], false);
    f.ping(&first, &start).unwrap();
    f.mode("repeat");
    let repeated = f.send(&first, Start);
    assert_eq!(repeated.observation.as_ref().unwrap()["existing"], true);
    f.ping(&first, &repeated).unwrap();
    expect(&f.send(&first, Stop), "succeeded", false);
    f.mode("replace");
    let next = f.binding("a");
    assert_ne!(first.instance, next.instance);
    let replacement = f.send(&next, Start);
    assert_eq!(replacement.observation.as_ref().unwrap()["existing"], false);
    f.ping(&next, &replacement).unwrap();
    f.ping(&next, &f.send(&next, Inspect)).unwrap();
    f.mode("replay");
    let mut accepted = 0;
    for _ in 0..2 {
        let replay = f.send(&next, Inspect);
        assert_eq!(
            replay.observation.as_ref().unwrap()["instance"],
            next.instance
        );
        accepted += usize::from(f.ping(&next, &replay).is_ok());
    }
    let requests =
        fs::read_to_string(f.temp.path().join("replay-count")).unwrap_or_else(|_| "0".into());
    f.mode("success");
    f.ping(&next, &f.send(&next, Inspect)).unwrap();
    assert_eq!(
        f.calls()
            .iter()
            .filter(|m| m["name"] == "start-instance.v1")
            .count(),
        3
    );
    private(&f, &replacement);
    assert_eq!(
        (accepted, requests.as_str()),
        (0, "0"),
        "accepted replays and requests at predecessor"
    );
}
#[test]
fn restart_cannot_adopt_a_gate_by_object_name() {
    let f = Fixture::new("success");
    let b = f.binding("a");
    let start = f.send(&b, Start);
    let url = start.observation.unwrap()["url"]
        .as_str()
        .unwrap()
        .to_owned();
    // Keep the old peer serving a real signed endpoint. A fresh role has
    // no bound leaf, even when the provider names the right object and ID.
    fs::write(f.temp.path().join("orphan-url"), url).unwrap();
    f.mode("orphan");
    let runner = Runner::new(
        &f.shell,
        &f.temp.path().join("fresh-role"),
        PathBuf::from(env!("CARGO_BIN_EXE_conduit")),
    )
    .unwrap();
    let binding = Committed {
        generation: runner.role_generation().unwrap(),
        ..b
    };
    let p = runner
        .attach_provider(binding.clone(), f.admission())
        .unwrap();
    let orphan = p.call(&binding, Inspect, None);
    expect(&orphan, "succeeded", false);
    let adopted = p
        .bridge_call(&binding, &orphan, "ping.v1", json!({}))
        .is_ok();
    let requests = fs::read_to_string(f.temp.path().join("gate-count")).unwrap();
    assert_eq!(
        (adopted, requests.as_str()),
        (false, "0"),
        "adoption and requests at unbound gate"
    );
}

fn runs_row(block: &Value) -> bool {
    <rmcp::model::ContentBlock as serde::Deserialize>::deserialize(block).is_ok()
}

#[test]
fn machine_provider_child_is_not_a_workload_instance() {
    let f = Fixture::new("success");
    let b = f.binding("a");
    let before = f.shell.state().unwrap().instances.clone();
    let mut admission = f.admission();
    admission.host = b.machine.clone();
    let Err(why) = f.runner.attach_provider(b.clone(), admission) else {
        panic!("invalid host accepted")
    };
    assert!(why.contains("MCH-019") && why.contains("CTR-019"), "{why}");
    let mut wrong = b.clone();
    wrong.object = b.provider.clone();
    let r = f.send(&wrong, Start);
    assert!(
        r.record["data"]["reason"]
            .as_str()
            .unwrap()
            .contains("MCH-001")
    );
    assert_eq!(f.shell.state().unwrap().instances, before);
    assert!(f.runner.test_instance(&b.provider).is_none());
}

#[test]
fn provider_child_exit_requires_reinspection_without_ending_the_instance() {
    let f = Fixture::new("success");
    let b = f.binding("a");
    let live = f.send(&b, Start);
    expect(&live, "succeeded", false);
    let pid = peer_pid(&f);
    f.mode("provider-eof");
    expect(&f.send(&b, Inspect), "unknown", false);
    deadline("disconnected provider reaped", || gone(pid));
    f.mode("success");
    let refused = f.ping(&b, &live).unwrap_err();
    assert!(refused.contains("MCH-036"), "{refused}");
    assert_ne!(peer_pid(&f), pid);
    assert_eq!(stop_count(&f), 0);
}
