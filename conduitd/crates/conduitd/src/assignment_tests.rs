use super::*;
use std::sync::Barrier;

fn root(shell: &Shell, tool: &str, arguments: Value) -> Value {
    shell.submit(json!({"kind":"invoke","request":{"identity":{"kind":"object","id":actor(shell,"root")},"tool":tool,"arguments":arguments}}), &MissingExecutor).unwrap()
}

pub(crate) fn registration(shell: &Shell, plain: bool) -> Value {
    let spec = conduit_loader::Specification::read(&repository().join("spec")).unwrap();
    let dir = repository().join("conformance/conventions/assignments/dispatch/project");
    let mut project = boundary::project(&dir, &spec).unwrap();
    project.directory = None;
    let manifest = project.manifest.as_mut().unwrap();
    manifest["implementations"]["scripted"]["plain"] = json!(plain);
    if plain {
        manifest["implementations"]["scripted"]["tools"] = json!({"example.org/conduit/agent#turn.v1":"turn","example.org/conduit/agent#new-conversation.v1":"new"});
    }
    let address = "example.org/conduit/agent";
    let mut package = boundary::project(&repository().join("packages/agent"), &spec).unwrap();
    package.directory = None;
    // OPS-012 needs a worker that would otherwise accept an unknown repeat.
    if !plain {
        package
            .documents
            .iter_mut()
            .find(|o| o["metadata"]["name"] == "turn.v1")
            .unwrap()["spec"]["deduplicates"] = json!(true);
    }
    let snapshots = json!([{"source":"preinstalled-snapshot","address":address,"project":package,
        "digest":manifest["packages"][address]["digest"],"version":"0.1.0"}]);
    let sender = actor(shell, "root");
    let state = shell.state().unwrap();
    let management = state
        .objects
        .iter()
        .find(|o| o["local_name"] == "management" && o["consumer"] == sender)
        .unwrap();
    json!({"kind":"register-project","snapshots":snapshots,"project":project,"builtin":shell.context.builtin,
        "request":{"sender":sender,"caller":sender,"conduit":management["id"],"target":management["target"],"operation":format!("{}#register.v1",shell.context.core_package)}})
}

fn change_state(shell: &Shell, change: impl FnOnce(&mut conduit_controller::State)) {
    let writer = shell.writer.lock().unwrap();
    let mut stored = writer.store.take().unwrap();
    change(Arc::make_mut(&mut stored.state));
    writer
        .store
        .write_state(&stored.state, &stored.output_times)
        .unwrap();
    writer.store.remember(stored);
}

fn fixture(path: &Path, plain: bool) -> Shell {
    fixture_at(
        path,
        plain,
        &Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true),
    )
}

fn fixture_at(path: &Path, plain: bool, kept: &str) -> Shell {
    let shell = establish_steps(open(path), 1);
    let registered = shell
        .submit(registration(&shell, plain), &MissingExecutor)
        .unwrap();
    assert_eq!(registered["accepted"], true, "{registered}");
    // A ready worker with a reusable permission at the fixture clock.
    // Tests of a fresh guard ask remove this permission before the call.
    let login = actor(&shell, "login");
    let mut report = single_report(&shell)["result"]["structuredContent"]["guard"].clone();
    report["singleUse"] = json!(false);
    report["observedAt"] = json!(kept);
    report["validForSeconds"] = json!(3600);
    change_state(&shell, |state| {
        let permission = json!({"report":report,"invocation":"fixture","keptAt":kept,"ended":null});
        ready_login(state, &login);
        state
            .guard_reports
            .insert(login, serde_json::from_value(permission).unwrap());
        for o in &mut state.objects {
            if o["name"] == "dispatch" {
                o["_clients"] = json!([{"id":"00000000-0000-4000-a018-900000000001",
                    "name":"fixture","deviceKind":"device-p256","state":"active","lastUse":null}]);
            }
            if matches!(
                o["name"].as_str(),
                Some("dispatch" | "worker" | "fleet" | "login")
            ) {
                o["state"] = json!("ready");
            }
        }
    });
    for name in ["first", "second", "broad"] {
        let reply = root(
            &shell,
            "access.open.v1",
            json!({"conduit":{"kind":"Conduit","name":name}}),
        );
        assert_eq!(reply["isError"], false, "{reply}");
    }
    shell
}

fn turn(shell: &Shell, grant: &str, key: &str) -> Value {
    json!({"kind":"invoke","key":key,"request":{"identity":{"kind":"object","id":actor(shell,"dispatch"),
        "client":{"id":"00000000-0000-4000-a018-900000000001","name":"fixture"}},"tool":format!("{grant}.turn.v1"),"arguments":{"message":"work"}}})
}

#[derive(Default)]
struct Receipts(Mutex<Vec<(Value, Value)>>);

impl Executor for Receipts {
    fn dispatch(&self, intent: &Value) -> Result<Execution> {
        if let Some(answer) = scripted_discovery(intent) {
            return Ok(answer);
        }
        self.0
            .lock()
            .unwrap()
            .push((intent["invocation"].clone(), intent["attempt"].clone()));
        Ok(Execution::Deferred)
    }
}

#[test]
fn assignment_last_start_has_one_winner() {
    let temp = temporary();
    let shell = fixture(temp.path(), true);
    let receipts = Receipts::default();
    let barrier = Barrier::new(2);
    let tickets = std::thread::scope(|s| {
        ["left", "right"]
            .map(|key| {
                let (shell, barrier, receipts) = (&shell, &barrier, &receipts);
                s.spawn(move || {
                    let input = turn(shell, "first", key);
                    barrier.wait();
                    shell.begin(input, receipts).unwrap()
                })
            })
            .map(|t| t.join().unwrap())
    });
    let received = receipts.0.lock().unwrap();
    assert_eq!(received.len(), 1, "one turn, two contenders");
    let state = shell.state().unwrap();
    let attempts: Vec<_> = state
        .invocations
        .iter()
        .filter(|v| v["conduit"] == actor(&shell, "first"))
        .collect();
    assert_eq!(attempts.len(), 1);
    assert_eq!(received[0], (attempts[0]["id"].clone(), json!(1)));
    let debits: Vec<_> = state
        .records
        .iter()
        .filter(|r| r["data"]["debit"].is_object())
        .collect();
    assert_eq!(debits.len(), 1);
    assert_eq!(debits[0]["data"]["invocation"], received[0].0);
    assert_eq!(debits[0]["data"]["attempt"], received[0].1);
    let refused: Vec<_> = tickets
        .iter()
        .filter_map(|t| t.try_reply().unwrap())
        .collect();
    assert_eq!(refused.len(), 1);
    assert_eq!(
        refused[0]["structuredContent"]["diagnostics"][0]["ruleId"],
        "CON-040"
    );
}

fn usage(shell: &Shell, name: &str) -> Value {
    let reply = root(
        shell,
        "management.inspect.v1",
        json!({"object":{"kind":"Conduit","name":name}}),
    );
    assert_eq!(reply["isError"], false, "{reply}");
    reply["structuredContent"]["status"]["assignment"].clone()
}

fn assert_used(shell: &Shell, used: u64) {
    let status = usage(shell, "first");
    assert_eq!(status["used"], used);
    assert_eq!(status["remaining"], 1 - used);
}

fn inspect_assignment(shell: &Shell, kind: &str, name: &str) -> Value {
    let args = json!({"object":{"kind":kind,"name":name}});
    let call = conduit_client::operation::Descriptor::core("inspect.v1")
        .unwrap()
        .prepare("management", &serde_json::to_vec(&args).unwrap())
        .unwrap();
    let reply = root(shell, "management.inspect.v1", args);
    assert_eq!(reply["isError"], false, "{reply}");
    let body = &reply["structuredContent"];
    let decoded = call
        .decode_for_test(&serde_json::to_vec(body).unwrap())
        .expect("the client must decode the controller's full inspection");
    assert_eq!(&decoded, body);
    let mut extra = decoded.clone();
    extra["declared"]["unexpected"] = json!(true);
    assert!(
        call.decode_for_test(&serde_json::to_vec(&extra).unwrap())
            .is_none()
    );
    decoded
}

#[test]
fn assignment_inspect_open() {
    let temp = temporary();
    let shell = fixture(temp.path(), true);
    let output = inspect_assignment(&shell, "Conduit", "first");
    assert_eq!(output["recordGaps"], json!([]));
    assert_eq!(output["recordsComplete"], true);
    assert_eq!(
        output["declared"]["consumer"]["id"],
        actor(&shell, "dispatch")
    );
    assert_eq!(output["declared"]["target"]["id"], actor(&shell, "worker"));
    assert_eq!(output["declared"]["assignment"]["turns"], 1);
    let usage = &output["status"]["assignment"];
    assert_eq!(usage["used"], 0);
    assert_eq!(usage["remaining"], 1);
    assert_eq!(usage["closed"], false);
}

#[test]
fn assignment_inspect_spent() {
    let temp = temporary();
    let shell = fixture(temp.path(), true);
    shell
        .begin(turn(&shell, "first", "sent"), &Receipts::default())
        .unwrap();
    let output = inspect_assignment(&shell, "Conduit", "first");
    let usage = &output["status"]["assignment"];
    assert_eq!(usage["used"], 1);
    assert_eq!(usage["remaining"], 0);
    assert_eq!(usage["closed"], false);
}

#[test]
fn assignment_inspect_after_close() {
    let temp = temporary();
    let shell = fixture(temp.path(), true);
    let id = actor(&shell, "first");
    shell
        .begin(turn(&shell, "first", "sent"), &Receipts::default())
        .unwrap();
    let closed = root(
        &shell,
        "access.close.v1",
        json!({"conduit":{"kind":"Conduit","name":"first"}}),
    );
    assert_eq!(closed["isError"], false, "{closed}");
    drop(shell);
    store_checks::seed_record_gap(temp.path());
    let shell = open(temp.path());
    // CON-008 removes the Conduit. Root can still inspect its consumer's inventory.
    let output = inspect_assignment(&shell, "Interface", "dispatch");
    assert_eq!(output["recordsComplete"], false);
    assert_eq!(output["recordGaps"][0]["cause"], "purged");
    assert_eq!(
        output["recordGaps"][0]["records"][0]["id"],
        "00000000-0000-4000-8000-000000000099"
    );
    let stone = output["inventory"]["tombstones"]
        .as_array()
        .unwrap()
        .iter()
        .find(|stone| stone["object"]["id"] == id)
        .unwrap();
    assert_eq!(stone["assignment"]["used"], 1);
    assert_eq!(stone["assignment"]["remaining"], 0);
    assert_eq!(stone["assignment"]["closed"], true);
}

#[test]
fn assignment_unsent_writes_restore_only_their_own_turn() {
    for fault in [store::WriteFault::Write, store::WriteFault::DirectorySync] {
        let temp = temporary();
        let shell = fixture(temp.path(), true);
        let receipts = Receipts::default();
        let input = turn(&shell, "first", "write");
        fail_writes(&shell, fault, 1);
        let reply = shell.submit(input.clone(), &receipts).unwrap();
        assert_record_fault_reply(&shell, &reply, "reason", "unavailable");
        assert!(receipts.0.lock().unwrap().is_empty());
        let state = shell.state().unwrap();
        assert!(!state.invocations.iter().any(|v| v["key"] == "write"));
        let records = state
            .records
            .iter()
            .filter(|r| r["data"]["debit"].is_object())
            .count();
        assert_eq!(
            records,
            usize::from(matches!(fault, store::WriteFault::DirectorySync))
        );
        drop(shell);
        let shell = open(temp.path());
        assert_used(&shell, 0);
        shell.begin(input, &receipts).unwrap();
        assert_used(&shell, 1);
        assert_eq!(receipts.0.lock().unwrap().len(), 1);
    }
}

#[test]
fn assignment_uncertain_commit_stops_until_sqlite_settles_it() {
    // AtCommit is an SQLite-only injection, like the existing write-fault matrix.
    if crate::store_checks::kind().name() != "sqlite" {
        return;
    }
    let temp = temporary();
    let shell = fixture(temp.path(), true);
    let input = turn(&shell, "first", "ambiguous");
    let receipts = Receipts::default();
    fail_writes(&shell, store::WriteFault::AtCommit, 1);
    assert!(shell.begin(input, &receipts).is_err());
    assert!(shell.outcome_unknown.is_cancelled());
    drop(shell);
    let shell = open(temp.path());
    assert_used(&shell, 0);
    assert!(receipts.0.lock().unwrap().is_empty());
}

#[test]
fn assignment_recovery_keeps_the_charge_on_either_side_of_receipt() {
    // An ordinary Shell drop now settles unoffered intents. Exit just after
    // the durable commit to exercise a real crash without running destructors.
    let child = std::env::var_os("ASSIGNMENT_CRASH_FIXTURE");
    for sent in [false, true] {
        let temp = temporary();
        let path = child.as_deref().map(Path::new).unwrap_or(temp.path());
        let receipts = Receipts::default();
        if child.is_none() && !sent {
            let mut cmd = Command::new(std::env::current_exe().unwrap());
            cmd.env_clear().env("ASSIGNMENT_CRASH_FIXTURE",path)
                .env("TMPDIR",std::env::temp_dir()).env("HOME",temp.path())
                .arg("--exact").arg("tests::assignment_tests::assignment_recovery_keeps_the_charge_on_either_side_of_receipt");
            if let Some(store) = std::env::var_os("CONDUITD_TEST_STORE") {
                cmd.env("CONDUITD_TEST_STORE", store);
            }
            assert!(cmd.status().unwrap().success());
        } else {
            let shell = fixture(path, true);
            let input = turn(&shell, "first", "crash");
            if sent {
                shell.begin(input, &receipts).unwrap();
            } else {
                let committed = shell.commit(input).unwrap();
                assert_eq!(committed.intents.len(), 1);
                // Retain the queue through process exit, without running Drop.
                std::mem::forget(committed);
            }
            let before = shell.state().unwrap();
            let attempt = before
                .invocations
                .iter()
                .find(|v| v["key"] == "crash")
                .unwrap();
            assert_eq!(attempt["attempt"], 1);
            assert_eq!(
                before
                    .records
                    .iter()
                    .filter(|r| r["data"]["debit"].is_object()
                        && r["data"]["invocation"] == attempt["id"])
                    .count(),
                1
            );
            if !sent {
                std::process::exit(0)
            }
        }
        let shell = open(path);
        let input = turn(&shell, "first", "crash");
        let reply = shell.submit(input, &receipts).unwrap();
        assert_eq!(
            reply["_meta"][format!("{}outcome", shell.context.meta_prefix)],
            "unknown",
            "{reply}"
        );
        assert_eq!(receipts.0.lock().unwrap().len(), usize::from(sent));
        assert_used(&shell, 1);
    }
}

struct Discover;
impl Executor for Discover {
    fn dispatch(&self, intent: &Value) -> Result<Execution> {
        assert_eq!(intent["call"]["method"], "server/discover");
        Ok(Execution::Deferred)
    }
}

fn announce(shell: &Shell, ticket: &Ticket, executor: &dyn Executor) {
    let extension = format!("{}implementation-interface", shell.context.meta_prefix);
    shell.complete(ticket.invocation().unwrap(),1,json!({"kind":"result","result":{"capabilities":{"extensions":{extension:{"revision":"v0"}}}}}),executor).unwrap();
}

fn at(shell: &Shell, time: &str) {
    shell
        .evidence
        .lock()
        .unwrap()
        .push_back(evidence("invoke", time, 32).unwrap());
}

