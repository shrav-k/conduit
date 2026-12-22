//! Empty store through authenticated admission, placement and the supervised role.
use super::*;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::Utc;
use conduit_controller::{
    admission::{Confirmation, HostChallenge, HostResponse, RuntimeReading},
    instances::{self, Key},
    machines::{self, Fact},
};
use conduitd::{
    client_api::{GuestReader, fixture},
    server::{self, ServingExecutor},
};

const PIN: &str = "trial-runtime";

struct Local;
impl GuestReader for Local {
    fn read(&self, ch: &HostChallenge) -> Option<HostResponse> {
        Some(ch.bind(RuntimeReading {
            host: ch.host().into(),
            guest: ch.guest().into(),
            runtime: PIN.into(),
            channel: "local".into(),
            completed: vec!["host-runtime".into()],
        }))
    }
}

// Inspect only the synthetic delivery in the child. The child removes the
// entire identity before logging the call.
pub(super) fn check_delivery(args: &Value) {
    let workload = &args["identity"]["workload"];
    let gate = &args["identity"]["gate"];
    for name in ["ca.crt", "jwks.json", "controller-id", "token"] {
        assert!(workload[name].is_string());
    }
    for name in [
        "tls.crt",
        "tls.key",
        "objectUri",
        "jwks.json",
        "controller-id",
    ] {
        assert!(gate[name].is_string());
    }
    assert_eq!(gate.as_object().unwrap().len(), 5);
    assert!(args["environment"].get("CONDUIT_URL").is_none());
    assert!(
        workload["controller-id"]
            .as_str()
            .unwrap()
            .starts_with("spiffe://")
    );
    let payload = workload["token"]
        .as_str()
        .unwrap()
        .split('.')
        .nth(1)
        .unwrap();
    let claims: Value = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(payload).unwrap()).unwrap();
    assert!(claims["aud"] == json!([workload["controller-id"]]));
    assert!(claims["sub"] == gate["objectUri"]);
    assert!(
        gate["objectUri"]
            .as_str()
            .unwrap()
            .ends_with(&format!("/object/{}", args["object"].as_str().unwrap()))
    );
}

struct Guest {
    runtime: tokio::runtime::Runtime,
    fixture: Fixture,
}

impl Guest {
    fn admitted() -> Self {
        let temp = tempfile::tempdir().unwrap();
        fs::write(temp.path().join("mode"), "admitted-success").unwrap();
        let store = temp.path().join("store");
        let address = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap();
        let url = format!("http://{address}/mcp");
        conduitd_support::initialize_here(&store, &url);
        let shell = Arc::new(
            Shell::open_with_role(
                &store,
                boundary::context(&repository()).unwrap(),
                Config {
                    controller_url: url,
                    initialize_timeout: wait_support::HANG,
                    call_timeout: wait_support::HANG,
                    ..Config::default()
                },
                Some(&temp.path().join("config")),
            )
            .unwrap(),
        );
        let fixture = Fixture::register(temp, shell.clone());
        let executor = Arc::new(ServingExecutor::new(fixture.runner.executor()));
        let completion: Arc<dyn Executor> = executor.clone();
        fixture
            .runner
            .set_completion_executor(Arc::downgrade(&completion));
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        runtime.spawn(server::serve_with_ready(
            shell.clone(),
            executor,
            tokio_util::sync::CancellationToken::new(),
            move || tx.send(()).unwrap(),
        ));
        rx.recv_timeout(wait_support::HANG).unwrap();
        let g = Self { runtime, fixture };
        // A provider has its own readiness and revision. Establish both
        // before checking that setup is withheld for the unadmitted guest.
        let provider = g.call(
            "core.set-up.v1",
            json!({"object":{"kind":"Resource","name":"provider"}}),
        );
        assert_eq!(outcome(&shell, &provider), "succeeded", "{provider}");
        let provider_id = id(&shell, "provider");
        let registered = shell.state().unwrap();
        let resource = registered
            .objects
            .iter()
            .find(|o| o["id"] == provider_id)
            .unwrap();
        assert_eq!(resource["state"], "ready");
        assert!(resource["revision"].is_string());
        assert!(g.fixture.runner.test_instance(&provider_id).is_none());
        let fleet = g.call(
            "management.set-up.v1",
            json!({"object":{"kind":"Fleet","name":"s1"}}),
        );
        assert_eq!(outcome(&shell, &fleet), "succeeded", "{fleet}");
        let before = shell.state().unwrap();
        let denied = g.setup();
        assert!(denied.to_string().contains("MCH-009"), "{denied}");
        assert_eq!(before.instances, shell.state().unwrap().instances);
        assert!(g.fixture.calls().is_empty());
        let supplied = g.fixture.binding("a");
        assert!(instances::recorded_key(&before, &supplied.instance).is_none());
        let why = g
            .fixture
            .runner
            .attach_provider(supplied, g.fixture.admission())
            .err()
            .expect("registered guest accepted an untracked reservation");
        assert!(why.contains("INST-008"), "{why}");
        assert!(g.fixture.calls().is_empty());
        let reply = g.report(PIN, true);
        let action = reply["pendingAction"][0].as_str().unwrap();
        shell.attach_guest_reader(Arc::new(Local)).unwrap();
        shell.prove_guest(action, Utc::now()).unwrap();
        let review = g
            .runtime
            .block_on(fixture::review_guest(&store, action))
            .unwrap();
        assert!(
            review["items"]
                .as_array()
                .unwrap()
                .iter()
                .any(|item| item["current"] == true
                    && item["item"]["value"]["response"]["runtimeIdentity"] == PIN)
        );
        let answer = g.call("management.admit-machine.v1", json!({"action":action}));
        assert_eq!(outcome(&shell, &answer), "succeeded", "{answer}");
        assert_eq!(
            machines::admitted_runtime(&shell.state().unwrap(), &id(&shell, "guest")),
            Some(PIN)
        );
        assert!(g.fixture.calls().is_empty());
        g
    }

