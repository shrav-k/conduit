use super::*;
const KEY: &str = "io.github.shrav-k.conduit/limits";
const START: &str = "2026-11-21T13:01:00Z";
const ASK: &str = "2026-11-21T13:02:00Z";
const HIGH: &str = "2026-11-21T13:02:01Z";
const END: &str = "2026-11-21T13:02:02Z";
const RESET: &str = "2026-11-21T14:00:00Z";
const AFTER: &str = "2026-11-21T14:00:01Z";
const RETRY: &str = "2026-11-21T14:00:02Z";
const NEXT: &str = "2026-11-21T19:00:00Z";
const ID: &str = "example/all/300m";
const WEEK: &str = "example/all/10080m";

struct Lab {
    shell: Shell,
    temp: tempfile::TempDir,
    steps: Value,
    login: String,
    turn: Value,
    call: Value,
}

fn complete(id: &Value, payload: Value) -> Value {
    json!({"kind":"complete","invocation":id,"attempt":1,"completion":payload})
}

impl Lab {
    fn new() -> Self {
        let temp = temporary();
        let case = repository().join("conformance/conventions/requests/role-margin");
        let steps = boundary::value(&case.join("case.yaml")).unwrap()["steps"].clone();
        let shell = established_case(temp.path(), &case, 15);
        let login = actor(&shell, "login");
        let turn = shell
            .state()
            .unwrap()
            .invocations
            .iter()
            .find(|v| v["margin_start"].is_object())
            .unwrap()["id"]
            .clone();
        let call = json!({"kind":"invoke","request":{
            "identity":{"kind":"object","id":actor(&shell,"root")},
            "tool":"call-b.turn.v1","arguments":{}}});
        Self {
            shell,
            temp,
            steps,
            login,
            turn,
            call,
        }
    }
    fn reopen(self) -> Self {
        let Self {
            shell,
            temp,
            steps,
            login,
            turn,
            call,
        } = self;
        drop(shell);
        let shell = open(temp.path());
        assert_memory_equals_disk(&shell);
        Self {
            shell,
            temp,
            steps,
            login,
            turn,
            call,
        }
    }
    fn disk(&self) -> Value {
        crate::store_checks::committed_document(self.temp.path())["guard_reports"][&self.login]
            ["margins"]
            .clone()
    }
    fn event(&self, time: &str, input: Value) -> GuardEvent {
        guard_event(&self.shell, time, input)
    }
    fn ask(&self, time: &str) -> (Value, Value) {
        let wait = self.event(time, self.call.clone());
        let hook = wait.reply["hook"].clone();
        assert!(hook.is_string(), "expected a fresh hook");
        let discovery = expand(
            &self.steps[13]["input"]["completion"],
            &BTreeMap::new(),
            &self.shell.context.core_package,
        );
        let t = self.event(time, complete(&hook, discovery));
        assert_eq!(
            t.external_intents[0]["call"]["params"]["arguments"]["roleMargins"],
            json!([])
        );
        (wait.reply["invocation"].clone(), hook)
    }
    fn answer(&self, hook: &Value, at: &str, epoch: &str) -> Value {
        let mut p = self.steps[14]["input"]["completion"].clone();
        let read = &mut p["result"]["_meta"][KEY];
        read["observedAt"] = json!(at);
        read["windows"][0]["resetsAt"] = json!(epoch);
        read["windows"][0]["usedPercent"] = json!(25);
        p["result"]["structuredContent"]["guard"]["observedAt"] = json!(at);
        complete(hook, p)
    }
    fn close(&self, time: &str) -> Value {
        let mut p = self.steps[32]["input"]["completion"].clone();
        p["result"]["_meta"][KEY]["observedAt"] = json!(time);
        complete(&self.turn, p)
    }
    // A start at `at`. If the controller asks, the client answers a fresh
    // 25% reading in the epoch ending at `epoch`. Returns whether it started
    // and the hook's arguments, if it asked.
    fn attempt(&self, at: &str, epoch: &str) -> (bool, Option<Value>) {
        let request = self.event(at, self.call.clone());
        let id = request.reply["invocation"].clone();
        let hook = request.reply["hook"].clone();
        if !hook.is_string() {
            return (was_sent(&request, &id), None);
        }
        let discovery = expand(
            &self.steps[13]["input"]["completion"],
            &BTreeMap::new(),
            &self.shell.context.core_package,
        );
        let asked = self.event(at, complete(&hook, discovery));
        let arguments = asked.external_intents[0]["call"]["params"]["arguments"].clone();
        let t = self.event(at, self.answer(&hook, at, epoch));
        (was_sent(&t, &id), Some(arguments))
    }
}
fn was_sent(t: &GuardEvent, id: &Value) -> bool {
    t.external_intents.iter().any(|e| e["invocation"] == *id)
}