#[test]
fn assignment_discovery_rechecks_deadline_close_and_clock_rollback() {
    for boundary in ["before", "equal", "later", "close", "replacement"] {
        let temp = temporary();
        let shell = fixture_at(temp.path(), false, "2098-12-31T23:59:00Z");
        at(&shell, "2098-12-31T23:59:00Z");
        let receipts = Receipts::default();
        let input = turn(&shell, "first", "work");
        let pending = shell.begin(input, &Discover).unwrap();
        assert_used(&shell, 0);
        match boundary {
            "before" => at(&shell, "2098-12-31T23:59:59.999999999Z"),
            "equal" => at(&shell, "2099-01-01T01:00:00+01:00"),
            "later" => at(&shell, "2099-01-01T00:00:01Z"),
            _ => {
                let reply = root(
                    &shell,
                    "access.close.v1",
                    json!({"conduit":{"kind":"Conduit","name":"first"}}),
                );
                assert_eq!(reply["isError"], false, "{reply}");
            }
        }
        if boundary == "replacement" {
            // Reuse the local alias for the other grant after the original closes.
            let writer = shell.writer.lock().unwrap();
            let mut stored = writer.store.take().unwrap();
            let replacement = Arc::make_mut(&mut stored.state)
                .objects
                .iter_mut()
                .find(|o| o["local_name"] == "second")
                .unwrap();
            replacement["local_name"] = json!("first");
            writer
                .store
                .write_state(&stored.state, &stored.output_times)
                .unwrap();
            writer.store.remember(stored);
        }
        announce(&shell, &pending, &receipts);
        if boundary == "before" {
            assert!(pending.try_reply().unwrap().is_none());
            assert_used(&shell, 1);
            assert_eq!(receipts.0.lock().unwrap().len(), 1);
        } else {
            let reply = pending.try_reply().unwrap().expect("waiter settled");
            assert!(receipts.0.lock().unwrap().is_empty());
            if boundary == "close" || boundary == "replacement" {
                assert_eq!(
                    reply["error"]["data"]["diagnostics"][0]["ruleId"], "ACC-001",
                    "{reply}"
                );
                let state = shell.state().unwrap();
                let stone = state
                    .tombstones
                    .values()
                    .find(|x| x["object"]["name"] == "first")
                    .unwrap();
                assert_eq!(stone["assignment"]["closed"], true);
                assert_eq!(stone["assignment"]["remaining"], 1);
                if boundary == "replacement" {
                    assert_eq!(usage(&shell, "second")["remaining"], 2);
                }
            } else {
                assert_eq!(
                    reply["structuredContent"]["diagnostics"][0]["ruleId"], "CON-040",
                    "{reply}"
                );
                drop(shell);
                let shell = open(temp.path());
                assert_used(&shell, 0);
                at(&shell, "2098-12-31T23:59:00Z");
                let denied = shell
                    .begin(turn(&shell, "first", "late"), &receipts)
                    .unwrap()
                    .try_reply()
                    .unwrap()
                    .unwrap();
                assert_eq!(
                    denied["structuredContent"]["diagnostics"][0]["ruleId"], "CON-040",
                    "{denied}"
                );
                assert!(receipts.0.lock().unwrap().is_empty());
            }
        }
    }
}

fn cause(shell: &Shell, reply: &Value, name: &str, expected: &str) {
    assert_eq!(
        reply["_meta"][format!("{}{name}", shell.context.meta_prefix)],
        expected,
        "{reply}"
    );
}

#[test]
fn assignment_repeats_are_bound_to_the_grant_and_attempt() {
    let temp = temporary();
    let shell = fixture(temp.path(), false);
    let receipts = Receipts::default();
    let input = turn(&shell, "second", "again");
    let first = shell.begin(input.clone(), &receipts).unwrap();
    let id = first.invocation().unwrap();
    let conflict = shell.submit(input.clone(), &receipts).unwrap();
    cause(&shell, &conflict, "reason", "conflict");
    let mut changed = input.clone();
    changed["request"]["arguments"]["message"] = json!("other");
    let conflict = shell.submit(changed, &receipts).unwrap();
    assert_eq!(
        conflict["structuredContent"]["diagnostics"][0]["ruleId"],
        "OPS-010"
    );
    let outcome = format!("{}outcome", shell.context.meta_prefix);
    shell.complete(id,1,json!({"kind":"result","result":{"isError":true,"_meta":{&outcome:"failed"},"content":[]}}),&receipts).unwrap();
    cause(
        &shell,
        &first.try_reply().unwrap().unwrap(),
        "outcome",
        "failed",
    );
    assert_eq!(usage(&shell, "second")["remaining"], 1);
    let wrong = shell
        .begin(turn(&shell, "first", "again"), &receipts)
        .unwrap()
        .try_reply()
        .unwrap()
        .unwrap();
    assert_eq!(
        wrong["error"]["data"]["diagnostics"][0]["ruleId"],
        "ACC-001"
    );
    assert_used(&shell, 0);
    let next = shell.begin(input.clone(), &receipts).unwrap();
    assert_eq!(next.invocation(), Some(id));
    let success = json!({"kind":"result","result":{"_meta":{&outcome:"succeeded"},"content":[],"structuredContent":{"text":"done","clientTools":{"status":"not_reported","observations":[]}}}});
    shell.complete(id, 2, success, &receipts).unwrap();
    let answer = next.try_reply().unwrap().unwrap();
    cause(&shell, &answer, "outcome", "succeeded");
    let repeat = shell.submit(input, &receipts).unwrap();
    assert_eq!(repeat["structuredContent"], answer["structuredContent"]);
    assert_eq!(usage(&shell, "second")["used"], 2);
    let exhausted = shell
        .begin(turn(&shell, "second", "new"), &receipts)
        .unwrap()
        .try_reply()
        .unwrap()
        .unwrap();
    assert_eq!(
        exhausted["structuredContent"]["diagnostics"][0]["ruleId"],
        "CON-040"
    );
    assert_eq!(
        *receipts.0.lock().unwrap(),
        [(json!(id), json!(1)), (json!(id), json!(2))]
    );
    shell
        .begin(turn(&shell, "first", "independent"), &receipts)
        .unwrap();
    assert_used(&shell, 1);
}

#[test]
fn assignment_close_and_lease_loss_do_not_refill_or_end_dispatched_work() {
    let temp = temporary();
    let shell = fixture(temp.path(), true);
    let receipts = Receipts::default();
    let ticket = shell
        .begin(turn(&shell, "second", "running"), &receipts)
        .unwrap();
    let reply = root(
        &shell,
        "access.close.v1",
        json!({"conduit":{"kind":"Conduit","name":"second"}}),
    );
    assert_eq!(reply["isError"], false, "{reply}");
    assert!(ticket.try_reply().unwrap().is_none());
    let result = shell
        .submit(turn(&shell, "second", "late"), &receipts)
        .unwrap();
    assert_eq!(
        result["error"]["data"]["diagnostics"][0]["ruleId"],
        "ACC-001"
    );
    let state = shell.state().unwrap();
    let stone = state
        .tombstones
        .values()
        .find(|s| s["object"]["name"] == "second")
        .unwrap();
    assert_eq!(stone["assignment"]["remaining"], 1);
    shell
        .complete(
            ticket.invocation().unwrap(),
            1,
            json!({"kind":"lease-expired","sent":true}),
            &receipts,
        )
        .unwrap();
    cause(
        &shell,
        &ticket.try_reply().unwrap().unwrap(),
        "outcome",
        "unknown",
    );
    let ticket = shell
        .begin(turn(&shell, "first", "lease"), &receipts)
        .unwrap();
    shell
        .complete(
            ticket.invocation().unwrap(),
            1,
            json!({"kind":"lease-expired","sent":true}),
            &receipts,
        )
        .unwrap();
    assert_used(&shell, 1);
    let denied = shell
        .begin(turn(&shell, "first", "later"), &receipts)
        .unwrap()
        .try_reply()
        .unwrap()
        .unwrap();
    assert_eq!(
        denied["structuredContent"]["diagnostics"][0]["ruleId"],
        "CON-040"
    );
    assert_eq!(receipts.0.lock().unwrap().len(), 2);
}

// Use the registered child, whose generated name need not be its local name.
fn ready_login(state: &mut conduit_controller::State, login: &str) {
    let worker = state
        .objects
        .iter()
        .find(|o| o["name"] == "worker")
        .unwrap();
    assert_eq!(worker["login_name"], "model-login");
    assert_eq!(worker["login_link"]["resource"], login);
    let grant = worker["login_link"]["conduit"].clone();
    let path = state.objects.iter_mut().find(|o| o["id"] == grant).unwrap();
    path["state"] = json!("ready");
    path["open"] = json!(true);
    let resource = state.objects.iter_mut().find(|o| o["id"] == login).unwrap();
    resource["state"] = json!("ready");
    conduit_controller::login_resource::validate_store(state).unwrap();
}

pub(crate) fn attach_login(shell: &Shell, guarded: bool) {
    let login = actor(shell, "login");
    change_state(shell, |state| ready_login(state, &login));
    require_fresh_login(shell, guarded);
}

fn require_fresh_login(shell: &Shell, guarded: bool) {
    let login = actor(shell, "login");
    change_state(shell, |state| {
        state.guard_reports.remove(&login);
        if !guarded {
            let resource = state.objects.iter_mut().find(|o| o["id"] == login).unwrap();
            remove_guard(resource);
        }
    });
}

fn remove_guard(resource: &mut Value) {
    for scope in resource["held"]["environment"]["scopes"]
        .as_object_mut()
        .unwrap()
        .values_mut()
    {
        if let Some(spec) = scope["contracts"]["login-holder.v1"]["spec"].as_object_mut() {
            spec.remove("guard");
        }
    }
}

#[test]
fn assignment_guard_release_checks_capacity_time_and_spending() {
    for mode in [
        "allow",
        "deadline",
        "close",
        "uncertain",
        "unguarded",
        "single",
        "paid",
    ] {
        let allowed = matches!(mode, "allow" | "single");
        let temp = temporary();
        let shell = fixture(temp.path(), true);
        require_fresh_login(&shell, mode != "unguarded");
        let receipts = Receipts::default();
        let pending = shell
            .begin(turn(&shell, "first", "held"), &receipts)
            .unwrap();
        assert_used(&shell, 0);
        if mode == "unguarded" {
            let reply = pending.try_reply().unwrap().unwrap();
            assert_eq!(
                reply["structuredContent"]["diagnostics"][0]["ruleId"], "IMP-013",
                "{reply}"
            );
            assert!(receipts.0.lock().unwrap().is_empty());
            continue;
        }
        let other = shell
            .begin(turn(&shell, "first", "other"), &receipts)
            .unwrap();
        let ask = receipts.0.lock().unwrap()[0].0.clone();
        assert_eq!(receipts.0.lock().unwrap().len(), 1);
        if mode == "close" {
            assert_eq!(
                root(
                    &shell,
                    "access.close.v1",
                    json!({"conduit":{"kind":"Conduit","name":"first"}})
                )["isError"],
                false
            );
        }
        if mode == "deadline" {
            at(&shell, "2099-01-01T00:00:00Z");
        }
        let mut report = json!({"allow":true,"reason":"within-levers","lever":null,"window":null,
            "paidUsage":{"possible":false,"inUse":false,"resetsAt":null},"cannotTell":null,
            "lifts":null,"observedAt":"2026-11-21T12:00:00Z","source":{"client":null,"method":"example-read"},
            "validForSeconds":3600,"singleUse":false});
        if mode == "single" {
            report["singleUse"] = json!(true);
            report["validForSeconds"] = json!(0);
        }
        if mode == "paid" {
            report["paidUsage"]["inUse"] = json!(true);
            report["paidUsage"]["possible"] = json!(true);
        }
        // LGN-006 wins when grant loss coincides with uncertain spending.
        if matches!(mode, "uncertain" | "close") {
            report["reason"] = json!("cannot-tell");
            report["cannotTell"] = json!("not-reported");
            report["lever"] = json!({"pointer":"/guard/whenUnknown","value":"one-trial"});
            report["singleUse"] = json!(true);
            report["validForSeconds"] = json!(0);
        }
        shell.complete(ask.as_str().unwrap(),1,json!({"kind":"result","result":{"content":[],"isError":false,"structuredContent":{"guard":report},
            "_meta":{format!("{}outcome",shell.context.meta_prefix):"succeeded"}}}),&receipts).unwrap();
        let denied = other.try_reply().unwrap().expect("second waiter settled");
        let rule = match mode {
            "close" | "single" => "LGN-006",
            "uncertain" | "paid" => "IMP-013",
            _ => "CON-040",
        };
        assert_eq!(
            denied["structuredContent"]["diagnostics"][0]["ruleId"], rule,
            "{mode} {denied}"
        );
        if mode == "single" {
            assert_eq!(
                denied["structuredContent"]["diagnostics"][0]["properties"]["guard"]["lifts"],
                "after-call"
            );
        }
        assert_eq!(pending.try_reply().unwrap().is_none(), allowed);
        assert_eq!(
            receipts.0.lock().unwrap().len(),
            if allowed { 2 } else { 1 }
        );
        if mode != "close" {
            assert_used(&shell, u64::from(allowed));
        }
    }
}

#[test]
fn assignment_direct_registration_locates_bad_terms_without_publication() {
    let temp = temporary();
    let shell = establish_steps(open(temp.path()), 1);
    let request = registration(&shell, false);
    let before = shell.state().unwrap().objects.len();
    for (pointer, value) in [
        ("/assignment", json!({"name":"empty"})),
        ("/assignment/turns", json!(0)),
        ("/assignment/turns", json!(-1)),
        ("/assignment/turns", json!(1.5)),
        ("/assignment/turns", json!(9_007_199_254_740_992_u64)),
        ("/assignment/deadline", json!("tomorrow")),
        ("/assignment/name", json!("*")),
        (
            "/assignment",
            json!({"name":"first-job","turns":1,"deadline":"2099-01-01T00:00:00Z","other":1}),
        ),
        ("/from", json!("example.org/conduit/agent#conversation")),
        ("/consumer/kind", json!("Agent")),
        ("/target/kind", json!("Fleet")),
    ] {
        let mut input = request.clone();
        let grant = input["project"]["documents"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|d| d["metadata"]["name"] == "first")
            .unwrap();
        *grant.pointer_mut(pointer).unwrap() = value;
        let reply = shell.submit(input, &MissingExecutor).unwrap();
        assert_eq!(reply["reason"], "invalid", "{pointer} {reply}");
        assert!(
            reply["diagnostics"]
                .as_array()
                .unwrap()
                .iter()
                .any(|d| d["ruleId"] == "CON-039"
                    && d["locations"][0]["logicalLocations"][0]["fullyQualifiedName"]
                        .as_str()
                        .is_some_and(|name| name.starts_with("/objects/first/assignment"))),
            "{pointer} {reply}"
        );
        let state = shell.state().unwrap();
        assert_eq!(state.objects.len(), before);
        assert!(state.assignment_usage.is_empty());
    }
}

#[test]
fn assignment_requires_the_client_and_a_future_deadline() {
    let temp = temporary();
    let shell = fixture_at(temp.path(), true, "2098-12-31T23:59:00Z");
    at(&shell, "2098-12-31T23:59:00Z");
    let receipts = Receipts::default();
    let mut missing = turn(&shell, "first", "bare");
    missing["request"]["identity"]
        .as_object_mut()
        .unwrap()
        .remove("client");
    let denied = shell
        .begin(missing, &receipts)
        .unwrap()
        .try_reply()
        .unwrap()
        .unwrap();
    assert_eq!(
        denied["error"]["data"]["diagnostics"][0]["ruleId"],
        "ACC-001"
    );
    at(&shell, "2099-01-01T00:00:00Z");
    let denied = shell
        .begin(turn(&shell, "first", "late"), &receipts)
        .unwrap()
        .try_reply()
        .unwrap()
        .unwrap();
    assert_eq!(
        denied["structuredContent"]["diagnostics"][0]["ruleId"],
        "CON-040"
    );
    let status = usage(&shell, "first");
    assert_eq!(status["expired"], true);
    assert_eq!(status["remaining"], 1);
    assert!(receipts.0.lock().unwrap().is_empty());
}