    fn report(&self, runtime: &str, confirm: bool) -> Value {
        let s = &self.fixture.shell;
        let now = Utc::now();
        let issue = s
            .observe_guest(&id(s, "guest"), confirm.then(Confirmation::default), now)
            .unwrap();
        let ticket = serde_json::from_value(issue["observation"].clone()).unwrap();
        let facts = [
            ("os", json!("linux")),
            ("arch", json!("arm64")),
            ("runtimeIdentity", json!(runtime)),
            ("reachable", json!(true)),
        ]
        .map(|(name, value)| Fact {
            name: name.into(),
            value,
            observed_at: now.to_rfc3339(),
        });
        let reply = s
            .report_guest(&ticket, &id(s, "local"), &facts, now)
            .unwrap();
        assert_eq!(reply["accepted"], true, "{reply}");
        reply
    }

    fn call(&self, tool: &str, args: Value) -> Value {
        self.runtime
            .block_on(fixture::call(
                &self.fixture.temp.path().join("store"),
                Some(tool),
                args,
                None,
            ))
            .unwrap()
    }
    fn setup(&self) -> Value {
        self.call(
            "s1.set-up.v1",
            json!({"object":{"kind":"Agent","name":"a"}}),
        )
    }
    fn inspect(&self, k: &Key) -> Value {
        let r = self.call("s1.inspect.v1", json!({"instance":k.instance}));
        assert_eq!(r["isError"], false, "{r}");
        r["structuredContent"].clone()
    }
    fn start(&self) -> Key {
        let f = &self.fixture;
        let started = self.setup();
        assert_eq!(
            outcome(&f.shell, &started),
            "succeeded",
            "{started} {:?}",
            f.runner.diagnostics()
        );
        let provider = id(&f.shell, "provider");
        let state = f.shell.state().unwrap();
        let keys = instances::live_for_provider(&state, &provider);
        assert_eq!(keys.len(), 1);
        let k = keys.into_iter().next().unwrap();
        assert_eq!(k.object, id(&f.shell, "a"));
        assert_eq!(k.machine, id(&f.shell, "guest"));
        assert_eq!(k.provider, provider);
        assert_eq!(k.runtime.as_deref(), Some(PIN));
        assert_eq!(
            f.runner.test_instance(&k.object).unwrap().to_string(),
            k.instance
        );
        assert_eq!(
            f.runner.test_instance_isolation(&k.object).as_deref(),
            Some("container")
        );
        assert!(f.runner.test_instance(&provider).is_none());
        assert!(instances::workload(&state, &k).is_ok());
        k
    }
    fn check_calls(&self, key: &Key, ops: &[&str]) {
        let f = &self.fixture;
        let calls = f.calls();
        assert_eq!(calls.len(), ops.len());
        let prefix = &f.shell.context.meta_prefix;
        let s = f.shell.state().unwrap();
        let provider = s.objects.iter().find(|o| o["id"] == key.provider).unwrap();
        for (call, op) in calls.iter().zip(ops) {
            assert_eq!(call["name"], *op);
            let args = &call["arguments"];
            assert_eq!(args["runtimeIdentity"], PIN);
            assert_eq!(args["object"], key.object);
            assert_eq!(args["machine"], key.machine);
            assert_eq!(args["instance"], key.instance);
            assert!(!args.to_string().contains(&f.shell.config.controller_url));
            let meta = &call["_meta"];
            assert_eq!(meta[format!("{prefix}object")], key.provider);
            assert_eq!(meta[format!("{prefix}revision")], provider["revision"]);
            assert_eq!(meta[format!("{prefix}config")], provider["config"]);
            for name in ["conduit", "filters", "idempotencyKey"] {
                assert!(meta.get(format!("{prefix}{name}")).is_none());
            }
        }
        let records = json!(s.records).to_string();
        for private in [
            "BEGIN CERTIFICATE",
            "PRIVATE KEY",
            "eyJhbGci",
            "private child text",
        ] {
            assert!(!records.contains(private));
        }
    }
}