#[test]
fn guard_reads_the_bound_logins_usage_after_reopen() {
    // Agent a closes at 21%. Agent b has no readings of its own, but holds
    // a separate grant to the same login. Only the login can supply this read.
    let l = Lab::new();
    l.event(
        "2026-11-21T13:01:01Z",
        complete(&l.turn, l.steps[15]["input"]["completion"].clone()),
    );
    let l = l.reopen();
    let agent = login_holder(&l.shell, "b");
    assert_eq!(agent["login_link"]["resource"], l.login);
    let other = actor(&l.shell, "gone");
    let disk = crate::store_checks::committed_document(l.temp.path());
    let usage = &disk["limit_observations"];
    assert_eq!(usage[&l.login]["newest"]["invocation"], l.turn);
    assert!(usage[agent["id"].as_str().unwrap()].is_null());
    assert!(usage[&other].is_null());

    let wait = l.event(ASK, l.call.clone());
    assert_eq!(wait.external_intents[0]["target"], l.login);
    let hook = &wait.reply["hook"];
    let discovery = expand(
        &l.steps[13]["input"]["completion"],
        &BTreeMap::new(),
        &l.shell.context.core_package,
    );
    let asked = l.event(ASK, complete(hook, discovery));
    let intent = &asked.external_intents[0];
    assert_eq!(intent["target"], l.login);
    let args = &intent["call"]["params"]["arguments"];
    let limits = &args["limits"];
    assert_eq!(limits["newest"]["invocation"], l.turn);
    assert_eq!(limits["windows"][0]["usedPercent"], 21);
    assert_eq!(args["roleMargins"][0]["pairs"], json!([[10, 21]]));

    let mut answer = l.answer(hook, ASK, RESET);
    answer["completion"]["result"]["structuredContent"]["roleMargins"] =
        json!([{"hold": false, "discardLast": false}]);
    let sent = l.event(ASK, answer);
    assert!(was_sent(&sent, &wait.reply["invocation"]));
    let disk = crate::store_checks::committed_document(l.temp.path());
    assert_eq!(
        disk["limit_observations"][&l.login]["newest"]["invocation"],
        *hook
    );
    assert!(disk["limit_observations"][&other].is_null());
}

#[test]
fn newer_high_without_reset() {
    let l = Lab::new();
    let b = l.event(START, l.call.clone()).reply["invocation"].clone();
    l.event(
        START,
        complete(
            &b,
            json!({"kind":"result","result":{"isError":false,"content":[]}}),
        ),
    );
    let (id, hook) = l.ask(ASK);
    let mut close = l.close(HIGH);
    let read = &mut close["completion"]["result"]["_meta"][KEY];
    read["usageAllowed"] = json!(true);
    read["windows"][0]["usedPercent"] = json!(96);
    read["windows"][0]["resetsAt"] = Value::Null;
    let end = l.event(HIGH, close);
    assert!(
        end.records
            .iter()
            .any(|r| r["data"]["limits"]["windows"][0]["usedPercent"] == 96)
    );
    let t = l.event(END, l.answer(&hook, ASK, RESET));
    let m = l.disk();
    assert!(
        !was_sent(&t, &id),
        "older 25% dispatched over 96% with null reset, latest is ask={}, gaps={}",
        m["latest"][ID]["invocation"] == hook,
        m["gaps"]
    );
}

#[test]
fn denial_after_old_reset() {
    unidentified(true)
}
#[test]
fn store_denial_only() {
    unidentified(false)
}
fn unidentified(paid: bool) {
    let l = Lab::new();
    let mut close = l.close(AFTER);
    let read = &mut close["completion"]["result"]["_meta"][KEY];
    read["windows"] = json!([]);
    read["noWindows"] = json!("read-failed");
    if paid {
        read["paidUsage"] = json!({"inUse":true,"possible":null,"resetsAt":null});
    }
    let end = l.event(AFTER, close);
    assert!(
        end.records
            .iter()
            .any(|r| r["data"]["limits"]["usageAllowed"] == false
                && (r["data"]["limits"]["paidUsage"]["inUse"] == true) == paid)
    );
    let crossed = l.disk()["crossing"].clone();
    assert_eq!(crossed["observedAt"], AFTER);
    // The only reading's window ended at 14:00, so the crossing names none.
    assert!(crossed["windows"][0]["id"].is_null(), "{crossed}");
    let l = l.reopen();
    assert_eq!(l.disk()["crossing"], crossed);
    // No reset can end it: a start holds without an ask, and says so (D-06).
    let request = l.event(RETRY, l.call.clone());
    assert!(
        !request.reply["hook"].is_string() && request.external_intents.is_empty(),
        "{}",
        request.reply
    );
    let d = &request.reply["structuredContent"]["diagnostics"][0];
    assert_eq!(d["ruleId"], "IMP-013");
    assert!(
        d["message"]["text"].as_str().unwrap().ends_with(
            "The crossing names no usage window, so no reported reset can end this hold."
        ),
        "{d}"
    );
    assert_eq!(l.disk()["crossing"], crossed);
}