fn proved_unsent(completion: Value, close: bool) {
    let temp = temporary();
    let shell = fixture(temp.path(), true);
    let committed = shell.commit(turn(&shell, "first", "no-send")).unwrap();
    assert_eq!(committed.intents.len(), 1);
    let id = shell
        .state()
        .unwrap()
        .invocations
        .iter()
        .find(|v| v["key"] == "no-send")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    if close {
        assert_eq!(
            root(
                &shell,
                "access.close.v1",
                json!({"conduit":{"kind":"Conduit","name":"first"}})
            )["isError"],
            false
        );
    }
    shell
        .complete(&id, 1, completion, &MissingExecutor)
        .unwrap();
    assert!(
        !shell
            .state()
            .unwrap()
            .invocations
            .iter()
            .any(|v| v["key"] == "no-send")
    );
    drop(shell);
    let shell = open(temp.path());
    let status = if close {
        root(&shell, "management.list.v1", json!({"kind":"Conduit"}))["structuredContent"]["tombstones"]
            .as_array().unwrap().iter()
            .find(|s| s["object"]["name"] == "first")
            .unwrap()["assignment"]
            .clone()
    } else {
        usage(&shell, "first")
    };
    assert_eq!(status["remaining"], 1, "proved unsent {status}");
    assert_eq!(status["used"], 0);
    assert_eq!(status["closed"], close);
    assert_eq!(
        shell
            .state()
            .unwrap()
            .records
            .iter()
            .filter(|r| r["data"]["debitReversed"].is_object()
                && r["data"]["invocation"] == id
                && r["data"]["attempt"] == 1)
            .count(),
        1
    );
}
#[test]
fn assignment_lease_no_send() {
    proved_unsent(json!({"kind":"lease-expired","sent":false}), false);
}
#[test]
fn assignment_epoch_no_send() {
    proved_unsent(json!({"kind":"epoch-refused"}), false);
}
#[test]
fn assignment_close_no_send() {
    proved_unsent(json!({"kind":"lease-expired","sent":false}), true);
}

#[test]
fn assignment_integer() {
    for text in [
        "1.0",
        "1e0",
        "1",
        "9007199254740991",
        "9007199254740991.0",
        "1.5e1",
    ] {
        let temp = temporary();
        let shell = establish_steps(open(temp.path()), 1);
        let mut input = registration(&shell, false);
        let grant = input["project"]["documents"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|o| o["metadata"]["name"] == "first")
            .unwrap();
        grant["assignment"]["turns"] = serde_json::from_str(text).unwrap();
        let reply = shell.submit(input, &MissingExecutor).unwrap();
        assert_eq!(reply["accepted"], true, "{text} {}", reply["diagnostics"]);
        assert_eq!(
            usage(&shell, "first")["turns"],
            text.parse::<f64>().unwrap() as u64
        );
    }
}
pub(crate) fn single_report(shell: &Shell) -> Value {
    let report = json!({"allow":true,"reason":"within-levers","lever":null,"window":null,
            "paidUsage":{"possible":false,"inUse":false,"resetsAt":null},"cannotTell":null,
            "lifts":null,"observedAt":"2026-11-21T12:00:00Z","source":{"client":null,"method":"example-read"},
            "validForSeconds":0,"singleUse":true});
    json!({"kind":"result","result":{"content":[],"isError":false,"structuredContent":{"guard":report},
            "_meta":{format!("{}outcome",shell.context.meta_prefix):"succeeded"}}})
}
fn report_once(shell: &Shell, ask: &Value, exec: &dyn Executor) {
    shell
        .complete(ask.as_str().unwrap(), 1, single_report(shell), exec)
        .unwrap();
}
#[test]
fn assignment_single_order() {
    let temp = temporary();
    let shell = fixture(temp.path(), false);
    require_fresh_login(&shell, true);
    let receipts = Receipts::default();
    let first = shell
        .begin(turn(&shell, "first", "earlier"), &receipts)
        .unwrap();
    let second = shell
        .begin(turn(&shell, "second", "later"), &receipts)
        .unwrap();
    let ask = receipts.0.lock().unwrap()[0].0.clone();
    at(&shell, "2026-12-02T00:00:00Z");
    report_once(&shell, &ask, &Discover);
    assert!(second.try_reply().unwrap().is_none());
    announce(&shell, &second, &receipts);
    assert!(second.try_reply().unwrap().is_none());
    assert_eq!(receipts.0.lock().unwrap().len(), 1);
    at(&shell, "2026-12-02T00:00:10Z");
    announce(&shell, &first, &receipts);
    let used = (
        usage(&shell, "first")["used"].clone(),
        usage(&shell, "second")["used"].clone(),
    );
    assert_eq!(used, (json!(1), json!(0)), "earlier, later");
    let held = assert_after_call(&second);
    assert_eq!(held["retryAt"], "2026-12-02T00:01:00Z");
    assert_eq!(receipts.0.lock().unwrap().len(), 2);
}
#[test]
fn assignment_single_readback() {
    let temp = temporary();
    let shell = fixture(temp.path(), false);
    require_fresh_login(&shell, true);
    let receipts = Receipts::default();
    let first = shell
        .begin(turn(&shell, "first", "once"), &receipts)
        .unwrap();
    let ask = receipts.0.lock().unwrap()[0].0.clone();
    report_once(&shell, &ask, &Discover);
    fail_writes(&shell, store::WriteFault::DirectorySync, 1);
    announce(&shell, &first, &receipts);
    assert_used(&shell, 0);
    let guard = serde_json::to_value(&shell.state().unwrap().guard_reports).unwrap();
    assert_eq!(
        guard.as_object().unwrap().values().next().unwrap()["ended"],
        Value::Null,
        "single use without a send"
    );
}
#[test]
fn assignment_reversal_record() {
    let temp = temporary();
    let shell = fixture(temp.path(), true);
    let receipts = Receipts::default();
    fail_writes(&shell, store::WriteFault::DirectorySync, 1);
    shell
        .submit(turn(&shell, "first", "unsent"), &receipts)
        .unwrap();
    let state = shell.state().unwrap();
    let end = state
        .records
        .iter()
        .find(|r| r["type"] == "request-ended" && r["data"]["idempotencyKey"] == "unsent")
        .unwrap();
    assert!(end["data"]["debitReversed"].is_object());
    assert_eq!(
        end["data"]["client"],
        turn(&shell, "first", "unsent")["request"]["identity"]["client"]
    );
}
#[test]
fn assignment_new_conversation() {
    let temp = temporary();
    let shell = fixture(temp.path(), true);
    let receipts = Receipts::default();
    let t=shell.begin(json!({"kind":"invoke","request":{"identity":{"kind":"object","id":actor(&shell,"root")},"tool":"broad.new-conversation.v1","arguments":{}}}), &receipts).unwrap();
    assert!(t.try_reply().unwrap().is_none());
    assert_used(&shell, 0);
}
#[test]
fn assignment_deduplicating_worker_does_not_replay_unknown() {
    let temp = temporary();
    let shell = fixture(temp.path(), false);
    let receipts = Receipts::default();
    let input = turn(&shell, "second", "lost");
    let t = shell.begin(input.clone(), &receipts).unwrap();
    let id = t.invocation().unwrap().to_string();
    shell
        .complete(&id, 1, json!({"kind":"missing"}), &receipts)
        .unwrap();
    drop(shell);
    let shell = open(temp.path());
    let again = shell.begin(input, &receipts).unwrap();
    let actual = (
        receipts.0.lock().unwrap().len(),
        usage(&shell, "second")["used"].clone(),
    );
    assert_eq!(actual, (1, json!(1)), "receipts and used");
    let replay = again.try_reply().unwrap().unwrap();
    cause(&shell, &replay, "outcome", "unknown");
    assert_eq!(usage(&shell, "second")["remaining"], 1);
    shell
        .complete(
            &id,
            1,
            json!({"kind":"lease-expired","sent":false}),
            &receipts,
        )
        .unwrap();
    assert_eq!(usage(&shell, "second")["remaining"], 1);
    assert_eq!(receipts.0.lock().unwrap().len(), 1);
}
fn assert_after_call(ticket: &Ticket) -> Value {
    let reply = ticket.try_reply().unwrap().expect("later waiter settled");
    let diagnostic = &reply["structuredContent"]["diagnostics"][0];
    assert_eq!(diagnostic["ruleId"], "LGN-006", "{reply}");
    assert_eq!(
        diagnostic["properties"]["guard"]["lifts"], "after-call",
        "{reply}"
    );
    assert_eq!(diagnostic["properties"]["guard"]["dispatched"], false);
    diagnostic["properties"]["guard"].clone()
}

#[test]
fn assignment_no_run_means_no_send() {
    let dir = temporary();
    let shell = Arc::new(fixture(&dir.path().join("state"), true));
    let runner = crate::runner::Runner::for_test(&shell, dir.path().join("unused")).unwrap();
    let reply = shell
        .submit(turn(&shell, "first", "no-run"), &runner)
        .unwrap();
    assert_used(&shell, 0);
    cause(&shell, &reply, "reason", "unavailable");
}

fn kept_report(shell: &Shell) -> Value {
    serde_json::to_value(&shell.state().unwrap().guard_reports)
        .unwrap()
        .as_object()
        .unwrap()
        .values()
        .next()
        .unwrap()
        .clone()
}

#[test]
fn assignment_role_proofs_restore_both_allowances() {
    for mode in ["epoch", "lease", "not-sent", "sent"] {
        role_proof(mode);
    }
}
#[test]
fn assignment_revoked_client_correction() {
    role_proof("revoked");
}

#[test]
fn assignment_failure_writing_a_correction() {
    role_proof("write");
}

#[test]
fn assignment_superseded_report_stays_spent() {
    role_proof("superseded");
}

fn role_proof(mode: &str) {
    let temp = temporary();
    let shell = fixture(temp.path(), true);
    require_fresh_login(&shell, true);
    let receipts = Receipts::default();
    let first = shell
        .begin(turn(&shell, "first", "one"), &receipts)
        .unwrap();
    let ask = receipts.0.lock().unwrap()[0].0.clone();
    let dispatch = shell.commit(json!({"kind":"complete","invocation":ask,"attempt":1,"completion":single_report(&shell)})).unwrap();
    assert_eq!(dispatch.intents.len(), 1);
    assert_eq!(kept_report(&shell)["ended"], "single-use");
    assert_used(&shell, 1);
    if mode == "superseded" {
        shell
            .begin(turn(&shell, "second", "two"), &receipts)
            .unwrap();
        let later = receipts.0.lock().unwrap()[1].0.clone();
        report_once(&shell, &later, &receipts);
        assert_eq!(kept_report(&shell)["invocation"], later);
    }
    if mode == "revoked" {
        change_state(&shell, |s| {
            s.objects
                .iter_mut()
                .find(|o| o["name"] == "dispatch")
                .unwrap()["_clients"] = json!([])
        });
    }
    if mode == "write" {
        fail_writes(&shell, store::WriteFault::Write, 1);
    }
    let proof = match mode {
        "epoch" => json!({"kind":"epoch-refused"}),
        "not-sent" => json!({"kind":"not-sent"}),
        _ => json!({"kind":"lease-expired","sent":mode=="sent"}),
    };
    shell
        .complete(first.invocation().unwrap(), 1, proof, &receipts)
        .unwrap();
    drop(shell);
    let shell = open(temp.path());
    assert_used(&shell, u64::from(mode == "sent"));
    if mode != "sent" {
        let state = shell.state().unwrap();
        let corrections: Vec<_> = state
            .records
            .iter()
            .filter(|r| r["type"] == "request-ended" && r["data"]["debitReversed"].is_object())
            .collect();
        assert_eq!(corrections.len(), 1, "{mode}");
        assert_eq!(
            corrections[0]["data"]["client"]["name"], "fixture",
            "{mode}"
        );
    }
    assert_eq!(
        kept_report(&shell)["ended"],
        if matches!(mode, "superseded" | "sent") {
            json!("single-use")
        } else {
            Value::Null
        },
        "{mode}"
    );
    if mode == "epoch" {
        shell
            .begin(turn(&shell, "first", "next"), &receipts)
            .unwrap();
        assert_used(&shell, 1);
        assert_eq!(kept_report(&shell)["invocation"], ask);
    }
}

#[test]
fn assignment_discovery_passes_a_single_use_past_a_failed_check() {
    for failed in ["close", "discovery", "epoch", "cancel"] {
        let temp = temporary();
        let shell = fixture(temp.path(), false);
        require_fresh_login(&shell, true);
        let receipts = Receipts::default();
        let first = shell
            .begin(turn(&shell, "first", "first"), &receipts)
            .unwrap();
        let second = shell
            .begin(turn(&shell, "second", "next"), &receipts)
            .unwrap();
        let ask = receipts.0.lock().unwrap()[0].0.clone();
        report_once(&shell, &ask, &Discover);
        let last = shell
            .begin(turn(&shell, "second", "arrived"), &Discover)
            .unwrap();
        let id = first.invocation().unwrap();
        match failed {
            "close" => {
                assert_eq!(
                    root(
                        &shell,
                        "access.close.v1",
                        json!({"conduit":{"kind":"Conduit","name":"first"}})
                    )["isError"],
                    false
                );
                announce(&shell, &first, &Discover);
            }
            "cancel" => {
                shell
                    .submit(json!({"kind":"cancel","invocation":id}), &Discover)
                    .unwrap();
            }
            _ => {
                shell
                    .complete(
                        id,
                        1,
                        json!({"kind":if failed=="epoch" {"epoch-refused"} else {"missing"}}),
                        &Discover,
                    )
                    .unwrap();
            }
        }
        assert!(first.try_reply().unwrap().is_some(), "{failed}");
        assert_eq!(kept_report(&shell)["ended"], Value::Null);
        assert!(second.try_reply().unwrap().is_none());
        announce(&shell, &second, &receipts);
        assert_eq!(usage(&shell, "second")["used"], 1);
        assert_eq!(
            receipts.0.lock().unwrap()[1].0,
            second.invocation().unwrap()
        );
        assert_after_call(&last);
    }
}

#[test]
fn assignment_retry_correction_names_its_own_client_and_attempt() {
    let temp = temporary();
    let shell = fixture(temp.path(), false);
    let receipts = Receipts::default();
    let mut input = turn(&shell, "second", "same");
    let first = shell.begin(input.clone(), &receipts).unwrap();
    let id = first.invocation().unwrap();
    shell.complete(id,1,json!({"kind":"result","result":{"isError":true,"_meta":{format!("{}outcome",shell.context.meta_prefix):"failed"},"content":[]}}),&receipts).unwrap();
    let client = json!({"name":"other","id":"00000000-0000-4000-a018-900000000002"});
    change_state(&shell, |s| {
        s.objects
            .iter_mut()
            .find(|o| o["name"] == "dispatch")
            .unwrap()["_clients"]
            .as_array_mut()
            .unwrap()
            .push(client.clone())
    });
    input["request"]["identity"]["client"] = client.clone();
    let second = shell.begin(input.clone(), &Discover).unwrap();
    let extension = format!("{}implementation-interface", shell.context.meta_prefix);
    fail_writes(&shell, store::WriteFault::DirectorySync, 1);
    shell.complete(id,2,json!({"kind":"result","result":{"capabilities":{"extensions":{extension:{"revision":"v0"}}}}}),&receipts).unwrap();
    assert!(second.try_reply().unwrap().is_some());
    let state = shell.state().unwrap();
    let data = &state
        .records
        .iter()
        .find(|r| r["type"] == "request-ended" && r["data"]["debitReversed"].is_object())
        .unwrap()["data"];
    assert_eq!(data["client"], client);
    assert_eq!(data["attempt"], 2);
    assert_eq!(data["invocation"], id);
    assert_eq!(usage(&shell, "second")["used"], 1);
    let third = shell.begin(input.clone(), &receipts).unwrap();
    shell
        .complete(id, 2, json!({"kind":"epoch-refused"}), &receipts)
        .unwrap();
    assert!(third.try_reply().unwrap().is_none());
    assert_eq!(usage(&shell, "second")["used"], 2);
    shell.complete(id,3,json!({"kind":"result","result":{"isError":true,"_meta":{format!("{}outcome",shell.context.meta_prefix):"failed"},"content":[]}}),&receipts).unwrap();
    let denied = shell
        .begin(input, &Discover)
        .unwrap()
        .try_reply()
        .unwrap()
        .unwrap();
    assert_eq!(
        denied["structuredContent"]["diagnostics"][0]["ruleId"],
        "CON-040"
    );
    assert_eq!(
        *receipts.0.lock().unwrap(),
        [(json!(id), json!(1)), (json!(id), json!(3))]
    );
}