const START: &str = "start-instance.v1";
const INSPECT: &str = "inspect-instance.v1";
const STOP: &str = "stop-instance.v1";

#[test]
fn s4_guest_original_provider_inspection_and_retirement() {
    let g = Guest::admitted();
    let k = g.start();
    let f = &g.fixture;
    let pid = peer_pid(f);
    let blocked = g.call(
        "core.retire.v1",
        json!({"object":{"kind":"Resource","name":"provider"}}),
    );
    assert!(
        blocked.to_string().contains("PRV-013") && blocked.to_string().contains(&k.instance),
        "{blocked}"
    );
    g.check_calls(&k, &[START]);
    let again = g.setup();
    assert_eq!(outcome(&f.shell, &again), "succeeded", "{again}");
    g.check_calls(&k, &[START, INSPECT]);
    let retired = g.call(
        "s1.retire.v1",
        json!({"object":{"kind":"Agent","name":"a"}}),
    );
    assert_eq!(outcome(&f.shell, &retired), "succeeded", "{retired}");
    g.check_calls(&k, &[START, INSPECT, STOP]);
    assert_eq!(peer_pid(f), pid);
    // A retired Agent is no longer an inspection target. Its retained
    // Instance record still proves the end, independently of the call.
    let state = f.shell.state().unwrap();
    let end = state
        .records
        .iter()
        .rev()
        .find(|r| {
            r["type"] == "object-change"
                && r["data"]["action"] == "instance-state"
                && r["data"]["instance"] == k.instance
        })
        .unwrap();
    assert_eq!(end["subject"], k.object);
    assert_eq!(end["data"]["state"], "ended");
    assert_eq!(end["data"]["endCause"], "retired");
    let hidden = g.call("s1.inspect.v1", json!({"instance":k.instance}));
    assert_eq!(
        hidden["structuredContent"]["diagnostics"][0]["ruleId"],
        "INST-012"
    );
    for call in f.calls() {
        let meta = &call["_meta"];
        let prefix = &f.shell.context.meta_prefix;
        assert_eq!(meta[format!("{prefix}caller")], id(&f.shell, "root"));
        assert!(meta[format!("{prefix}invocation")].is_string());
    }
}

#[test]
fn s4_guest_mismatch_fences_the_lease_and_late_reports() {
    let g = Guest::admitted();
    let k = g.start();
    let f = &g.fixture;
    let before = f.shell.state().unwrap();
    g.report("substitute", false);
    let changed = f.shell.state().unwrap();
    assert_eq!(changed.objects, before.objects);
    let disk = conduitd::store_checks::committed_document(&f.temp.path().join("store"));
    assert!(disk["machine_reports"] == json!(changed.machine_reports));
    assert!(disk["instances"] == json!(changed.instances));
    assert!(disk["journal"] == json!(changed.journal));
    assert!(disk["records"] == json!(changed.records));
    assert!(changed.journal.iter().any(|e| e.kind == "instance-state"
        && e.change["instance"] == k.instance
        && e.change["state"] == "lost"));
    assert_eq!(changed.records.len(), before.records.len() + 1);
    let event = changed.records.last().unwrap();
    assert_eq!(event["subject"], k.object);
    assert_eq!(event["data"]["instance"], k.instance);
    assert_eq!(event["data"]["evidence"], "runtime-changed");
    assert!(instances::workload(&changed, &k).is_err());
    assert!(instances::live_for_provider(&changed, &k.provider).is_empty());
    g.report(PIN, false);
    assert!(machines::admitted_runtime(&f.shell.state().unwrap(), &k.machine).is_none());
    for observation in [
        json!({"state":"running"}),
        json!({"state":"ended","end":{"endCause":"exited"}}),
    ] {
        let late = f
            .shell
            .submit(
                json!({"kind":"instance-observed","key":k,"observation":observation}),
                &MissingExecutor,
            )
            .unwrap();
        assert_eq!(late["accepted"], false);
    }
    let view = g.inspect(&k);
    assert_eq!(view["state"], "lost", "{view}");
    assert_eq!(view["evidence"], "runtime-changed");
    assert!(view.get("endCause").is_none());
    assert!(g.setup().to_string().contains("MCH-009"));
    assert!(!f.runner.test_renewal(300, 30, false));
    deadline("provider stopped after mismatch", || gone(peer_pid(f)));
    g.check_calls(&k, &[START]);
}