#[test]
fn two_barriers_one_expired() {
    let l = Lab::new();
    let mut close = l.close(HIGH);
    let read = &mut close["completion"]["result"]["_meta"][KEY];
    let mut second = read["windows"][0].clone();
    second["id"] = json!(WEEK);
    second["windowMinutes"] = json!(10080);
    second["resetsAt"] = json!(NEXT);
    read["windows"].as_array_mut().unwrap().push(second);
    l.event(HIGH, close);
    assert_eq!(l.disk()["crossing"]["windows"].as_array().unwrap().len(), 2);
    let l = l.reopen();
    let t = l.event(AFTER, l.call.clone());
    assert!(t.external_intents.is_empty());
    let d = &t.reply["structuredContent"]["diagnostics"][0];
    assert_eq!(d["ruleId"], "IMP-013");
    assert!(
        d["message"]["text"].as_str().unwrap().contains(WEEK),
        "unnamed remaining barrier: {}",
        d["message"]["text"]
    );
}

fn one_fault(fault: store::WriteFault) {
    let l = Lab::new();
    let close = l.close(HIGH);
    assert_eq!(
        close["completion"]["result"]["_meta"][KEY]["usageAllowed"],
        false
    );
    fail_writes(&l.shell, fault, 1);
    l.shell
        .evidence
        .lock()
        .unwrap()
        .push_back(evidence("complete", HIGH, 48).unwrap());
    let end = l.shell.trace_last(GuardEvent::capture, || {
        l.shell.begin(close, &MissingExecutor).unwrap();
    });
    assert_memory_equals_disk(&l.shell);
    let committed = l.disk()["crossing"].is_object();
    let l = l.reopen();
    let request = l.event(END, l.call.clone());
    let mut sent = was_sent(&request, &request.reply["invocation"]);
    if request.reply["hook"].is_string() {
        let hook = &request.reply["hook"];
        let discovery = expand(
            &l.steps[13]["input"]["completion"],
            &BTreeMap::new(),
            &l.shell.context.core_package,
        );
        l.event(END, complete(hook, discovery));
        let t = l.event(END, l.answer(hook, END, RESET));
        sent |= was_sent(&t, &request.reply["invocation"]);
    }
    assert!(
        committed && !sent && l.disk()["crossing"].is_object(),
        "crossing durable={}, sent before reset={}, end rule={}",
        committed,
        sent,
        end.reply["structuredContent"]["diagnostics"][0]["ruleId"]
    );
}
#[test]
fn denied_close_first_write_fails() {
    one_fault(store::WriteFault::Write);
}
#[test]
fn denied_close_readback_control() {
    one_fault(store::WriteFault::DirectorySync);
}

fn warning_reversal(fault: Option<store::WriteFault>) {
    let temp = temporary();
    let case = repository().join("conformance/conventions/requests/role-margin");
    let steps = boundary::value(&case.join("case.yaml")).unwrap()["steps"].clone();
    let shell = established_case(temp.path(), &case, 14);
    let login = actor(&shell, "login");
    let hook = json!(shell.state().unwrap().guard_asks[&login].invocation);
    let mut answer = steps[14]["input"]["completion"].clone();
    let mut w = single_use_warning();
    w["observedAt"] = json!(START);
    w["source"]["client"] = answer["result"]["_meta"][KEY]["client"].clone();
    w["window"] = json!({"id":ID,"resetsAt":RESET,"usedPercent":85});
    w["lever"] = json!({"pointer":"/guard/windows/default/warnAt","value":80});
    answer["result"]["structuredContent"]["guard"] = w;
    answer["result"]["_meta"][KEY]["windows"][0]["usedPercent"] = json!(85);
    let released = guard_event(&shell, START, complete(&hook, answer));
    let invoke = &released.external_intents[0]["invocation"];
    let report =
        || crate::store_checks::committed_document(temp.path())["guard_reports"][&login].clone();
    assert_eq!(report()["ended"], "single-use");
    assert_eq!(report()["margins"]["gaps"], 1);
    assert!(
        shell
            .state()
            .unwrap()
            .invocations
            .iter()
            .any(|v| v["id"] == *invoke
                && v["singleUse"].is_object()
                && v.get("debit").is_none()
                && v["dispatchConfirmed"] != true)
    );
    if let Some(fault) = fault {
        fail_writes(&shell, fault, 1);
    }
    shell
        .evidence
        .lock()
        .unwrap()
        .push_back(evidence("complete", "2026-11-21T13:01:02Z", 48).unwrap());
    let end = shell.trace_last(GuardEvent::capture, || {
        shell
            .complete(
                invoke.as_str().unwrap(),
                1,
                json!({"kind":"lease-expired","sent":false}),
                &MissingExecutor,
            )
            .unwrap();
    });
    assert_memory_equals_disk(&shell);
    let r = report();
    assert!(
        r["ended"].is_null() && r["margins"]["gaps"] == 0 && r["margins"]["uses"] == 0,
        "proved unsent, ended={}, gaps={}, uses={}, rule={}",
        r["ended"],
        r["margins"]["gaps"],
        r["margins"]["uses"],
        end.reply["structuredContent"]["diagnostics"][0]["ruleId"]
    );
}
#[test]
fn unsent_control() {
    warning_reversal(None);
}
#[test]
fn unsent_after_write() {
    warning_reversal(Some(store::WriteFault::DirectorySync));
}
#[test]
fn unsent_before_write() {
    warning_reversal(Some(store::WriteFault::Write));
}