#[test]
fn assignment_sectioned_numbers_agree_with_direct_registration() {
    let spec = conduit_loader::Specification::read(&repository().join("spec")).unwrap();
    let project = repository().join("conformance/conventions/assignments/dispatch/project");
    let dir = temporary();
    for file in ["conduit.yaml", "worker.yaml"] {
        fs::copy(project.join(file), dir.path().join(file)).unwrap();
    }
    let grants = fs::read_to_string(project.join("grants.yaml")).unwrap();
    for (text, valid) in [
        ("1", true),
        ("1.0", true),
        ("1e0", true),
        ("1.5e1", true),
        ("9007199254740991", true),
        ("9007199254740991.0", true),
        ("0", false),
        ("1.5", false),
        ("9007199254740992", false),
    ] {
        fs::write(
            dir.path().join("grants.yaml"),
            grants.replace("turns: 1", &format!("turns: {text}")),
        )
        .unwrap();
        let translated = boundary::project(dir.path(), &spec);
        assert_eq!(
            translated.is_ok(),
            valid,
            "{text}: {:?}",
            translated.as_ref().err()
        );
        if let Ok(project) = translated {
            let grant = project
                .documents
                .iter()
                .find(|o| o["metadata"]["name"] == "first")
                .unwrap();
            assert_eq!(
                grant["assignment"]["turns"],
                text.parse::<f64>().unwrap() as u64
            );
        }
    }
}

#[test]
fn assignment_resolved_template_cannot_add_an_operation() {
    let temp = temporary();
    let shell = establish_steps(open(temp.path()), 1);
    let mut input = registration(&shell, false);
    input["snapshots"][0]["project"]["documents"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|o| o["metadata"]["name"] == "turn")
        .unwrap()["spec"]["operations"] = json!(["#turn.v1", "#new-conversation.v1"]);
    let reply = shell.submit(input, &MissingExecutor).unwrap();
    assert_eq!(reply["accepted"], false);
    assert_eq!(reply["diagnostics"][0]["ruleId"], "CON-039", "{reply}");
    assert!(shell.state().unwrap().assignment_usage.is_empty());
}

#[test]
fn assignment_broad_and_onward_access_cannot_start_model_work() {
    let temp = temporary();
    let shell = fixture(temp.path(), true);
    let receipts = Receipts::default();
    require_fresh_login(&shell, true);
    let other = json!({"id":"00000000-0000-4000-a018-900000000099","name":"other"});
    // Use the ordinary conversation grant with a second admitted Interface,
    // then with an Agent as consumer. Keep the allowing report current.
    let root_id = actor(&shell, "root");
    let worker = actor(&shell, "worker");
    let dispatch = actor(&shell, "dispatch");
    let broad = actor(&shell, "broad");
    let login = actor(&shell, "login");
    let report = single_report(&shell)["result"]["structuredContent"]["guard"].clone();
    change_state(&shell, |s| {
        s.guard_reports.insert(login,serde_json::from_value(json!({"report":report,"invocation":"allow","keptAt":"2026-12-01T00:00:00Z","ended":null})).unwrap());
        s.objects.iter_mut().find(|o| o["id"] == root_id).unwrap()["_clients"] = json!([other]);
    });
    let mut call = turn(&shell, "broad", "interface");
    call["request"]["identity"] = json!({"kind":"object","id":root_id,"client":other});
    let refuse = |input| {
        let reply = shell
            .begin(input, &receipts)
            .unwrap()
            .try_reply()
            .unwrap()
            .expect("no dispatch");
        assert_eq!(
            reply["error"]["data"]["diagnostics"][0]["ruleId"], "ACC-001",
            "{reply}"
        );
    };
    refuse(call.clone());
    let mut unrelated = call.clone();
    unrelated["request"]["tool"] = json!("broad.new-conversation.v1");
    unrelated["request"]["arguments"] = json!({});
    let parent = shell.begin(unrelated, &receipts).unwrap();
    assert!(parent.try_reply().unwrap().is_none());
    change_state(&shell, |s| {
        s.objects.iter_mut().find(|o| o["id"] == broad).unwrap()["consumer"] = json!(worker)
    });
    call["request"]["identity"] = json!({"kind":"object","id":worker});
    call["key"] = json!("agent");
    refuse(call.clone());
    call["request"]["serving"] = json!(parent.invocation().unwrap());
    call["key"] = json!("onward");
    refuse(call);
    // Even the designated client cannot use the assignment on another's behalf.
    change_state(&shell, |s| {
        s.invocations
            .iter_mut()
            .find(|v| v["id"] == parent.invocation().unwrap())
            .unwrap()["target"] = json!(dispatch)
    });
    let mut delegated = turn(&shell, "first", "delegated");
    delegated["request"]["serving"] = json!(parent.invocation().unwrap());
    refuse(delegated);
    assert_eq!(kept_report(&shell)["ended"], Value::Null);
    assert_eq!(receipts.0.lock().unwrap().len(), 1);
    assert_used(&shell, 0);
    shell
        .begin(turn(&shell, "first", "own"), &receipts)
        .unwrap();
    assert_used(&shell, 1);
}

#[test]
fn assignment_ceiling_checked_at_open_and_history_after_close() {
    let temp = temporary();
    let shell = establish_steps(open(temp.path()), 1);
    assert_eq!(
        shell
            .submit(registration(&shell, true), &MissingExecutor)
            .unwrap()["accepted"],
        true
    );
    let open_grant = || {
        root(
            &shell,
            "access.open.v1",
            json!({"conduit":{"kind":"Conduit","name":"first"}}),
        )
    };
    // This build has no term-authoring operation. Supply the effective grantor
    // ceiling in committed State and exercise the actual opening route.
    let ceiling = |end: &str| {
        change_state(&shell, |s| {
            s.objects
                .iter_mut()
                .find(|o| o["local_name"] == "access")
                .unwrap()["grantEnd"] = json!(end)
        })
    };
    ceiling("2098-12-31T23:59:59Z");
    let denied = open_grant();
    assert_eq!(
        denied["structuredContent"]["diagnostics"][0]["ruleId"], "ACC-061",
        "{denied}"
    );
    ceiling("2099-01-01T00:00:00Z");
    assert_eq!(open_grant()["isError"], false);
    let temp = temporary();
    let shell = fixture(temp.path(), true);
    shell
        .begin(turn(&shell, "second", "sent"), &Receipts::default())
        .unwrap();
    assert_eq!(
        root(
            &shell,
            "access.close.v1",
            json!({"conduit":{"kind":"Conduit","name":"second"}})
        )["isError"],
        false
    );
    drop(shell);
    let shell = open(temp.path());
    let list = root(&shell, "management.list.v1", json!({"kind":"Conduit"}));
    let stone = list["structuredContent"]["tombstones"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["object"]["name"] == "second")
        .unwrap();
    assert_eq!(
        stone["assignment"],
        json!({"name":"second-job","turns":2,"used":1,"remaining":1,"expired":false,"closed":true,"deadline":"2099-01-01T00:00:00Z","enforcement":{"turns":"enforced","deadline":"enforced"}})
    );
    let reply = shell
        .submit(turn(&shell, "second", "closed"), &MissingExecutor)
        .unwrap();
    assert_eq!(
        reply["error"]["data"]["diagnostics"][0]["ruleId"],
        "ACC-001"
    );
}

#[test]
fn assignment_discovery_checks_current_grant_worker_and_report() {
    for change in [
        "revision",
        "worker",
        "client",
        "ended",
        "superseded",
        "paid",
        "spent",
    ] {
        let temp = temporary();
        let shell = fixture(temp.path(), false);
        let receipts = Receipts::default();
        let guarded = matches!(change, "ended" | "superseded" | "paid" | "spent");
        let pending = if guarded {
            require_fresh_login(&shell, true);
            let ticket = shell
                .begin(turn(&shell, "first", "change"), &receipts)
                .unwrap();
            let ask = receipts.0.lock().unwrap()[0].0.clone();
            report_once(&shell, &ask, &Discover);
            ticket
        } else {
            shell
                .begin(turn(&shell, "first", "change"), &Discover)
                .unwrap()
        };
        change_state(&shell, |s| {
            fn object<'a>(s: &'a mut conduit_controller::State, name: &str) -> &'a mut Value {
                s.objects.iter_mut().find(|o| o["name"] == name).unwrap()
            }
            match change {
                "revision" => object(s, "first")["revision"] = json!("changed"),
                "worker" => object(s, "worker")["revision"] = json!("changed"),
                "client" => object(s, "dispatch")["_clients"] = json!([]),
                _ => {
                    let stored = s.guard_reports.values_mut().next().unwrap();
                    let mut report = serde_json::to_value(&*stored).unwrap();
                    match change {
                        "ended" => report["ended"] = json!("levers-changed"),
                        "superseded" => report["invocation"] = json!("later"),
                        "paid" => {
                            report["report"]["paidUsage"] =
                                json!({"possible":true,"inUse":true,"resetsAt":null})
                        }
                        "spent" => report["report"]["window"] = json!({"usedPercent":100}),
                        _ => unreachable!(),
                    }
                    *stored = serde_json::from_value(report).unwrap();
                }
            }
        });
        announce(&shell, &pending, &receipts);
        let reply = pending.try_reply().unwrap().expect("settled at discovery");
        let rule = match change {
            "revision" | "worker" => "ACC-001",
            "client" => "IFC-022",
            "paid" | "spent" => "IMP-013",
            _ => "LGN-006",
        };
        let diagnostics = if reply["error"].is_object() {
            &reply["error"]["data"]["diagnostics"]
        } else {
            &reply["structuredContent"]["diagnostics"]
        };
        assert_eq!(diagnostics[0]["ruleId"], rule, "{change} {reply}");
        assert_eq!(receipts.0.lock().unwrap().len(), usize::from(guarded));
        assert_used(&shell, 0);
    }
}

#[test]
fn assignment_repeat_cannot_cross_a_revision() {
    let temp = temporary();
    let shell = fixture(temp.path(), false);
    let receipts = Receipts::default();
    let input = turn(&shell, "second", "original");
    let first = shell.begin(input.clone(), &receipts).unwrap();
    shell
        .complete(
            first.invocation().unwrap(),
            1,
            json!({"kind":"missing"}),
            &receipts,
        )
        .unwrap();
    change_state(&shell, |s| {
        s.objects
            .iter_mut()
            .find(|o| o["name"] == "second")
            .unwrap()["revision"] = json!("changed")
    });
    let reply = shell.submit(input, &receipts).unwrap();
    assert_eq!(
        reply["error"]["data"]["diagnostics"][0]["ruleId"],
        "ACC-001"
    );
    assert_eq!(receipts.0.lock().unwrap().len(), 1);
}

#[test]
fn assignment_later_waiter_never_gets_a_second_dispatch_check() {
    let temp = temporary();
    let shell = fixture(temp.path(), false);
    require_fresh_login(&shell, true);
    let receipts = Receipts::default();
    let first = shell
        .begin(turn(&shell, "first", "earlier"), &receipts)
        .unwrap();
    let second = shell
        .begin(turn(&shell, "second", "later"), &receipts)
        .unwrap();
    let ask = receipts.0.lock().unwrap()[0].0.clone();
    report_once(&shell, &ask, &Discover);
    assert_eq!(
        root(
            &shell,
            "access.close.v1",
            json!({"conduit":{"kind":"Conduit","name":"second"}})
        )["isError"],
        false
    );
    announce(&shell, &first, &receipts);
    assert_after_call(&second);
    assert_used(&shell, 1);
}

#[test]
fn assignment_discovery_fault_ends_the_entire_wait() {
    for fault in [store::WriteFault::Write, store::WriteFault::DirectorySync] {
        let temp = temporary();
        let shell = fixture(temp.path(), false);
        require_fresh_login(&shell, true);
        let receipts = Receipts::default();
        let first = shell
            .begin(turn(&shell, "first", "earlier"), &receipts)
            .unwrap();
        let second = shell
            .begin(turn(&shell, "second", "later"), &receipts)
            .unwrap();
        let ask = receipts.0.lock().unwrap()[0].0.clone();
        report_once(&shell, &ask, &Discover);
        fail_writes(&shell, fault, 1);
        shell
            .complete(
                first.invocation().unwrap(),
                1,
                json!({"kind":"missing"}),
                &receipts,
            )
            .unwrap();
        assert!(first.try_reply().unwrap().is_some());
        assert!(second.try_reply().unwrap().is_some());
        assert_eq!(receipts.0.lock().unwrap().len(), 1);
        assert_eq!(kept_report(&shell)["ended"], Value::Null);
        assert_used(&shell, 0);
        assert_eq!(usage(&shell, "second")["used"], 0);
    }
}

#[test]
fn assignment_discovery_rechecks_a_new_login() {
    // Replace the login after discovery begins. Only the final check sees this change.
    for guarded in [false, true] {
        let temp = temporary();
        let shell = fixture(temp.path(), false);
        let receipts = Receipts::default();
        let ticket = shell
            .begin(turn(&shell, "first", "changed"), &Discover)
            .unwrap();
        // Leave the original permission current. Only the change of binding
        // should invalidate that permission for this pending turn.
        let login = actor(&shell, "login");
        change_state(&shell, |state| {
            let mut replacement = state
                .objects
                .iter()
                .find(|o| o["id"] == login)
                .unwrap()
                .clone();
            replacement["id"] = json!("00000000-0000-4000-a018-900000000079");
            replacement["name"] = json!("new-login");
            replacement["config"]["account"] = json!("other-model-account");
            if !guarded {
                remove_guard(&mut replacement);
            }
            let worker = state
                .objects
                .iter_mut()
                .find(|o| o["name"] == "worker")
                .unwrap();
            worker["login_link"]["resource"] = replacement["id"].clone();
            let grant = worker["login_link"]["conduit"].clone();
            let path = state.objects.iter_mut().find(|o| o["id"] == grant).unwrap();
            path["target"] = replacement["id"].clone();
            state.objects.push(replacement);
            conduit_controller::login_resource::validate_store(state).unwrap();
        });
        announce(&shell, &ticket, &receipts);
        let reply = ticket.try_reply().unwrap().expect("new login checked");
        assert_eq!(
            reply["structuredContent"]["diagnostics"][0]["ruleId"], "LGN-013",
            "{reply}"
        );
        assert!(receipts.0.lock().unwrap().is_empty());
        assert_used(&shell, 0);
    }
}

#[test]
fn assignment_discovery_refreshes_an_ended_report_for_waiters() {
    let temp = temporary();
    let shell = fixture(temp.path(), false);
    require_fresh_login(&shell, true);
    let receipts = Receipts::default();
    let first = shell
        .begin(turn(&shell, "first", "earlier"), &receipts)
        .unwrap();
    let second = shell
        .begin(turn(&shell, "second", "later"), &receipts)
        .unwrap();
    let ask = receipts.0.lock().unwrap()[0].0.clone();
    report_once(&shell, &ask, &Discover);
    change_state(&shell, |s| {
        let stored = s.guard_reports.values_mut().next().unwrap();
        let mut report = serde_json::to_value(&*stored).unwrap();
        report["ended"] = json!("levers-changed");
        *stored = serde_json::from_value(report).unwrap();
    });
    announce(&shell, &first, &receipts);
    assert!(first.try_reply().unwrap().is_some());
    assert_used(&shell, 0);
    assert!(second.try_reply().unwrap().is_none());
    assert_eq!(usage(&shell, "second")["used"], 0);
    let fresh = receipts.0.lock().unwrap()[1].0.clone();
    assert_ne!(fresh, ask);
    assert_ne!(fresh, second.invocation().unwrap());
    report_once(&shell, &fresh, &Discover);
    announce(&shell, &second, &receipts);
    assert_eq!(usage(&shell, "second")["used"], 1);
    assert_eq!(
        receipts.0.lock().unwrap()[2].0,
        second.invocation().unwrap()
    );
}