#[test]
fn s4_guest_substitution_during_cleanup_discovery_makes_no_stop_or_receipt() {
    let g = Guest::admitted();
    let k = g.start();
    let f = &g.fixture;
    let pid = peer_pid(f);
    let hold = f.temp.path().join("hold-discovery");
    fs::write(&hold, []).unwrap();
    f.mode("admitted-hold-discovery");
    let messages = log(f.temp.path()).len();
    let before = f.shell.state().unwrap().records.len();
    assert!(!f.runner.test_renewal(300, 30, false));
    deadline("cleanup discovery", || {
        log(f.temp.path())[messages..]
            .iter()
            .any(|v| v["method"] == "server/discover")
    });
    g.report("substitute", false);
    fs::remove_file(hold).unwrap();
    deadline("provider stopped after discovery", || gone(pid));
    g.check_calls(&k, &[START]);
    let s = f.shell.state().unwrap();
    assert!(
        s.records[before..]
            .iter()
            .all(|r| r["type"] != "provider-call")
    );
    assert_eq!(g.inspect(&k)["state"], "lost");
}

#[test]
fn s4_guest_unrecorded_attempt_cannot_bypass_a_local_loss() {
    let g = Guest::admitted();
    let k = g.start();
    let f = &g.fixture;
    let other = f.binding("a");
    assert_ne!(other.instance, k.instance);
    g.report("substitute", false);
    assert!(f.runner.attach_provider(other, f.admission()).is_err());
    g.check_calls(&k, &[START]);
}

#[test]
fn s4_guest_writer_refuses_cleanup_claim_after_loss() {
    let g = Guest::admitted();
    let k = g.start();
    // Model the interval after the role's last check, before the writer
    // receives the claim. No receipt is due for an unsent stop.
    let claim = json!({"kind":"role-provider-stop","subject":k.object,
        "target":k.provider,"instance":k.instance});
    g.report("substitute", false);
    let shell = &g.fixture.shell;
    let before = shell.state().unwrap();
    let why = shell.submit(claim, &MissingExecutor).unwrap_err();
    assert!(why.contains("MCH-026"), "{why}");
    assert_eq!(shell.state().unwrap().records, before.records);
    g.check_calls(&k, &[START]);
}

#[test]
fn s4_guest_confirmed_retirement_removes_the_agent() {
    let g = Guest::admitted();
    let k = g.start();
    let f = &g.fixture;
    let object = json!({"kind":"Agent","name":"a"});
    let retired = g.call("s1.retire.v1", json!({"object":object}));
    assert_eq!(outcome(&f.shell, &retired), "succeeded", "{retired}");
    g.check_calls(&k, &[START, STOP]);
    let state = f.shell.state().unwrap();
    assert!(!state.objects.iter().any(|o| o["id"] == k.object));
    assert!(
        state
            .records
            .iter()
            .any(|r| r["data"]["instance"] == k.instance && r["data"]["endCause"] == "retired")
    );
}

#[test]
fn s4_guest_final_stop_uses_the_ended_reservation() {
    final_stop(false);
}

#[test]
fn s4_guest_final_stop_after_epoch_change_uses_the_ended_reservation() {
    final_stop(true);
}