#[test]
fn store_proved_non_send_releases_both() {
    for cause in [
        json!({"kind":"not-sent"}),
        json!({"kind":"lease-expired","sent":false}),
        json!({"kind":"epoch-refused"}),
    ] {
        let temp = temporary();
        let case = repository().join("conformance/conventions/requests/role-margin");
        let shell = established_case(temp.path(), &case, 14);
        let login = actor(&shell, "login");
        let hook = json!(shell.state().unwrap().guard_asks[&login].invocation);
        let call = json!({"kind":"invoke","request":{"identity":{"kind":"object","id":actor(&shell,"root")},"tool":"call-b.turn.v1","arguments":{}}});
        let waiting = guard_event(&shell, START, call.clone());
        assert_eq!(waiting.reply["hook"], hook);
        let t = guard_event(&shell, "2026-11-21T13:01:01Z", complete(&hook, cause));
        assert!(t.external_intents.is_empty() && t.no_guard_asks);
        assert_eq!(t.request_replies.iter().filter(|r| r.reply["structuredContent"]["diagnostics"][0]["properties"]["guard"]["noReport"]=="not-dispatched").count(),2);
        let t = guard_event(&shell, "2026-11-21T13:02:00Z", call.clone());
        assert!(t.external_intents.is_empty());
        let t = guard_event(&shell, "2026-11-21T13:02:01Z", call);
        assert!(t.reply["hook"].is_string());
    }
}

#[test]
fn store_pre_dispatch_close_stays_gap() {
    let temp = temporary();
    let case = repository().join("conformance/conventions/requests/role-margin");
    let steps = boundary::value(&case.join("case.yaml")).unwrap()["steps"].clone();
    let shell = established_case(temp.path(), &case, 14);
    let login = actor(&shell, "login");
    let hook = json!(shell.state().unwrap().guard_asks[&login].invocation);
    let release = guard_event(
        &shell,
        "2026-11-21T13:01:00.800Z",
        complete(&hook, steps[14]["input"]["completion"].clone()),
    );
    let id = &release.external_intents[0]["invocation"];
    let mut p = steps[32]["input"]["completion"].clone();
    let read = &mut p["result"]["_meta"][KEY];
    read["observedAt"] = json!("2026-11-21T13:01:00.200Z");
    read["usageAllowed"] = json!(true);
    read["windows"][0]["usedPercent"] = json!(11);
    let end = guard_event(&shell, "2026-11-21T13:01:10Z", complete(id, p));
    assert!(
        end.records
            .iter()
            .any(|r| r["data"]["limits"]["windows"][0]["usedPercent"] == 11)
    );
    drop(shell);
    let shell = open(temp.path());
    assert_memory_equals_disk(&shell);
    let margins =
        crate::store_checks::committed_document(temp.path())["guard_reports"][&login]["margins"]
            .clone();
    assert_eq!(margins["gaps"], 1);
    assert_eq!(margins["rows"], json!([]));
}