mod extra_exits {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn after_persist(guarded: bool) {
        let temp = temporary();
        let shell = fixture(temp.path(), true);
        let calls = Receipts::default();
        let mut input = turn(&shell, "first", "cleanup");
        if guarded {
            require_fresh_login(&shell, true);
            let _waiting = shell.begin(input, &calls).unwrap();
            let ask = calls.0.lock().unwrap()[0].0.clone();
            input = json!({"kind":"complete","invocation":ask,"attempt":1,"completion":single_report(&shell)});
        }
        let objects = temp.path().join("objects");
        fs::set_permissions(&objects, fs::Permissions::from_mode(0o500)).unwrap();
        let failure = shell.begin(input, &calls).err();
        fs::set_permissions(&objects, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(
            calls.0.lock().unwrap().len(),
            usize::from(guarded),
            "no worker receipt"
        );
        assert!(
            failure.as_ref().is_some_and(|x| x.contains("0700")),
            "{failure:?}"
        );
        let before = usage(&shell, "first")["used"].clone();
        drop(shell);
        let shell = open(temp.path());
        let end = if guarded {
            kept_report(&shell)["ended"].clone()
        } else {
            Value::Null
        };
        let after = usage(&shell, "first")["used"].clone();
        assert_eq!(
            (before, after, end),
            (json!(0), json!(0), Value::Null),
            "before reopen, after reopen, report end"
        );
    }
    #[test]
    fn cleanup_immediate() {
        after_persist(false)
    }
    #[test]
    fn cleanup_guarded() {
        after_persist(true)
    }

    fn stop_wait(plain: bool) {
        let temp = temporary();
        let shell = fixture(temp.path(), plain);
        require_fresh_login(&shell, true);
        let calls = Receipts::default();
        let waiter = shell.begin(turn(&shell, "first", "stop"), &calls).unwrap();
        let ask = calls.0.lock().unwrap()[0].0.clone();
        let stop = shell
            .submit(json!({"kind":"stop","means":"token"}), &calls)
            .unwrap();
        assert_eq!(stop["stopping"], true);
        let code = waiter
            .try_reply()
            .unwrap()
            .map(|v| v["structuredContent"]["diagnostics"][0]["ruleId"].clone());
        report_once(&shell, &ask, &calls);
        let debits = shell
            .state()
            .unwrap()
            .records
            .iter()
            .filter(|r| r["data"]["debit"].is_object())
            .count();
        let len = calls.0.lock().unwrap().len();
        assert_eq!(
            (code, len, debits, kept_report(&shell)["ended"].clone()),
            (Some(json!("OPS-037")), 1, 0, Value::Null),
            "ticket at stop, receipts including ask, debits, report end"
        );
    }
    #[test]
    fn stop_before_plain_release() {
        stop_wait(true)
    }
    #[test]
    fn stop_before_discovered_release() {
        stop_wait(false)
    }

    fn discovery_refusal_fault(mode: &str) {
        let temp = temporary();
        let shell = fixture(temp.path(), false);
        require_fresh_login(&shell, true);
        let calls = Receipts::default();
        let a = shell.begin(turn(&shell, "first", "a"), &calls).unwrap();
        let b = shell.begin(turn(&shell, "second", "b"), &calls).unwrap();
        let ask = calls.0.lock().unwrap()[0].0.clone();
        report_once(&shell, &ask, &Discover);
        if mode == "close" {
            assert_eq!(
                root(
                    &shell,
                    "access.close.v1",
                    json!({"conduit":{"kind":"Conduit","name":"first"}})
                )["isError"],
                false
            );
        }
        if mode == "revoke" {
            change_state(&shell, |s| {
                s.objects
                    .iter_mut()
                    .find(|o| o["name"] == "dispatch")
                    .unwrap()["_clients"] = json!([])
            });
        }
        fail_writes(&shell, store::WriteFault::Write, 1);
        if mode == "epoch" {
            shell
                .complete(
                    a.invocation().unwrap(),
                    1,
                    json!({"kind":"epoch-refused"}),
                    &calls,
                )
                .unwrap();
        } else {
            announce(&shell, &a, &calls);
        }
        assert_eq!(calls.0.lock().unwrap().len(), 1);
        assert_eq!(kept_report(&shell)["ended"], Value::Null);
        let still_waiting = shell
            .state()
            .unwrap()
            .invocations
            .iter()
            .filter(|x| x["state"] == "in-progress" && (x["key"] == "a" || x["key"] == "b"))
            .count();
        assert_eq!(
            (
                a.try_reply().unwrap().is_some(),
                b.try_reply().unwrap().is_some(),
                still_waiting
            ),
            (true, true, 0),
            "first settled, second settled, remaining waiters"
        );
    }
    #[test]
    fn epoch_plus_write() {
        discovery_refusal_fault("epoch")
    }
    #[test]
    fn close_plus_write() {
        discovery_refusal_fault("close")
    }
    #[test]
    fn revoke_plus_write() {
        discovery_refusal_fault("revoke")
    }

    fn no_winner(readback: bool) {
        let temp = temporary();
        let shell = fixture(temp.path(), false);
        require_fresh_login(&shell, true);
        let calls = Receipts::default();
        let a = shell.begin(turn(&shell, "first", "a"), &calls).unwrap();
        let b = shell.begin(turn(&shell, "second", "b"), &calls).unwrap();
        let ask = calls.0.lock().unwrap()[0].0.clone();
        report_once(&shell, &ask, &Discover);
        if readback {
            fail_writes(&shell, store::WriteFault::DirectorySync, 1);
        } else {
            fail_writes(&shell, store::WriteFault::Write, 1);
        }
        announce(&shell, &a, &calls);
        assert_eq!(calls.0.lock().unwrap().len(), 1);
        assert_used(&shell, 0);
        assert_eq!(kept_report(&shell)["ended"], Value::Null);
        let ar = a.try_reply().unwrap().unwrap();
        let br = b.try_reply().unwrap().unwrap();
        let x = &ar["structuredContent"]["diagnostics"][0];
        let y = &br["structuredContent"]["diagnostics"][0];
        assert_eq!(
            (
                &x["ruleId"],
                &y["ruleId"],
                &y["properties"]["guard"]["lifts"]
            ),
            (&json!("REC-007"), &json!("REC-007"), &Value::Null),
            "no successful dispatch to justify after-call"
        );
    }
    #[test]
    fn write_no_winner() {
        no_winner(false)
    }
    #[test]
    fn readback_no_winner() {
        no_winner(true)
    }

    struct FailBeforeCalls;
    impl Executor for FailBeforeCalls {
        fn tools_changed(&self, _: &[Value]) -> Result<()> {
            Err("notice failed".into())
        }
        fn dispatch(&self, _: &Value) -> Result<Execution> {
            panic!("unexpected send")
        }
    }
    #[test]
    fn notice_error() {
        let temp = temporary();
        let shell = fixture(temp.path(), true);
        let calls = Receipts::default();
        require_fresh_login(&shell, true);
        let _t = shell.begin(turn(&shell, "first", "first"), &calls).unwrap();
        let ask = calls.0.lock().unwrap()[0].0.clone();
        assert!(
            shell
                .complete(
                    ask.as_str().unwrap(),
                    1,
                    single_report(&shell),
                    &FailBeforeCalls
                )
                .is_err()
        );
        let end = kept_report(&shell)["ended"].clone();
        assert_eq!(
            (usage(&shell, "first")["used"].clone(), end),
            (json!(0), Value::Null)
        );
    }
    struct FailFirst(Mutex<Vec<Value>>);
    impl Executor for FailFirst {
        fn dispatch(&self, v: &Value) -> Result<Execution> {
            self.0.lock().unwrap().push(v["invocation"].clone());
            Err("adapter returned error".into())
        }
    }
    #[test]
    fn unoffered_tail() {
        let temp = temporary();
        let shell = fixture(temp.path(), true);
        let calls = Receipts::default();
        require_fresh_login(&shell, true);
        let a = shell.begin(turn(&shell, "first", "a"), &calls).unwrap();
        let b = shell.begin(turn(&shell, "second", "b"), &calls).unwrap();
        let ask = calls.0.lock().unwrap()[0].0.clone();
        let mut r = single_report(&shell);
        r["result"]["structuredContent"]["guard"]["singleUse"] = json!(false);
        r["result"]["structuredContent"]["guard"]["validForSeconds"] = json!(3600);
        let adapter = FailFirst(Mutex::new(vec![]));
        assert!(
            shell
                .complete(ask.as_str().unwrap(), 1, r, &adapter)
                .is_err()
        );
        assert_eq!(
            *adapter.0.lock().unwrap(),
            vec![json!(a.invocation().unwrap())]
        );
        assert_used(&shell, 1);
        assert_eq!(
            (
                usage(&shell, "second")["used"].clone(),
                b.try_reply().unwrap().is_some()
            ),
            (json!(0), true),
            "never offered to executor"
        );
        let uncertain = a
            .try_reply()
            .unwrap()
            .expect("adapter error settles the head");
        cause(&shell, &uncertain, "outcome", "unknown");
        assert_eq!(
            uncertain["structuredContent"]["diagnostics"][0]["ruleId"],
            "OPS-007"
        );
        let refused = b.try_reply().unwrap().unwrap();
        assert_eq!(
            refused["structuredContent"]["diagnostics"][0]["ruleId"],
            "REC-007"
        );
        assert_eq!(kept_report(&shell)["ended"], Value::Null);
        drop(shell);
        let shell = open(temp.path());
        assert_used(&shell, 1);
        assert_eq!(usage(&shell, "second")["used"], 0);
        assert_eq!(kept_report(&shell)["ended"], Value::Null);
    }
}
mod further_exits {
    use super::*;
    #[test]
    fn revoked_correction_route() {
        let d = temporary();
        let shell = fixture(d.path(), true);
        let c = Receipts::default();
        let pending = shell.commit(turn(&shell, "first", "removed")).unwrap();
        assert_eq!(pending.intents.len(), 1);
        let id = pending.ticket.invocation().unwrap();
        change_state(&shell, |s| {
            s.objects
                .iter_mut()
                .find(|o| o["name"] == "dispatch")
                .unwrap()["_clients"] = json!([])
        });
        shell
            .complete(id, 1, json!({"kind":"epoch-refused"}), &c)
            .unwrap();
        let state = shell.state().unwrap();
        let start = &state
            .records
            .iter()
            .find(|r| r["data"]["invocation"] == id && r["data"]["debit"].is_object())
            .unwrap()["data"];
        let end = &state
            .records
            .iter()
            .find(|r| r["data"]["invocation"] == id && r["data"]["debitReversed"].is_object())
            .unwrap()["data"];
        let fields = [
            "client",
            "caller",
            "consumer",
            "target",
            "conduit",
            "operation",
            "idempotencyKey",
            "attempt",
        ];
        let missing = fields
            .into_iter()
            .filter(|k| !start[*k].is_null() && end[*k] != start[*k])
            .collect::<Vec<_>>();
        assert_eq!(missing, Vec::<&str>::new(), "lost correction facts");
    }
    #[test]
    fn restoration_after_second_write() {
        let d = temporary();
        let shell = fixture(d.path(), true);
        let calls = Receipts::default();
        require_fresh_login(&shell, true);
        let t = shell.begin(turn(&shell, "first", "one"), &calls).unwrap();
        let ask = calls.0.lock().unwrap()[0].0.clone();
        let pending = shell
            .commit(
                json!({"kind":"complete","invocation":ask,"attempt":1,"completion":single_report(&shell)}),
            )
            .unwrap();
        assert_eq!(pending.intents.len(), 1);
        fail_writes(&shell, store::WriteFault::Write, 2);
        shell
            .complete(
                t.invocation().unwrap(),
                1,
                json!({"kind":"not-sent"}),
                &calls,
            )
            .unwrap();
        list_tools_after_fault(&shell);
        drop(shell);
        let shell = open(d.path());
        assert_used(&shell, 0);
        assert_eq!(kept_report(&shell)["ended"], Value::Null);
    }
    #[test]
    fn two_waiters_recover_during_discovery() {
        let d = temporary();
        let shell = fixture(d.path(), false);
        let calls = Receipts::default();
        require_fresh_login(&shell, true);
        let _a = shell.begin(turn(&shell, "first", "one"), &calls).unwrap();
        let _b = shell.begin(turn(&shell, "second", "two"), &calls).unwrap();
        let ask = calls.0.lock().unwrap()[0].0.clone();
        report_once(&shell, &ask, &Discover);
        drop(shell);
        let shell = open(d.path());
        assert_used(&shell, 0);
        assert_eq!(usage(&shell, "second")["used"], 0);
        assert_eq!(kept_report(&shell)["ended"], Value::Null);
        assert!(
            shell
                .state()
                .unwrap()
                .invocations
                .iter()
                .all(|v| !["one", "two"].contains(&v["key"].as_str().unwrap_or_default()))
        );
        let _new = shell.begin(turn(&shell, "first", "again"), &calls).unwrap();
        assert_used(&shell, 1);
        assert_eq!(calls.0.lock().unwrap().len(), 2);
    }
    #[test]
    fn stop_during_discovery() {
        let d = temporary();
        let shell = fixture(d.path(), false);
        let calls = Receipts::default();
        require_fresh_login(&shell, true);
        let a = shell.begin(turn(&shell, "first", "one"), &calls).unwrap();
        let b = shell.begin(turn(&shell, "second", "two"), &calls).unwrap();
        let ask = calls.0.lock().unwrap()[0].0.clone();
        report_once(&shell, &ask, &Discover);
        shell
            .submit(json!({"kind":"stop","means":"token"}), &calls)
            .unwrap();
        for t in [a, b] {
            assert_eq!(
                t.try_reply().unwrap().unwrap()["structuredContent"]["diagnostics"][0]["ruleId"],
                "OPS-037"
            );
        }
        assert_eq!(calls.0.lock().unwrap().len(), 1);
        assert_eq!(kept_report(&shell)["ended"], Value::Null);
    }
}
#[test]
fn no_run_after_allow() {
    let dir = temporary();
    let shell = Arc::new(fixture(&dir.path().join("state"), true));
    let runner = crate::runner::Runner::for_test(&shell, dir.path().join("unused")).unwrap();
    let calls = Receipts::default();
    require_fresh_login(&shell, true);
    let first = shell.begin(turn(&shell, "first", "head"), &calls).unwrap();
    let next = shell.begin(turn(&shell, "second", "tail"), &calls).unwrap();
    let ask = calls.0.lock().unwrap()[0].0.clone();
    report_once(&shell, &ask, &runner);
    assert_used(&shell, 0);
    assert_eq!(usage(&shell, "second")["used"], 0);
    assert_eq!(kept_report(&shell)["ended"], Value::Null);
    let a = first.try_reply().unwrap().unwrap();
    let b = next.try_reply().unwrap().unwrap();
    let x = &a["structuredContent"]["diagnostics"][0];
    let y = &b["structuredContent"]["diagnostics"][0];
    assert_eq!(x["ruleId"], "REC-007");
    assert_ne!(
        y["properties"]["guard"]["lifts"], "after-call",
        "no run, no use, no preceding call"
    );
}

mod settlement {
    use super::*;