fn final_stop(next_epoch: bool) {
    let g = Guest::admitted();
    let ended = g.start();
    let f = &g.fixture;
    f.mode("admitted-exited");
    let k = g.start();
    assert_ne!(k.instance, ended.instance);
    assert_eq!(k.provider, ended.provider);
    // Only unconfirmed retirement leaves this Agent for unregister.
    let object = json!({"kind":"Agent","name":"a"});
    f.mode("stop-failed");
    let failed = g.call("s1.retire.v1", json!({"object":object}));
    assert_eq!(outcome(&f.shell, &failed), "failed", "{failed}");
    let state = f.shell.state().unwrap();
    let agent = state.objects.iter().find(|o| o["id"] == k.object).unwrap();
    assert_eq!(agent["state"], "retired");
    if next_epoch {
        f.runner
            .test_next_provider_epoch(&f.temp.path().join("next"));
        assert!(f.shell.epoch().unwrap() > k.epoch);
        assert!(f.shell.epoch().unwrap() > ended.epoch);
    }
    f.mode("admitted-success");
    let removed = g.call(
        "management.unregister.v1",
        json!({"object":object,"revision":agent["revision"]}),
    );
    assert_eq!(outcome(&f.shell, &removed), "succeeded", "{removed}");
    let calls = f.calls();
    assert_eq!(calls.len(), 6, "{:?}", f.runner.diagnostics());
    for (call, key) in calls[3..].iter().zip([&k, &k, &ended]) {
        assert_eq!(call["name"], STOP);
        assert_eq!(call["arguments"]["runtimeIdentity"], PIN);
        assert_eq!(call["arguments"]["instance"], key.instance);
        assert_eq!(call["arguments"]["object"], key.object);
        assert_eq!(call["arguments"]["machine"], key.machine);
        assert_eq!(
            call["_meta"][format!("{}object", f.shell.context.meta_prefix)],
            key.provider
        );
    }
    for call in &calls[4..] {
        let field = format!("{}invocation", f.shell.context.meta_prefix);
        assert!(call["_meta"][&field].is_string());
        assert_eq!(call["_meta"][&field], removed["_meta"][&field]);
    }
    let state = f.shell.state().unwrap();
    assert!(!state.objects.iter().any(|o| o["id"] == k.object));
    let old_ends = state
        .records
        .iter()
        .filter(|r| r["data"]["instance"] == ended.instance && r["data"]["endCause"].is_string())
        .collect::<Vec<_>>();
    assert_eq!(old_ends.len(), 1);
    assert_eq!(old_ends[0]["data"]["endCause"], "exited");
    let ends: Vec<_> = state
        .records
        .iter()
        .filter(|r| {
            r["type"] == "object-change"
                && r["data"]["instance"] == k.instance
                && r["data"]["endCause"].is_string()
        })
        .collect();
    assert_eq!(ends.len(), 1);
    assert_eq!(ends[0]["data"]["endCause"], "retired");
}

#[test]
fn s4_guest_lease_cleanup_and_provider_outcome() {
    let g = Guest::admitted();
    let k = g.start();
    let f = &g.fixture;
    f.mode("inspect-failed");
    let failed = g.setup();
    assert_ne!(outcome(&f.shell, &failed), "succeeded");
    let s = f.shell.state().unwrap();
    let data = &s
        .records
        .iter()
        .rev()
        .find(|r| r["type"] == "provider-call")
        .unwrap()["data"];
    assert_eq!(data["outcome"], "failed");
    assert!(data["outputs"].get("state").is_none());
    assert_eq!(g.inspect(&k)["state"], "running");
    f.mode("stop-failed");
    assert!(!f.runner.test_renewal(300, 30, false));
    deadline("autonomous stop receipt", || {
        f.shell.state().unwrap().records.iter().any(|r| {
            r["type"] == "provider-call"
                && r["data"]["operation"]
                    .as_str()
                    .is_some_and(|op| op.ends_with("#stop-instance.v1"))
                && r["data"]["outcome"] == "failed"
        })
    });
    g.check_calls(&k, &[START, INSPECT, STOP]);
    let calls = f.calls();
    let state = f.shell.state().unwrap();
    let cleanup = &state
        .records
        .iter()
        .rev()
        .find(|r| r["type"] == "provider-call")
        .unwrap()["data"];
    assert_eq!(cleanup["placement"], k.placement);
    assert_eq!(cleanup["instance"], k.instance);
    assert!(cleanup.get("attempt").is_none() && cleanup.get("reason").is_none());
    for name in ["invocation", "caller"] {
        assert!(cleanup.get(name).is_none());
        assert!(
            calls[2]["_meta"]
                .get(format!("{}{name}", f.shell.context.meta_prefix))
                .is_none()
        );
    }
}