#[test]
fn earlier_controller_with_measured_config() {
    let temp = temporary();
    // Recreate the earlier controller's shape on this fixture's own trust
    // domain. Cancel the waiter, then keep just its successful report.
    let case = repository().join("conformance/conventions/requests/role-margin");
    let shell = established_case(temp.path(), &case, 14);
    let login = actor(&shell, "login");
    let hook = json!(shell.state().unwrap().guard_asks[&login].invocation);
    let waiter = shell
        .state()
        .unwrap()
        .invocations
        .iter()
        .find(|v| v["guard_wait"] == hook)
        .unwrap()["id"]
        .clone();
    guard_event(&shell, START, json!({"kind":"cancel","invocation":waiter}));
    let mut answer =
        boundary::value(&case.join("case.yaml")).unwrap()["steps"][14]["input"]["completion"]
            .clone();
    answer["result"]["_meta"]
        .as_object_mut()
        .unwrap()
        .remove(KEY);
    answer["result"]["structuredContent"]
        .as_object_mut()
        .unwrap()
        .remove("roleMargins");
    answer["result"]["structuredContent"]["guard"]["validForSeconds"] = json!(60);
    guard_event(&shell, START, complete(&hook, answer));
    drop(shell);
    let mut stored = crate::store_checks::committed(temp.path());
    let mut old = serde_json::to_value(&stored.state.guard_reports).unwrap();
    assert_eq!(old[&login]["report"]["allow"], true);
    old[&login].as_object_mut().unwrap().remove("margins");
    // Translate the fixture clock to the reopen clock without changing
    // the interval between observation and keep.
    let now = chrono::Utc::now().to_rfc3339();
    old[&login]["report"]["observedAt"] = json!(now);
    old[&login]["keptAt"] = json!(now);
    stored.state.guard_reports = serde_json::from_value(old).unwrap();
    let store = crate::store_checks::open_store(temp.path()).unwrap();
    store.write(&stored).unwrap();
    drop(store);
    let shell = open(temp.path());
    let login = actor(&shell, "login");
    let old = crate::store_checks::committed_document(temp.path())["guard_reports"][&login].clone();
    assert_eq!(old["report"]["allow"], true);
    assert!(old.get("margins").is_none());
    let call = json!({"kind":"invoke","request":{"identity":{"kind":"object","id":actor(&shell,"root")},"tool":"call-b.turn.v1","arguments":{}}});
    let now = chrono::Utc::now();
    let elapsed = now
        - chrono::DateTime::parse_from_rfc3339(old["keptAt"].as_str().unwrap())
            .unwrap()
            .with_timezone(&chrono::Utc);
    assert!((0..60).contains(&elapsed.num_seconds()));
    let t = guard_event(&shell, &now.to_rfc3339(), call);
    assert!(
        !t.external_intents
            .iter()
            .any(|intent| intent["invocation"] == t.reply["invocation"]
                && intent["call"]["method"] == "tools/call"),
        "reused an older permission without opening limits, hook={}, ended={}",
        t.reply["hook"],
        old["ended"]
    );
    assert!(
        t.reply["hook"].is_string()
            || t.reply["structuredContent"]["diagnostics"][0]["ruleId"] == "IMP-013"
    );
}

// One seeded store history stays as an integration check of the writer, its
// store and the request paths. The generated proof is the controller's
// in-memory property test (`guard::model_tests`). A small, independent rule
// for this history. Each item is an online ask. A turn still in flight can return a newer reading between
// sampling and delivery. The generator uses seconds and integer percentages.
#[derive(Debug)]
struct Sample {
    at: i64,
    reset: Option<i64>,
    used: u64,
    ordinary: Option<bool>,
    paid: bool,
    fresh: bool,
    superseded: bool,
    failed: bool,
    threshold: u64,
}

#[derive(Default)]
struct Model {
    barrier: Option<i64>,
}

impl Model {
    fn decide(&mut self, s: &Sample, increases: &[u64]) -> bool {
        if self.barrier.is_some_and(|end| end > s.at) {
            return false;
        }
        if s.ordinary == Some(false) || s.paid {
            self.barrier = Some(s.reset.unwrap_or(i64::MAX));
            return false;
        }
        if s.failed || s.superseded || !s.fresh || s.ordinary != Some(true) {
            return false;
        }
        if s.reset.is_none_or(|end| end <= s.at) || s.used >= s.threshold {
            return false;
        }
        self.barrier = None;
        increases.len() < 3 || 100 - s.used >= 2 + increases.iter().rev().take(8).max().unwrap()
    }
}

fn random(seed: &mut u64) -> u64 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    *seed
}