    fn check(shell: &Shell, spent: bool, site: &str) {
        assert!(
            shell.writer.lock().unwrap().reservations.is_empty(),
            "{site}"
        );
        // Inspect the persisted counters directly. A stopped controller
        // refuses even a fresh management.inspect request under OPS-037.
        let counters = serde_json::to_value(&shell.state().unwrap().assignment_usage).unwrap();
        for (name, used) in [("first-job", u64::from(spent)), ("second-job", 0)] {
            let grant = counters
                .as_object()
                .unwrap()
                .values()
                .find(|v| v["name"] == name)
                .unwrap();
            assert_eq!(grant["used"], used, "{name} at {site}");
        }
        assert_eq!(
            kept_report(shell)["ended"],
            if spent {
                json!("single-use")
            } else {
                Value::Null
            },
            "{site}"
        );
        let state = shell.state().unwrap();
        assert!(
            !state
                .invocations
                .iter()
                .any(|v| v["state"] == "in-progress" && (v["key"] == "head" || v["key"] == "tail")),
            "{site}"
        );
        let records = &state.records;
        let charges = records
            .iter()
            .filter(|r| r["type"] == "invocation-dispatched" && r["data"]["debit"].is_object())
            .count();
        let corrections = records
            .iter()
            .filter(|r| r["type"] == "request-ended" && r["data"]["debitReversed"].is_object())
            .count();
        assert_eq!(charges, corrections + usize::from(spent), "{site}");
    }

    fn run(site: &'static str, plain: bool, spent: bool) {
        let dir = temporary();
        let path = dir.path().join("state");
        let mut shell = Arc::new(fixture(&path, plain));
        require_fresh_login(&shell, true);
        exercise(&mut shell, dir.path(), site, plain, spent);
        drop(shell);
        check(&open(&path), spent, site);
    }

    fn exercise(shell: &mut Arc<Shell>, dir: &Path, site: &'static str, plain: bool, spent: bool) {
        // Only a test that withholds progress needs the short deadline.
        // In particular, allow both the claim and stop commits to finish.
        Arc::get_mut(shell).unwrap().config.call_timeout = match site {
            "writer-timeout" | "discovery-timeout" | "timeout" => Duration::from_secs(2),
            _ => Config::default().call_timeout,
        };
        let shell = &*shell;
        let runner = crate::runner::Runner::for_test(shell, dir.join("unused")).unwrap();
        let worker = runner.assignment_peer(
            &actor(shell, "worker"),
            !plain && !matches!(site, "sent" | "followup" | "end-before-claim"),
        );
        let calls = Receipts::default();
        let first = shell.begin(turn(shell, "first", "head"), &calls).unwrap();
        let next = shell.begin(turn(shell, "second", "tail"), &calls).unwrap();
        let ask = calls.0.lock().unwrap()[0].0.clone();
        if site == "clients" {
            shell.writer.lock().unwrap().client_files_dirty = true;
        }
        if site != "sent" {
            *shell.dispatch_fault.lock().unwrap() = Some(site);
        }
        let result = shell.complete(ask.as_str().unwrap(), 1, single_report(shell), &runner);
        if let Err(e) = result {
            assert!(e.contains("injected"), "{site}: {e}");
        }
        if matches!(site, "stop-before-claim" | "stop-after-claim") {
            wait_support::until(
                "wire claim after competing with stop",
                wait_support::HANG,
                Duration::from_millis(10),
                || {
                    matches!(
                        *shell.dispatch_fault.lock().unwrap(),
                        Some("acquired" | "denied")
                    )
                },
            );
            let decision = shell.dispatch_fault.lock().unwrap().take().unwrap();
            assert_eq!(
                decision,
                if spent { "acquired" } else { "denied" },
                "{site}"
            );
        }
        wait_support::until(
            &format!("settlement at {site}"),
            wait_support::HANG,
            Duration::from_millis(10),
            || first.try_reply().unwrap().is_some() && next.try_reply().unwrap().is_some(),
        );
        assert!(
            shell.dispatch_fault.lock().unwrap().is_none(),
            "missed {site}"
        );
        let follower = next.try_reply().unwrap().unwrap();
        let why = &follower["structuredContent"]["diagnostics"][0];
        assert_eq!(
            why["properties"]["guard"]["lifts"] == "after-call",
            spent,
            "{site} {why}"
        );
        assert_eq!(calls.0.lock().unwrap().len(), 1);
        let count = worker.load(Ordering::SeqCst);
        if site != "flush" && site != "cancel-notice" {
            assert_eq!(count, usize::from(spent && site != "partial"), "{site}");
        } else {
            assert!(count <= 1)
        }
        if site == "end-before-claim" {
            let reply = first.try_reply().unwrap().unwrap();
            assert_eq!(
                reply["structuredContent"]["diagnostics"][0]["ruleId"], "INST-004",
                "{reply}"
            );
            let state = shell.state().unwrap();
            assert_eq!(
                state
                    .records
                    .iter()
                    .filter(|r| r["data"]["debitReversed"].is_object())
                    .count(),
                1
            );
        }
        if site.starts_with("stop-") {
            let reply = first.try_reply().unwrap().unwrap();
            if spent {
                cause(shell, &reply, "outcome", "succeeded");
            } else {
                assert_eq!(
                    reply["structuredContent"]["diagnostics"][0]["ruleId"], "OPS-037",
                    "{reply}"
                );
            }
            assert!(shell.state().unwrap().stop.is_some());
        }
        check(shell, spent, site);
        drop(runner);
    }

    macro_rules! dispatch_faults {
        ($($name:ident => ($site:literal, $plain:literal, $spent:literal),)*) => {
            $(#[test] fn $name() {run($site, $plain, $spent);})*
            const SITES: &[(&str,&str,bool,bool)] = &[$((stringify!($name),$site,$plain,$spent)),*];
        }
    }

    dispatch_faults! {
        publication_directories => ("directories", true, false),
        publication_clients => ("clients", true, false),
        publication_trace => ("trace", true, false),
        publication_bindings => ("bindings", true, false),
        publication_pending => ("pending", true, false),
        publication_expiry => ("expiry", true, false),
        publication_reply => ("reply", true, false),
        publication_notifications => ("notifications", true, false),
        publication_preflight => ("preflight", true, false),
        publication_adapter => ("adapter", true, false),
        before_writer_prepare => ("prepare", true, false),
        before_writer_state => ("state", true, false),
        before_writer_provider => ("provider", true, false),
        before_writer_epoch => ("epoch", true, false),
        before_writer_lease => ("lease", true, false),
        before_writer_stop_at_acquisition => ("stop-before-acquire", true, false),
        before_writer_stop_at_wire => ("stop-before-claim", true, false),
        after_writer_stop_at_wire => ("stop-after-claim", true, true),
        before_writer_drop_task => ("drop-task", true, false),
        before_writer_generation => ("generation", true, false),
        before_writer_capability => ("capability", true, false),
        before_writer_refresh => ("refresh", true, false),
        before_writer_call_lease => ("call-lease", true, false),
        before_writer_replacement => ("replacement", true, false),
        before_writer_transport => ("transport", true, false),
        before_writer_cancelled => ("cancelled", true, false),
        before_writer_encoding => ("encoding", true, false),
        before_writer_enqueue => ("enqueue", true, false),
        before_writer_wire_lock => ("wire-lock", true, false),
        before_writer_wire_check => ("wire-check", true, false),
        before_writer_writer_timeout => ("writer-timeout", true, false),
        discovery_drop_discovery => ("drop-discovery", false, false),
        discovery_discovery_init => ("discovery-init", false, false),
        discovery_discovery_timeout => ("discovery-timeout", false, false),
        discovery_enqueue => ("enqueue", false, false),
        discovery_wire_lock => ("wire-lock", false, false),
        discovery_wire_check => ("wire-check", false, false),
        discovery_discovery_retry => ("discovery-retry", false, false),
        discovery_discovery_lease => ("discovery-lease", false, false),
        discovery_discovery_replaced => ("discovery-replaced", false, false),
        discovery_sent => ("sent", false, true),
        discovery_instance_ended_at_claim => ("end-before-claim", false, false),
        before_writer_instance_ended_at_claim => ("end-before-claim", true, false),
        after_writer_partial => ("partial", true, true),
        after_writer_flush => ("flush", true, true),
        after_writer_timeout => ("timeout", true, true),
        after_writer_malformed => ("malformed", true, true),
        after_writer_cancel_notice => ("cancel-notice", true, true),
        after_writer_late_lease => ("late-lease", true, true),
        after_writer_late_replacement => ("late-replacement", true, true),
        after_writer_sent => ("sent", true, true),
    }

    // nextest --stress-count 50 repeats each group as a separate process.
    // Amortize registration only. Start each site from the pristine image,
    // with new tickets, asks, Runner, transport, and a real store commit.
    fn stress(group: &str, plain: bool) {
        let dir = temporary();
        let mut shell = Arc::new(fixture(&dir.path().join("state"), plain));
        require_fresh_login(&shell, true);
        let baseline = shell.state().unwrap();
        for &(name, site, plain_case, spent) in SITES {
            if !name.starts_with(group) {
                continue;
            }
            // Synchronous validation failures have individual reopen tests.
            // Repeat the task, acquisition and async boundaries under load.
            if group == "before_writer_"
                && !matches!(
                    site,
                    "stop-before-acquire"
                        | "stop-before-claim"
                        | "drop-task"
                        | "refresh"
                        | "enqueue"
                        | "wire-lock"
                        | "wire-check"
                        | "writer-timeout"
                )
            {
                continue;
            }
            assert_eq!(plain_case, plain);
            change_state(&shell, |state| *state = (*baseline).clone());
            exercise(&mut shell, dir.path(), site, plain, spent);
        }
    }
    #[test]
    fn dispatch_stress_before_writer() {
        stress("before_writer_", true);
    }
    #[test]
    fn dispatch_stress_after_writer() {
        stress("after_writer_", true);
    }
    #[test]
    fn dispatch_stress_discovery() {
        stress("discovery_", false);
    }

    #[test]
    fn dispatch_stress_guard_deadline() {
        let dir = temporary();
        let shell = fixture(dir.path(), true);
        require_fresh_login(&shell, true);
        let baseline = shell.state().unwrap();
        for stage in ["queued", "discovering", "awaiting-report"] {
            change_state(&shell, |state| *state = (*baseline).clone());
            let calls = Receipts::default();
            let committed = shell.commit(turn(&shell, "first", "head")).unwrap();
            let ask = committed.guard_asks[0]["invocation"]
                .as_str()
                .unwrap()
                .to_owned();
            let key = (ask.clone(), 1);
            let permit = committed.intents[0].permit.as_ref().unwrap();
            assert!(permit.active());
            let mut intents = committed.intents;
            let follower = shell.begin(turn(&shell, "second", "tail"), &calls).unwrap();
            if stage != "queued" {
                let adapter: &dyn Executor = if stage == "discovering" {
                    &Discover
                } else {
                    &calls
                };
                shell
                    .drive_committed(
                        std::mem::take(&mut intents),
                        committed.notifications,
                        committed.guard_asks,
                        false,
                        adapter,
                    )
                    .unwrap();
            }
            assert!(
                shell.writer.lock().unwrap().reservations.contains_key(&key),
                "{stage}"
            );
            if stage == "awaiting-report" {
                assert!(!shell.confirm_sent(&key).unwrap(), "duplicate delivery");
            }
            let deadline = json!({"kind":"guard-ask-deadline","invocation":ask,"attempt":1});
            assert_eq!(
                shell.submit(deadline.clone(), &calls).unwrap()["askEnded"],
                true
            );
            assert!(
                shell.writer.lock().unwrap().reservations.is_empty(),
                "{stage}"
            );
            assert_eq!(shell.submit(deadline, &calls).unwrap()["askEnded"], false);
            // A stale queued copy or report cannot dispatch the waiter.
            shell
                .drive_committed(intents, vec![], vec![], false, &calls)
                .unwrap();
            shell
                .complete(&ask, 1, single_report(&shell), &calls)
                .unwrap();
            for ticket in [committed.ticket, follower] {
                let reply = ticket.try_reply().unwrap().expect(stage);
                assert_eq!(
                    reply["structuredContent"]["diagnostics"][0]["ruleId"], "LGN-006",
                    "{reply}"
                );
            }
            assert_eq!(
                calls.0.lock().unwrap().len(),
                usize::from(stage == "awaiting-report")
            );
            assert_used(&shell, 0);
            assert_eq!(usage(&shell, "second")["used"], 0);
            assert!(
                shell
                    .state()
                    .unwrap()
                    .invocations
                    .iter()
                    .any(|v| v["id"] == ask && v["state"] == "unknown")
            );
        }
    }

    struct Interrupt<'a> {
        site: &'static str,
        shell: &'a Shell,
        ticket: &'a Ticket,
        notices: AtomicUsize,
    }

    impl Executor for Interrupt<'_> {
        fn tools_changed(&self, _: &[Value]) -> Result<()> {
            let n = self.notices.fetch_add(1, Ordering::SeqCst);
            match (self.site, n) {
                ("stop", 0) => {
                    self.shell
                        .submit(json!({"kind":"stop","means":"token"}), &MissingExecutor)?;
                }
                ("cancel", 0) => {
                    self.shell.submit(
                        json!({"kind":"cancel","invocation":self.ticket.invocation()}),
                        &MissingExecutor,
                    )?;
                }
                ("nested-notice", 1) => return Err("injected notice failure".into()),
                ("correction", 0) => {
                    fail_writes(self.shell, store::WriteFault::Write, 1);
                    return Err("injected correction write failure".into());
                }
                _ => (),
            }
            Ok(())
        }
        fn guard_asks_started(&self, _: &[Value]) -> Result<()> {
            match (self.site, self.notices.load(Ordering::SeqCst)) {
                ("timer", 1) | ("nested-timer", 2) => Err("injected timer failure".into()),
                _ => Ok(()),
            }
        }
        fn dispatch(&self, intent: &Value) -> Result<Execution> {
            Ok(scripted_discovery(intent).expect("no worker handoff"))
        }
    }

    fn interrupted(site: &'static str) {
        let dir = temporary();
        let shell = fixture(
            dir.path(),
            !site.starts_with("nested") && site != "followup",
        );
        let calls = Receipts::default();
        require_fresh_login(&shell, true);
        let head = shell.begin(turn(&shell, "first", "head"), &calls).unwrap();
        let tail = shell.begin(turn(&shell, "second", "tail"), &calls).unwrap();
        let ask = calls.0.lock().unwrap()[0].0.clone();
        let exec = Interrupt {
            site,
            shell: &shell,
            ticket: &head,
            notices: AtomicUsize::new(0),
        };
        if site == "followup" {
            *shell.dispatch_fault.lock().unwrap() = Some(site);
        }
        let result = shell.complete(ask.as_str().unwrap(), 1, single_report(&shell), &exec);
        assert_eq!(result.is_ok(), matches!(site, "stop" | "cancel"), "{site}");
        for ticket in [head, tail] {
            let answer = ticket.try_reply().unwrap().expect(site);
            let why = &answer["structuredContent"]["diagnostics"][0];
            assert_eq!(
                why["ruleId"],
                if site == "stop" { "OPS-037" } else { "REC-007" },
                "{site}: {answer}"
            );
            assert_ne!(why["properties"]["guard"]["lifts"], "after-call", "{site}");
        }
        assert_eq!(calls.0.lock().unwrap().len(), 1);
        if site == "correction" {
            list_tools_after_fault(&shell);
        }
        check(&shell, false, site);
        drop(shell);
        check(&open(dir.path()), false, site);
    }

    #[test]
    fn stop_before_writer() {
        interrupted("stop")
    }
    #[test]
    fn cancel_before_writer() {
        interrupted("cancel")
    }
    #[test]
    fn nested_delivery() {
        for site in [
            "timer",
            "followup",
            "nested-notice",
            "nested-timer",
            "correction",
        ] {
            interrupted(site);
        }
    }