#[test]
fn s4_guest_unsupported_forms_end_the_original_attempt() {
    let g = Guest::admitted();
    let f = &g.fixture;
    for (cause, form) in [
        ("command", "command"),
        ("package", "transport"),
        ("archive", "packaged program"),
    ] {
        f.mode(&format!("admitted-reject-{cause}"));
        // The HTTP task reports the operation outcome. Check the first
        // required part and its diagnostics on that exact setup invocation.
        let failed = g.setup();
        assert_eq!(outcome(&f.shell, &failed), "failed", "{failed}");
        let invocation = &failed["_meta"][format!("{}invocation", f.shell.context.meta_prefix)];
        assert!(invocation.is_string());
        let s = f.shell.state().unwrap();
        let calls = f.calls();
        let last = calls.last().unwrap();
        assert_eq!(last["name"], START);
        let k =
            instances::recorded_key(&s, last["arguments"]["instance"].as_str().unwrap()).unwrap();
        let v = s
            .invocations
            .iter()
            .rev()
            .find(|v| v["instance"] == k.instance)
            .unwrap();
        assert_eq!(v["setup"]["parts"][0]["outcome"], "failed");
        let diagnostic = v["diagnostic"].to_string();
        assert!(
            diagnostic.contains("INST-003")
                && diagnostic.contains(form)
                && diagnostic.contains(&k.provider)
        );
        assert_eq!(v["id"], *invocation);
        assert_eq!(v["setup_cause"][0]["ruleId"], "OPS-022");
        assert_eq!(v["cause"], v["setup_cause"]);
        assert!(v["cause"].to_string().contains("INST-003"));
        let receipt = s
            .records
            .iter()
            .rev()
            .find(|r| r["type"] == "provider-call" && r["data"]["invocation"] == *invocation)
            .unwrap();
        assert_eq!(receipt["data"]["outcome"], "failed");
        assert_eq!(receipt["data"]["placement"], k.placement);
        assert_eq!(receipt["data"]["diagnostic"]["ruleId"], "INST-003");
        assert!(receipt["data"].get("reason").is_none());
        let view = g.inspect(k);
        assert_eq!(view["state"], "ended");
        assert_eq!(view["endCause"], "start-failed");
        assert!(f.runner.test_instance(&k.object).is_none());
    }
}

#[test]
fn s4_guest_exited_unit_cannot_return_under_the_same_id() {
    let g = Guest::admitted();
    let old = g.start();
    let f = &g.fixture;
    f.mode("admitted-exited");
    let next = g.start();
    assert_ne!(old.instance, next.instance);
    assert_eq!(old.provider, next.provider);
    let calls = f.calls();
    assert_eq!(calls.len(), 3);
    for (call, (op, k)) in calls
        .iter()
        .zip([(START, &old), (INSPECT, &old), (START, &next)])
    {
        assert_eq!(call["name"], op);
        assert_eq!(call["arguments"]["instance"], k.instance);
        assert_eq!(call["arguments"]["runtimeIdentity"], PIN);
    }
    let late = f
        .shell
        .submit(
            json!({"kind":"instance-observed","key":old,
        "observation":{"state":"running"}}),
            &MissingExecutor,
        )
        .unwrap();
    assert_eq!(late["accepted"], false);
    let view = g.inspect(&old);
    assert_eq!(view["state"], "ended");
    assert_eq!(view["endCause"], "exited");
    assert_eq!(view["exitCode"], 0);
    assert_eq!(g.inspect(&next)["state"], "running");
    assert_eq!(f.calls(), calls);
}

#[test]
fn s4_guest_late_inspection_keeps_the_receipt_without_reviving_the_run() {
    let g = Guest::admitted();
    let k = g.start();
    let f = &g.fixture;
    let hold = f.temp.path().join("hold-inspection");
    fs::write(&hold, "").unwrap();
    f.mode("admitted-held");
    std::thread::scope(|scope| {
        let pending = scope.spawn(|| g.setup());
        deadline("inspection sent", || f.calls().len() == 2);
        g.report("substitute", false);
        fs::remove_file(hold).unwrap();
        let reply = pending.join().unwrap();
        assert_ne!(outcome(&f.shell, &reply), "succeeded");
    });
    let s = f.shell.state().unwrap();
    let last = &s
        .records
        .iter()
        .rev()
        .find(|r| r["type"] == "provider-call")
        .unwrap()["data"];
    assert_eq!(last["instance"], k.instance);
    assert_eq!(last["outcome"], "succeeded");
    assert!(last["outputs"].get("state").is_none());
    assert_eq!(g.inspect(&k)["state"], "lost");
    g.check_calls(&k, &[START, INSPECT]);
}