fn clock(seconds: i64) -> String {
    chrono::DateTime::from_timestamp(seconds, 0)
        .unwrap()
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

fn fault_event(shell: &Shell, time: &str, input: Value, count: usize) -> GuardEvent {
    fail_writes(shell, store::WriteFault::Write, count);
    shell
        .evidence
        .lock()
        .unwrap()
        .push_back(evidence("complete", time, 48).unwrap());
    let t = shell.trace_last(GuardEvent::capture, || {
        shell.begin(input, &MissingExecutor).unwrap();
    });
    assert!(t.external_intents.is_empty());
    assert_memory_equals_disk(shell);
    t
}

#[test]
fn denial_waits_for_the_correction_to_land() {
    for shutdown in [false, true] {
        let l = Lab::new();
        fault_event(&l.shell, HIGH, l.close(HIGH), 2);
        assert!(
            l.shell
                .writer
                .lock()
                .unwrap()
                .held_records
                .iter()
                .any(RecordFault::has_guard_evidence)
        );
        assert!(l.disk()["crossing"].is_null());
        if !shutdown {
            let blocked = l.event(END, l.call.clone());
            assert!(blocked.external_intents.is_empty());
            assert_eq!(
                blocked.reply["structuredContent"]["diagnostics"][0]["ruleId"],
                "IMP-013"
            );
        }
        let l = l.reopen();
        assert_eq!(l.disk()["crossing"]["invocation"], l.turn);
        assert!(l.event(END, l.call.clone()).external_intents.is_empty());
    }
}

#[test]
fn report_only_denial_after_reset_survives_a_failed_ask_write() {
    let l = Lab::new();
    l.event(
        START,
        complete(
            &l.turn,
            json!({"kind":"result","result":{"content":[],"isError":false}}),
        ),
    );
    let (_, hook) = l.ask(AFTER);
    let mut answer = l.answer(&hook, AFTER, NEXT);
    answer["completion"]["result"]["_meta"]
        .as_object_mut()
        .unwrap()
        .remove(KEY);
    let report = &mut answer["completion"]["result"]["structuredContent"]["guard"];
    report["allow"] = json!(false);
    report["reason"] = json!("paid-in-use");
    report["paidUsage"]["inUse"] = json!(true);
    report["lever"] = json!({"pointer":"/guard/paidUsage","value":"refuse"});
    report["lifts"] = json!("newer-report");
    fault_event(&l.shell, AFTER, answer, 1);
    assert_eq!(l.disk()["crossing"]["observedAt"], AFTER);
    assert_eq!(l.disk()["crossing"]["windows"][0]["resetsAt"], Value::Null);
    let l = l.reopen();
    // An unknown epoch lets a start ask. The fresh reading's reset (19:00)
    // then holds: it is known, and still ahead.
    let (sent, _) = l.attempt(RETRY, NEXT);
    assert!(!sent, "started inside the crossing's epoch");
    assert_eq!(l.disk()["crossing"]["observedAt"], AFTER);
}

// IMP-013 and D-06 (item 747): an unknown-epoch crossing holds until a known
// reset is observed. A start asks and the hook learns no unknown epoch. The
// fresh reading's reset then holds without an ask, across a reopen, until it
// passes, and only a read after it lifts.
#[test]
fn unknown_epoch_crossing_holds_until_a_known_reset_passes() {
    let l = Lab::new();
    let mut close = l.close(HIGH);
    close["completion"]["result"]["_meta"][KEY]["windows"][0]["resetsAt"] = Value::Null;
    l.event(HIGH, close);
    assert!(l.disk()["crossing"]["windows"][0]["resetsAt"].is_null());
    let l = l.reopen();
    let (at, epoch) = ("2026-11-21T14:00:05Z", "2026-11-21T15:00:00Z");
    let (sent, arguments) = l.attempt(at, epoch);
    let arguments = arguments.expect("an unknown epoch lets a start ask");
    assert!(arguments.get("crossing").is_none(), "{arguments}");
    assert!(!sent, "started inside the crossing's epoch");
    let barrier = l.disk()["crossing"]["windows"][0].clone();
    assert_eq!(barrier["resetsAt"], epoch, "{barrier}");
    assert_eq!(barrier["knownAt"], at, "{barrier}");
    let l = l.reopen();
    let (sent, arguments) = l.attempt("2026-11-21T14:59:59Z", epoch);
    assert!(
        !sent && arguments.is_none(),
        "a known reset ahead holds without an ask"
    );
    let (at, epoch) = ("2026-11-21T15:00:05Z", "2026-11-21T20:00:00Z");
    let (sent, arguments) = l.attempt(at, epoch);
    assert_eq!(
        arguments.expect("an elapsed known reset asks")["crossing"],
        json!({"windows":[{"id":ID,"resetsAt":"2026-11-21T15:00:00Z"}]})
    );
    assert!(sent, "a read after the known reset lifts");
    assert!(l.disk()["crossing"].is_null());
}

// Re-check 3, M1 (item 747): a barrier merge is a lattice join, so a crossing
// is never lost when it meets an existing barrier, in any arrival order.
fn deny_answer(l: &Lab, hook: &Value, at: &str, epoch: &str, paid: bool) -> Value {
    let mut a = l.answer(hook, at, epoch);
    let read = &mut a["completion"]["result"]["_meta"][KEY];
    read["windows"][0]["usedPercent"] = json!(100);
    if paid {
        read["paidUsage"] = json!({"inUse":true,"possible":null,"resetsAt":null});
    } else {
        read["usageAllowed"] = json!(false);
    }
    a
}

fn ask_at(l: &Lab, at: &str) -> (Value, Value) {
    let request = l.event(at, l.call.clone());
    let id = request.reply["invocation"].clone();
    let hook = request.reply["hook"].clone();
    assert!(hook.is_string(), "{at}: no ask: {}", request.reply);
    let discovery = expand(
        &l.steps[13]["input"]["completion"],
        &BTreeMap::new(),
        &l.shell.context.core_package,
    );
    l.event(at, complete(&hook, discovery));
    (id, hook)
}

// An unknown-epoch barrier from 13:02:01 meets a crossing observed at
// 19:30:05 whose reset, 00:00, is known. A fresh read at 19:31:05 in the
// same epoch does not start.
fn known_after_unknown(paid: bool) {
    let l = Lab::new();
    let mut close = l.close(HIGH);
    close["completion"]["result"]["_meta"][KEY]["windows"][0]["resetsAt"] = Value::Null;
    l.event(HIGH, close);
    assert!(l.disk()["crossing"]["windows"][0]["resetsAt"].is_null());
    let (at, epoch) = ("2026-11-21T19:30:05Z", "2026-11-22T00:00:00Z");
    let (id, hook) = ask_at(&l, at);
    let t = l.event(at, deny_answer(&l, &hook, at, epoch, paid));
    assert!(!was_sent(&t, &id));
    let barrier = l.disk()["crossing"]["windows"][0].clone();
    assert_eq!(barrier["resetsAt"], epoch, "{barrier}");
    assert_eq!(barrier["observedAt"], at, "{barrier}");
    let (sent, arguments) = l.attempt("2026-11-21T19:31:05Z", epoch);
    assert!(
        !sent && arguments.is_none(),
        "started at 19:31:05 inside the epoch of the 19:30:05 crossing (reset 00:00)"
    );
}

#[test]
fn store_known_denial_after_unknown_barrier_holds() {
    known_after_unknown(false)
}

#[test]
fn store_known_paid_crossing_after_unknown_barrier_holds() {
    known_after_unknown(true)
}

// A live barrier (a denial at 14:00:05, reset 19:00) meets a delayed close
// observed at 13:59:00 with no reset. A fresh read at 14:01:05 in the same
// epoch does not start.
#[test]
fn store_delayed_unknown_close_keeps_the_live_barrier() {
    let l = Lab::new();
    l.event(
        START,
        complete(
            &l.turn,
            json!({"kind":"result","result":{"content":[],"isError":false}}),
        ),
    );
    // A second turn runs from the first epoch.
    let (id, hook) = l.ask(ASK);
    let t = l.event(ASK, l.answer(&hook, ASK, RESET));
    assert!(was_sent(&t, &id));
    let (at, epoch) = ("2026-11-21T14:00:05Z", NEXT);
    let (other, hook) = ask_at(&l, at);
    let t = l.event(at, deny_answer(&l, &hook, at, epoch, false));
    assert!(!was_sent(&t, &other));
    assert_eq!(l.disk()["crossing"]["windows"][0]["resetsAt"], epoch);
    // The first-epoch turn closes late with a reading from 13:59:00.
    let mut p = l.steps[32]["input"]["completion"].clone();
    let read = &mut p["result"]["_meta"][KEY];
    read["observedAt"] = json!("2026-11-21T13:59:00Z");
    read["windows"][0]["resetsAt"] = Value::Null;
    l.event("2026-11-21T14:00:30Z", complete(&id, p));
    let barrier = l.disk()["crossing"]["windows"][0].clone();
    assert_eq!(barrier["resetsAt"], epoch, "{barrier}");
    assert_eq!(barrier["observedAt"], at, "{barrier}");
    let (sent, arguments) = l.attempt("2026-11-21T14:01:05Z", epoch);
    assert!(
        !sent && arguments.is_none(),
        "started at 14:01:05 inside the epoch of the 14:00:05 crossing (reset 19:00)"
    );
}

fn threshold(l: &Lab, refusal: u64) {
    let writer = l.shell.writer.lock().unwrap();
    let mut stored = writer.store.take().unwrap();
    let state = Arc::make_mut(&mut stored.state);
    let login = state
        .objects
        .iter_mut()
        .find(|o| o["id"] == l.login)
        .unwrap();
    login["config"]["guard"]["windows"]["default"] = json!({"warnAt":60,"refuseAt":refusal});
    writer
        .store
        .write_state(&stored.state, &stored.output_times)
        .unwrap();
    writer.store.remember(stored);
}

fn differential(mut seed: u64) {
    let mut l = Lab::new();
    let mut model = Model::default();
    let mut active = Some(l.turn.clone());
    let first = chrono::DateTime::parse_from_rfc3339(ASK)
        .unwrap()
        .timestamp();
    let reset = chrono::DateTime::parse_from_rfc3339(RESET)
        .unwrap()
        .timestamp();
    let missing = json!({"kind":"result","result":{"content":[],"isError":false}});
    // Shuffle the fault and profile events, retain a same-epoch retry
    // after a failed denial and always exercise a delayed answer first.
    let mut events = [
        "resetless",
        "null",
        "stale",
        "threshold",
        "paid",
        "allow",
        "restart",
        "allow",
    ];
    for i in (1..events.len()).rev() {
        let j = random(&mut seed) as usize % (i + 1);
        events.swap(i, j);
    }
    let schedule = ["delayed", "failed", "retry", "restart"]
        .into_iter()
        .chain(events);
    for (n, kind) in schedule.enumerate() {
        let at = if n < 3 {
            first + n as i64 * 120
        } else {
            reset + (n as i64 - 3) * 3600
        };
        let current = if at < reset { reset } else { at + 3600 };
        let time = clock(at);
        let threshold_value = if kind == "threshold" || random(&mut seed).is_multiple_of(2) {
            70
        } else {
            90
        };
        let sample = Sample {
            at,
            reset: (kind != "resetless").then_some(current),
            used: match kind {
                "threshold" => 70 + random(&mut seed) % 20,
                "allow" => random(&mut seed) % 45,
                _ => random(&mut seed) % 100,
            },
            ordinary: match kind {
                "null" => None,
                "failed" => Some(false),
                _ => Some(true),
            },
            paid: kind == "paid",
            failed: kind == "failed",
            fresh: kind != "stale",
            superseded: kind == "delayed",
            threshold: threshold_value,
        };
        let expected = model.decide(&sample, &[]);
        if kind != "delayed"
            && let Some(id) = active.take()
        {
            l.event(&time, complete(&id, missing.clone()));
        }
        threshold(&l, threshold_value);
        if kind == "restart" || kind == "retry" {
            l = l.reopen();
        }
        let request = l.event(&time, l.call.clone());
        let id = &request.reply["invocation"];
        assert!(!was_sent(&request, id), "cached grant at {n} {sample:?}");
        if kind == "retry" {
            assert!(!expected && request.external_intents.is_empty());
            assert_eq!(
                request.reply["structuredContent"]["diagnostics"][0]["ruleId"],
                "IMP-013"
            );
            continue;
        }
        let hook = &request.reply["hook"];
        assert!(
            hook.is_string(),
            "expected online check at {n} {kind} {sample:?}"
        );
        let discover = expand(
            &l.steps[13]["input"]["completion"],
            &BTreeMap::new(),
            &l.shell.context.core_package,
        );
        let ask = l.event(&time, complete(hook, discover));
        let args = &ask.external_intents[0]["call"]["params"]["arguments"];
        assert_eq!(
            args["levers"]["windows"]["default"]["refuseAt"],
            threshold_value
        );
        if sample.superseded {
            let mut close = l.close(&time);
            let read = &mut close["completion"]["result"]["_meta"][KEY];
            read["usageAllowed"] = json!(true);
            read["windows"][0]["resetsAt"] = Value::Null;
            read["windows"][0]["usedPercent"] = json!(96);
            l.event(&time, close);
            active = None;
        }
        let mut answer = l.answer(
            hook,
            &clock(if sample.fresh { at } else { at - 60 }),
            &clock(current),
        );
        let read = &mut answer["completion"]["result"]["_meta"][KEY];
        read["usageAllowed"] = json!(sample.ordinary);
        read["windows"][0]["usedPercent"] = json!(sample.used);
        read["windows"][0]["resetsAt"] = json!(sample.reset.map(clock));
        if sample.paid {
            read["paidUsage"] = json!({"inUse":true,"possible":null,"resetsAt":null});
        }
        let ruling = if sample.failed {
            fault_event(&l.shell, &time, answer, 1)
        } else {
            l.event(&time, answer)
        };
        assert_eq!(
            was_sent(&ruling, id),
            expected,
            "step {n} {kind} {sample:?}"
        );
        assert_eq!(
            l.disk()["crossing"].is_object(),
            model.barrier.is_some(),
            "crossing at {n} {kind} {sample:?}"
        );
        if expected {
            active = Some(id.clone());
        }
    }
}

#[test]
fn guard_generated_history_matches_reference() {
    differential(0xd15c_a11e);
}