    #[test]
    fn stopped_attempt_cannot_acquire_the_writer() {
        let dir = temporary();
        let path = dir.path().join("state");
        let shell = Arc::new(fixture(&path, true));
        require_fresh_login(&shell, true);
        let calls = Receipts::default();
        let head = shell.begin(turn(&shell, "first", "head"), &calls).unwrap();
        let tail = shell.begin(turn(&shell, "second", "tail"), &calls).unwrap();
        let ask = calls.0.lock().unwrap()[0].0.clone();
        let queued=shell.commit(json!({"kind":"complete","invocation":ask,"attempt":1,"completion":single_report(&shell)})).unwrap();
        let runner = crate::runner::Runner::for_test(&shell, dir.path().join("unused")).unwrap();
        let worker = runner.assignment_peer(&actor(&shell, "worker"), false);
        shell
            .submit(json!({"kind":"stop","means":"token"}), &calls)
            .unwrap();
        for ticket in [head, tail] {
            let reply = ticket.try_reply().unwrap().unwrap();
            assert_eq!(
                reply["structuredContent"]["diagnostics"][0]["ruleId"],
                "OPS-037"
            );
        }
        // A pre-send error from another task cannot supersede the stop.
        let permit = queued.intents[0].permit.as_ref().unwrap();
        let failure = json!({"kind":"complete", "invocation":permit.key().0,
            "attempt":1, "completion":{"kind":"not-sent"}});
        assert!(
            shell
                .commit_if_live(failure, true, Some(permit))
                .unwrap()
                .is_none()
        );
        // The queue may have checked eligibility just before stop won.
        let error = runner
            .dispatch(&queued.intents[0].descriptor)
            .err()
            .unwrap();
        assert!(error.contains("OPS-037"), "{error}");
        assert_eq!(worker.load(Ordering::SeqCst), 0);
        check(&shell, false, "stopped");
        drop(runner);
        drop(shell);
        check(&open(&path), false, "stopped");
    }

    #[test]
    fn shutdown_and_failed_refusal_publication() {
        for shutdown in [true, false] {
            let dir = temporary();
            let shell = fixture(dir.path(), true);
            require_fresh_login(&shell, true);
            let calls = Receipts::default();
            let head = shell.begin(turn(&shell, "first", "head"), &calls).unwrap();
            let tail = shell.begin(turn(&shell, "second", "tail"), &calls).unwrap();
            let ask = calls.0.lock().unwrap()[0].0.clone();
            let committed=shell.commit(json!({"kind":"complete","invocation":ask,"attempt":1,"completion":single_report(&shell)})).unwrap();
            assert_eq!(committed.intents.len(), 1);
            assert!(tail.try_reply().unwrap().is_none());
            if !shutdown {
                *shell.dispatch_fault.lock().unwrap() = Some("directories");
                assert!(
                    shell
                        .complete(
                            head.invocation().unwrap(),
                            1,
                            json!({"kind":"not-sent"}),
                            &calls
                        )
                        .is_err()
                );
                check(&shell, false, "refusal cleanup");
            } else {
                shell
                    .settle_pending(&mut shell.writer.lock().unwrap())
                    .unwrap();
            }
            drop(shell);
            for ticket in [head, tail] {
                let reply = ticket.try_reply().unwrap().unwrap();
                assert_eq!(
                    reply["structuredContent"]["diagnostics"][0]["ruleId"],
                    "REC-007"
                );
            }
            assert_eq!(calls.0.lock().unwrap().len(), 1);
            check(&open(dir.path()), false, "shutdown");
        }
    }

    #[test]
    fn late_negative_cannot_reverse_a_confirmed_call() {
        let dir = temporary();
        let shell = fixture(dir.path(), true);
        let calls = Receipts::default();
        require_fresh_login(&shell, true);
        let head = shell.begin(turn(&shell, "first", "head"), &calls).unwrap();
        let tail = shell.begin(turn(&shell, "second", "tail"), &calls).unwrap();
        let ask = calls.0.lock().unwrap()[0].0.clone();
        report_once(&shell, &ask, &calls);
        assert_after_call(&tail);
        let id = head.invocation().unwrap();
        shell
            .complete(id, 1, json!({"kind":"not-sent"}), &calls)
            .unwrap();
        assert!(head.try_reply().unwrap().is_none());
        shell
            .complete(id, 1, json!({"kind":"missing"}), &calls)
            .unwrap();
        assert_eq!(calls.0.lock().unwrap().len(), 2);
        // Unknown is not sufficient proof to reverse a confirmed call.
        shell
            .complete(id, 1, json!({"kind":"not-sent"}), &calls)
            .unwrap();
        check(&shell, true, "late proof");
        drop(shell);
        check(&open(dir.path()), true, "late proof");
    }
}

mod recheck2 {
    use super::*;

    // An ordinary synchronous adapter that has the worker call in hand.
    // A second thread acts while the call is inside the adapter, after
    // drive_committed's stale-queue check and before the adapter returns.
    struct Handoff {
        entered: Barrier,
        resume: Barrier,
        receipts: AtomicUsize,
    }
    impl Executor for Handoff {
        fn dispatch(&self, intent: &Value) -> Result<Execution> {
            if let Some(answer) = scripted_discovery(intent) {
                return Ok(answer);
            }
            // Only the first worker call is held inside the adapter.
            if self.receipts.fetch_add(1, Ordering::SeqCst) == 0 {
                self.entered.wait();
                self.resume.wait();
            }
            Ok(Execution::Deferred)
        }
    }

    fn used(shell: &Shell, name: &str) -> Value {
        let counters = serde_json::to_value(&shell.state().unwrap().assignment_usage).unwrap();
        counters
            .as_object()
            .unwrap()
            .values()
            .find(|v| v["name"] == format!("{name}-job") || v["name"] == name)
            .map(|v| v["used"].clone())
            .unwrap_or(Value::Null)
    }

    fn interleave(action: &str, guarded: bool) {
        let dir = temporary();
        let shell = fixture(dir.path(), true);
        let calls = Receipts::default();
        let exec = Handoff {
            entered: Barrier::new(2),
            resume: Barrier::new(2),
            receipts: AtomicUsize::new(0),
        };
        let mut head = None;
        let mut tail = None;
        let ask = if guarded {
            require_fresh_login(&shell, true);
            head = Some(shell.begin(turn(&shell, "first", "head"), &calls).unwrap());
            tail = Some(shell.begin(turn(&shell, "second", "tail"), &calls).unwrap());
            Some(calls.0.lock().unwrap()[0].0.clone())
        } else {
            None
        };
        let other = std::thread::scope(|s| {
            let worker = s.spawn(|| match &ask {
                Some(ask) => shell
                    .complete(ask.as_str().unwrap(), 1, single_report(&shell), &exec)
                    .map(|_| ()),
                None => shell
                    .begin(turn(&shell, "first", "head"), &exec)
                    .map(|_| ()),
            });
            exec.entered.wait();
            let id = shell
                .state()
                .unwrap()
                .invocations
                .iter()
                .find(|v| v["key"] == "head")
                .unwrap()["id"]
                .clone();
            let other = if action == "stop" {
                shell.begin(json!({"kind":"stop","means":"token"}), &exec)
            } else {
                shell.begin(json!({"kind":"cancel","invocation":id}), &exec)
            }
            .map(|t| t.try_reply().ok().flatten());
            exec.resume.wait();
            worker.join().unwrap().unwrap();
            other
        });
        other.as_ref().unwrap();
        let state = shell.state().unwrap();
        let v = state
            .invocations
            .iter()
            .find(|v| v["key"] == "head")
            .unwrap();
        assert_eq!(v["state"], "unknown");
        assert_eq!(v["cause"][0]["ruleId"], "OPS-007");
        if let Some(head) = &head {
            cause(
                &shell,
                &head.try_reply().unwrap().unwrap(),
                "outcome",
                "unknown",
            );
            assert_after_call(tail.as_ref().unwrap());
        }
        let corrections = state
            .records
            .iter()
            .filter(|r| r["type"] == "request-ended" && r["data"]["debitReversed"].is_object())
            .count();
        let confirmed = state
            .records
            .iter()
            .filter(|r| r["data"]["debit"].is_object())
            .count();
        let ended = if guarded {
            kept_report(&shell)["ended"].clone()
        } else {
            json!("n/a")
        };
        let rule = head
            .as_ref()
            .and_then(|t| t.try_reply().ok().flatten())
            .map(|r| r["structuredContent"]["diagnostics"][0]["ruleId"].clone());
        let follower = tail
            .as_ref()
            .and_then(|t| t.try_reply().ok().flatten())
            .map(|r| {
                (
                    r["structuredContent"]["diagnostics"][0]["ruleId"].clone(),
                    r["structuredContent"]["diagnostics"][0]["properties"]["guard"]["lifts"]
                        .clone(),
                )
            });
        let now = (used(&shell, "first"), used(&shell, "second"));
        drop(state);
        drop(head);
        drop(tail);
        drop(shell);
        let reopened = used(&open(dir.path()), "first");
        let observed = (
            exec.receipts.load(Ordering::SeqCst),
            now.clone(),
            reopened.clone(),
            corrections,
            ended.clone(),
        );
        let expected = (
            1,
            (json!(1), json!(0)),
            json!(1),
            0,
            if guarded {
                json!("single-use")
            } else {
                json!("n/a")
            },
        );
        assert_eq!(
            observed, expected,
            "{action} during handoff (guarded={guarded}): (worker receipts, (used first, used second), used first after reopen, debit corrections, single-use end); \
             charges={confirmed} head reply rule={rule:?} follower={follower:?} other={other:?}"
        );
    }

    #[test]
    fn stop_during_sync_handoff() {
        interleave("stop", false)
    }
    #[test]
    fn cancel_during_sync_handoff() {
        interleave("cancel", false)
    }
    #[test]
    fn stop_during_sync_handoff_guarded() {
        interleave("stop", true)
    }
    #[test]
    fn cancel_during_sync_handoff_guarded() {
        interleave("cancel", true)
    }

    // Observation only: readback lands the charge, then the correction's
    // COMMIT is ambiguous (lib.rs early return after the first reserve).
    #[test]
    fn observe_readback_then_unknown_correction() {
        if crate::store_checks::kind().name() != "sqlite" {
            return;
        }
        let dir = temporary();
        let shell = fixture(dir.path(), true);
        let receipts = Receipts::default();
        shell
            .writer
            .lock()
            .unwrap()
            .store
            .faults
            .borrow_mut()
            .extend([
                store::WriteFault::DirectorySync,
                store::WriteFault::AtCommit,
            ]);
        let result = shell.begin(turn(&shell, "first", "ambiguous"), &receipts);
        let settled = shell.writer.lock().unwrap().reservations.is_empty();
        let unknown = shell.outcome_unknown.is_cancelled();
        drop(shell);
        let reopened = open(dir.path());
        let records = serde_json::to_string(&reopened.state().unwrap().records).unwrap();
        let teardown_write = records.contains("stopped before the writer claimed");
        assert!(result.is_err() && unknown);
        assert!(settled);
        assert!(receipts.0.lock().unwrap().is_empty());
        assert!(!teardown_write);
        assert_eq!(used(&reopened, "first"), json!(1));
    }

    fn interrupt(shell: &Shell, id: &str, action: &str) {
        let input = match action {
            "stop" => json!({"kind":"stop","means":"token"}),
            "cancel" => json!({"kind":"cancel","invocation":id}),
            _ => return,
        };
        shell.begin(input, &Receipts::default()).unwrap();
    }

    fn success(shell: &Shell) -> Value {
        json!({"kind":"result","result":{"_meta":{format!("{}outcome",shell.context.meta_prefix):"succeeded"},
            "content":[],"structuredContent":{"text":"done","clientTools":{"status":"not_reported","observations":[]}}}})
    }

    struct Adapter<'a> {
        shell: &'a Shell,
        stage: &'a str,
        action: &'a str,
        received: AtomicUsize,
    }
    impl Executor for Adapter<'_> {
        fn dispatch(&self, intent: &Value) -> Result<Execution> {
            self.received.fetch_add(1, Ordering::SeqCst);
            let id = intent["invocation"].as_str().unwrap();
            if self.stage == "returned" {
                if self.action == "write" {
                    fail_writes(self.shell, store::WriteFault::Write, 1);
                }
                return Ok(Execution::Deferred);
            }
            if self.stage == "handed" {
                interrupt(self.shell, id, self.action);
                match self.action {
                    "error" => return Err("adapter lost its reply".into()),
                    "invalid" => return Ok(Execution::Done),
                    "malformed" => return Ok(Execution::Complete(json!({"kind":"bogus"}))),
                    "invalid-annotation" => {
                        let mut reply = success(self.shell);
                        reply["result"]["content"] =
                            json!([{"type":"text","text":"done","annotations":{"priority":2}}]);
                        return Ok(Execution::Complete(reply));
                    }
                    "missing" => return Ok(Execution::Missing),
                    "answer-write" => fail_writes(self.shell, store::WriteFault::Write, 1),
                    "refusal" => return Ok(Execution::Complete(json!({"kind":"not-sent"}))),
                    _ => (),
                }
            }
            Ok(Execution::Complete(success(self.shell)))
        }
    }

    fn assert_settlement(shell: &Shell, id: &str, expected: &str, rule: &str) {
        let sent = expected != "unsent";
        assert!(shell.writer.lock().unwrap().reservations.is_empty());
        assert_eq!(used(shell, "first"), json!(u64::from(sent)));
        assert_eq!(used(shell, "second"), json!(0));
        assert_eq!(
            kept_report(shell)["ended"],
            if sent {
                json!("single-use")
            } else {
                Value::Null
            }
        );
        let state = shell.state().unwrap();
        assert_eq!(
            state
                .records
                .iter()
                .filter(|r| r["data"]["invocation"] == id && r["data"]["debitReversed"].is_object())
                .count(),
            usize::from(!sent)
        );
        if sent {
            let v = state.invocations.iter().find(|v| v["id"] == id).unwrap();
            assert_eq!(v["state"], expected);
            if expected == "unknown" {
                assert_eq!(v["cause"][0]["ruleId"], rule);
            }
            assert_eq!(
                state
                    .records
                    .iter()
                    .filter(|r| r["type"] == "invocation-ended"
                        && r["data"]["invocation"] == id
                        && r["data"]["outcome"] == expected)
                    .count(),
                1
            );
        }
    }

    fn cell(stage: &str, action: &str, expected: &str) {
        let dir = temporary();
        let shell = fixture(dir.path(), true);
        let calls = Receipts::default();
        require_fresh_login(&shell, true);
        let head = shell.begin(turn(&shell, "first", "head"), &calls).unwrap();
        let tail = shell.begin(turn(&shell, "second", "tail"), &calls).unwrap();
        let ask = calls.0.lock().unwrap()[0].0.clone();
        let id = head.invocation().unwrap();
        let queued = shell.commit(json!({"kind":"complete","invocation":ask,"attempt":1,"completion":single_report(&shell)})).unwrap();
        assert_eq!(used(&shell, "first"), json!(1));
        assert!(head.try_reply().unwrap().is_none());
        assert!(tail.try_reply().unwrap().is_none());
        if stage == "before" {
            interrupt(&shell, id, action);
            if action == "error" {
                *shell.dispatch_fault.lock().unwrap() = Some("handoff-write");
            } else if action == "write" {
                fail_writes(&shell, store::WriteFault::Write, 1);
            }
        } else if stage == "returned" && action == "error" {
            *shell.dispatch_fault.lock().unwrap() = Some("confirm-write");
        }
        let adapter = Adapter {
            shell: &shell,
            stage,
            action,
            received: AtomicUsize::default(),
        };
        let result = shell.drive_committed(
            queued.intents,
            queued.notifications,
            queued.guard_asks,
            false,
            &adapter,
        );
        assert_eq!(
            result.is_err(),
            matches!(action, "error" | "invalid" | "write" | "malformed"),
            "{stage} {action} {result:?}"
        );
        assert_eq!(
            adapter.received.load(Ordering::SeqCst),
            usize::from(stage != "before" || action == "normal")
        );
        if stage == "returned" && result.is_ok() {
            interrupt(&shell, id, action);
            if action == "normal" {
                shell.complete(id, 1, success(&shell), &calls).unwrap();
            }
        }
        let answer = head.try_reply().unwrap().expect("head settled");
        if expected == "unsent" {
            cause(&shell, &answer, "reason", "unavailable");
            assert!(tail.try_reply().unwrap().is_some());
        } else {
            cause(&shell, &answer, "outcome", expected);
            assert_after_call(&tail);
        }
        // A malformed plain result is governed by IFC-010. A lost adapter
        // handoff is uncertain under OPS-007 before any result is read.
        let rule = if action == "invalid-annotation" {
            "IFC-010"
        } else {
            "OPS-007"
        };
        assert_settlement(&shell, id, expected, rule);
        drop(shell);
        assert_settlement(&open(dir.path()), id, expected, rule);
    }

    #[test]
    fn settlement_case_table() {
        // Each row is stop, cancel, error, normal in that order.
        for (stage, outcomes) in [
            ("before", ["unsent", "unsent", "unsent", "succeeded"]),
            ("handed", ["unknown", "unknown", "unknown", "succeeded"]),
            ("returned", ["unknown", "unknown", "unknown", "succeeded"]),
        ] {
            for (action, expected) in ["stop", "cancel", "error", "normal"]
                .into_iter()
                .zip(outcomes)
            {
                cell(stage, action, expected);
            }
        }
    }
    #[test]
    fn bad_response_is_uncertain() {
        cell("handed", "invalid", "unknown");
    }
    #[test]
    fn explicit_refusal_proves_non_dispatch() {
        cell("handed", "refusal", "unsent");
    }
    #[test]
    fn confirmation_failure_is_uncertain() {
        cell("returned", "error", "unknown");
    }

    #[test]
    fn starting_probe_is_admitted_once_running_at_commit() {
        use conduit_controller::instances::{self, LaunchBlock};
        let dir = temporary();
        let shell = Arc::new(fixture(&dir.path().join("store"), false));
        let runner = crate::runner::Runner::for_test(&shell, dir.path().join("unused")).unwrap();
        let worker = runner.assignment_peer_with(
            &actor(&shell, "worker"),
            false,
            instances::starting,
            |shell, key, method| match method {
                "server/discover" => {
                    // The probe has reached the peer. Finish the start before
                    // replying, so the writer must decide from the newer state.
                    assert_eq!(
                        instances::workload(&shell.state().unwrap(), key),
                        Err(LaunchBlock::Reservation)
                    );
                    let running = json!({"kind":"instance-observed","key":key,
                        "observation":{"state":"running"}});
                    assert_eq!(
                        shell.submit(running, &MissingExecutor).unwrap()["accepted"],
                        true
                    );
                }
                "tools/call" => {
                    let state = shell.state().unwrap();
                    assert_eq!(instances::workload(&state, key), Ok(()));
                    assert!(state.invocations.iter().any(|v| {
                        v["target"] == key.object
                            && v["key"] == "owned"
                            && v["dispatchConfirmed"] == true
                    }));
                }
                _ => {}
            },
        );
        let reply = shell
            .submit(turn(&shell, "first", "owned"), &runner)
            .unwrap();
        cause(&shell, &reply, "outcome", "succeeded");
        assert_eq!(worker.load(Ordering::SeqCst), 1);
        assert_eq!(used(&shell, "first"), 1);
        assert!(shell.writer.lock().unwrap().reservations.is_empty());
    }

    #[test]
    fn instance_ended_before_discovery_never_charges_the_worker() {
        let dir = temporary();
        let shell = Arc::new(fixture(&dir.path().join("store"), false));
        let runner = crate::runner::Runner::for_test(&shell, dir.path().join("unused")).unwrap();
        let target = actor(&shell, "worker");
        let probes = Arc::new(AtomicUsize::default());
        let seen = probes.clone();
        let worker = runner.assignment_peer_with(
            &target,
            false,
            conduit_controller::instances::running,
            move |_, _, method| {
                if method == "server/discover" {
                    seen.fetch_add(1, Ordering::SeqCst);
                }
            },
        );
        let id = runner.test_instance(&target).unwrap().to_string();
        let state = shell.state().unwrap();
        let key = conduit_controller::instances::recorded_key(&state, &id).unwrap();
        let end = json!({"kind":"instance-observed","key":key,
            "observation":{"state":"ended","end":{"endCause":"exited"}}});
        assert_eq!(
            shell.submit(end, &MissingExecutor).unwrap()["accepted"],
            true
        );
        let reply = shell
            .submit(turn(&shell, "first", "owned"), &runner)
            .unwrap();
        assert_eq!(
            reply["structuredContent"]["diagnostics"][0]["ruleId"], "INST-004",
            "{reply}"
        );
        assert_eq!(probes.load(Ordering::SeqCst), 0);
        assert_eq!(worker.load(Ordering::SeqCst), 0);
        assert!(shell.writer.lock().unwrap().reservations.is_empty());
        assert!(
            !shell
                .state()
                .unwrap()
                .records
                .iter()
                .any(|r| r["data"]["debit"].is_object())
        );
    }

    #[test]
    fn workload_claim_needs_the_bound_permit_and_original_target() {
        use conduit_controller::instances::{self, LaunchBlock};
        let dir = temporary();
        let shell = Arc::new(fixture(&dir.path().join("store"), true));
        let worker = actor(&shell, "worker");
        let mut instance = None;
        change_state(&shell, |s| {
            instance = Some(instances::running(s, &shell.context, &worker))
        });
        let instance = instance.unwrap();
        let mut queued = shell.commit(turn(&shell, "first", "owned")).unwrap();
        let permit = queued.intents[0].permit.as_mut().unwrap();
        let attempt = permit.key().clone();
        let refused = Some(LaunchBlock::Reservation);
        let claim = |reserved| shell.claim_workload(&attempt, &instance, reserved, || true);
        assert_eq!(claim(true).unwrap(), refused, "no handoff to Runner");
        shell
            .writer
            .lock()
            .unwrap()
            .reservations
            .bind_runner(&shell, &attempt, Some(permit))
            .unwrap();
        assert_eq!(
            claim(false).unwrap(),
            refused,
            "cannot skip the reservation"
        );
        assert_eq!(
            shell
                .claim_workload(&attempt, &instance, true, || {
                    assert!(matches!(
                        shell.writer.try_lock(),
                        Err(std::sync::TryLockError::WouldBlock)
                    ));
                    false
                })
                .unwrap(),
            Some(LaunchBlock::Machine)
        );
        assert!(permit.active());
        let original = shell.state().unwrap();
        for (field, value) in [
            ("target", json!("another")),
            ("guard_wait", json!({})),
            ("attempt", json!(attempt.1 + 1)),
            ("id", json!("another")),
            ("state", json!("succeeded")),
            ("dispatchConfirmed", json!(true)),
        ] {
            change_state(&shell, |s| {
                let v = s
                    .invocations
                    .iter_mut()
                    .find(|v| v["id"] == attempt.0)
                    .unwrap();
                v[field] = value;
            });
            if field == "dispatchConfirmed" {
                // An ignored confirmation cannot license a second write.
                assert!(claim(true).unwrap_err().to_string().contains("CON-041"));
            } else {
                assert_eq!(claim(true).unwrap(), refused, "{field}");
            }
            assert!(permit.active());
            change_state(&shell, |s| *s = (*original).clone());
        }
        interrupt(&shell, &attempt.0, "cancel");
        assert_eq!(used(&shell, "first"), 0);
    }

    #[test]
    fn runner_rejects_a_descriptor_without_its_permit() {
        let dir = temporary();
        let shell = Arc::new(fixture(&dir.path().join("store"), true));
        let runner = crate::runner::Runner::for_test(&shell, dir.path().join("unused")).unwrap();
        let worker = runner.assignment_peer(&actor(&shell, "worker"), false);
        let queued = shell.commit(turn(&shell, "first", "owned")).unwrap();
        let result = runner.dispatch(&queued.intents[0].descriptor);
        assert!(result.err().is_some_and(|e| e.contains("CON-041")));
        assert!(queued.intents[0].permit.as_ref().unwrap().active());
        assert_eq!(worker.load(Ordering::SeqCst), 0);
        interrupt(&shell, queued.ticket.invocation().unwrap(), "cancel");
        assert_eq!(used(&shell, "first"), 0);
    }

    #[test]
    fn runner_cannot_reacquire_a_confirmed_dispatch() {
        let dir = temporary();
        let shell = Arc::new(fixture(&dir.path().join("store"), true));
        let runner = crate::runner::Runner::for_test(&shell, dir.path().join("unused")).unwrap();
        let worker = runner.assignment_peer(&actor(&shell, "worker"), false);
        let queued = shell.commit(turn(&shell, "first", "owned")).unwrap();
        let descriptor = queued.intents[0].descriptor.clone();
        let calls = Receipts::default();
        shell
            .drive_committed(queued.intents, vec![], vec![], false, &calls)
            .unwrap();
        assert_eq!(calls.0.lock().unwrap().len(), 1);
        assert!(shell.writer.lock().unwrap().reservations.is_empty());
        let result = runner.dispatch(&descriptor);
        assert!(result.err().is_some_and(|e| e.contains("CON-041")));
        assert_eq!(worker.load(Ordering::SeqCst), 0);
        shell
            .complete(
                queued.ticket.invocation().unwrap(),
                1,
                json!({"kind":"missing"}),
                &calls,
            )
            .unwrap();
        assert_eq!(used(&shell, "first"), 1);
    }

    #[test]
    fn shutdown_fences_a_live_runner_permit() {
        let dir = temporary();
        let shell = Arc::new(fixture(dir.path(), true));
        let mut queued = shell.commit(turn(&shell, "first", "queued")).unwrap();
        let permit = queued.intents[0].permit.as_mut().unwrap();
        let key = permit.key().clone();
        shell
            .writer
            .lock()
            .unwrap()
            .reservations
            .bind_runner(&shell, &key, Some(permit))
            .unwrap();
        drop(shell);
        assert!(!permit.active());
        assert_eq!(used(&open(dir.path()), "first"), 0);
    }

    #[test]
    fn runner_from_another_shell_cannot_take_the_call() {
        let dir = temporary();
        let shell = fixture(&dir.path().join("store"), true);
        let other = Arc::new(fixture(&dir.path().join("other"), true));
        let runner = crate::runner::Runner::for_test(&other, dir.path().join("unused")).unwrap();
        let result = shell.begin(turn(&shell, "first", "mismatch"), &runner);
        assert!(
            result
                .err()
                .is_some_and(|e| e.contains("another controller"))
        );
        assert_eq!(used(&shell, "first"), 0);
    }

    #[test]
    fn already_handed_cannot_be_swept_as_unsent() {
        let dir = temporary();
        let shell = fixture(dir.path(), true);
        let queued = shell.commit(turn(&shell, "first", "owned")).unwrap();
        let permit = queued.intents[0].permit.as_ref().unwrap();
        assert!(shell.handoff(permit).unwrap());
        let result = shell.persist_delivery(
            &mut shell.writer.lock().unwrap(),
            permit.key(),
            Delivery::Unsent("queue drained"),
        );
        assert!(result.is_err());
        shell
            .settle_pending(&mut shell.writer.lock().unwrap())
            .unwrap();
        cause(
            &shell,
            &queued.ticket.try_reply().unwrap().unwrap(),
            "outcome",
            "unknown",
        );
        assert_eq!(used(&shell, "first"), 1);
    }

    #[test]
    fn cancelled_queue_cannot_open_a_handoff() {
        let dir = temporary();
        let shell = fixture(dir.path(), true);
        let queued = shell.commit(turn(&shell, "first", "lost")).unwrap();
        let permit = queued.intents[0].permit.as_ref().unwrap();
        interrupt(&shell, queued.ticket.invocation().unwrap(), "cancel");
        assert!(!shell.handoff(permit).unwrap());
        assert!(
            shell
                .persist_delivery(
                    &mut shell.writer.lock().unwrap(),
                    permit.key(),
                    Delivery::Handed
                )
                .is_err()
        );
        assert_eq!(used(&shell, "first"), 0);
    }

    #[test]
    fn confirmation_store_failure_is_uncertain() {
        cell("returned", "write", "unknown");
    }
    #[test]
    fn failed_handoff_write_is_unsent() {
        cell("before", "write", "unsent");
    }
    #[test]
    fn lost_answer_write_is_uncertain() {
        cell("handed", "answer-write", "unknown");
    }
    #[test]
    fn malformed_answer_is_uncertain() {
        cell("handed", "malformed", "unknown");
    }
    #[test]
    fn invalid_annotation_spends_one_turn_and_settles_unknown() {
        cell("handed", "invalid-annotation", "unknown");
    }
    #[test]
    fn missing_answer_is_uncertain() {
        cell("handed", "missing", "unknown");
    }

    #[test]
    fn later_proof_corrects_only_the_uncertain_debit_once() {
        let dir = temporary();
        let shell = fixture(dir.path(), true);
        let calls = Receipts::default();
        require_fresh_login(&shell, true);
        let head = shell.begin(turn(&shell, "first", "head"), &calls).unwrap();
        let ask = calls.0.lock().unwrap()[0].0.clone();
        let id = head.invocation().unwrap();
        let adapter = Adapter {
            shell: &shell,
            stage: "handed",
            action: "error",
            received: AtomicUsize::default(),
        };
        assert!(
            shell
                .complete(ask.as_str().unwrap(), 1, single_report(&shell), &adapter)
                .is_err()
        );
        assert_settlement(&shell, id, "unknown", "OPS-007");
        drop(shell);
        let shell = open(dir.path());
        for (attempt, result) in [(2, json!({"kind":"not-sent"})), (1, success(&shell))] {
            shell.complete(id, attempt, result, &calls).unwrap();
            assert_settlement(&shell, id, "unknown", "OPS-007");
        }
        for _ in 0..2 {
            shell
                .complete(id, 1, json!({"kind":"not-sent"}), &calls)
                .unwrap();
            assert_settlement(&shell, id, "unsent", "OPS-007");
            let state = shell.state().unwrap();
            let v = state.invocations.iter().find(|v| v["id"] == id).unwrap();
            assert_eq!(v["state"], "unknown");
        }
    }

    #[test]
    fn dropped_queue_panics_before_teardown() {
        let dir = temporary();
        let shell = fixture(dir.path(), true);
        let queued = shell.commit(turn(&shell, "first", "lost")).unwrap();
        let dropped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| drop(queued)));
        assert!(dropped.is_err(), "missing immediate drop check");
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| drop(shell)));
        assert!(caught.is_err(), "lost the earlier failure");
    }

    #[test]
    fn poison_disarms_a_live_queue_without_writing() {
        let dir = temporary();
        let shell = fixture(dir.path(), true);
        let queued = shell.commit(turn(&shell, "first", "poison")).unwrap();
        shell.outcome_unknown.cancel();
        let permit = queued.intents[0].permit.as_ref().unwrap();
        assert!(shell.handoff(permit).is_err());
        shell
            .settle_pending(&mut shell.writer.lock().unwrap())
            .unwrap();
        assert!(!permit.active());
        drop(shell);
        assert_eq!(used(&open(dir.path()), "first"), 1);
    }

    #[test]
    #[should_panic(expected = "dispatch reservations dropped without settlement")]
    fn forgotten_queue_key_is_detected() {
        let dir = temporary();
        let shell = fixture(dir.path(), true);
        let committed = shell.commit(turn(&shell, "first", "lost")).unwrap();
        assert!(committed.intents[0].permit.is_some());
        drop(committed);
    }
    #[test]
    #[should_panic(expected = "dispatch reservations dropped without settlement")]
    fn forgotten_queue_is_detected_at_shutdown() {
        let dir = temporary();
        let shell = fixture(dir.path(), true);
        std::mem::forget(shell.commit(turn(&shell, "first", "lost")).unwrap());
        drop(shell);
    }
}
