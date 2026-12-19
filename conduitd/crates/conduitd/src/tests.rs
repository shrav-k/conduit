#[path = "assignment_tests.rs"]
pub(crate) mod assignment_tests;
#[path = "credential_tests.rs"]
mod credential_tests;
#[path = "fixtures.rs"]
mod fixtures;
#[path = "guard_tests.rs"]
mod guard_tests;
#[path = "held_copy_tests.rs"]
mod held_copy_tests;
#[path = "limits_tests.rs"]
mod limits_tests;
#[path = "package_store_tests.rs"]
pub(crate) mod package_store_tests;
#[path = "placement_tests.rs"]
mod placement_tests;
#[path = "secrets_tests.rs"]
mod secrets_tests;
#[path = "usage_tests.rs"]
mod usage_tests;
use super::*;
use conduit_controller::access::Identity;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

pub(crate) fn temporary() -> tempfile::TempDir {
    let temp = tempfile::tempdir().unwrap();
    fs::set_permissions(temp.path(), fs::Permissions::from_mode(0o700)).unwrap();
    temp
}

fn wait_panic_text(panic: Box<dyn std::any::Any + Send>) -> String {
    if let Some(text) = panic.downcast_ref::<String>() {
        text.clone()
    } else {
        panic.downcast_ref::<&str>().unwrap().to_string()
    }
}

#[test]
fn wait_names_what_it_waited_for() {
    let panic = std::panic::catch_unwind(|| {
        wait_support::until("a named condition", Duration::ZERO, Duration::ZERO, || {
            false
        });
    })
    .unwrap_err();
    assert!(wait_panic_text(panic).contains("waited 0 s for a named condition"));
}

#[test]
fn wait_kills_a_child_at_its_bound() {
    use std::io::Read;
    use std::os::{fd::OwnedFd, unix::net::UnixStream};

    // Give the sleeper its own output handles. A surviving writer must fail
    // this test even if the test runner never reports a capture leak.
    let (mut reader, writer) = UnixStream::pair().unwrap();
    reader.set_nonblocking(true).unwrap();
    let mut child = Command::new("sleep")
        .arg("3600")
        .stdin(Stdio::null())
        .stdout(OwnedFd::from(writer.try_clone().unwrap()))
        .stderr(OwnedFd::from(writer))
        .spawn()
        .unwrap();
    let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        wait_support::child("a sleeping test child", Duration::ZERO, &mut child);
    }))
    .unwrap_err();
    let text = wait_panic_text(panic);
    assert!(text.contains("waited 0 s for a sleeping test child"));
    assert!(text.contains("child exit state: Ok("), "{text}");
    assert!(child.try_wait().unwrap().is_some());
    assert_eq!(reader.read(&mut [0]).expect("child output still open"), 0);
}

#[test]
fn wait_passes_progress_slower_than_a_fixed_bound() {
    use std::sync::{Arc, atomic::AtomicBool};
    let ready = Arc::new(AtomicBool::new(false));
    let progress = ready.clone();
    let started = Instant::now();
    let worker = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(2));
        progress.store(true, Ordering::SeqCst);
    });
    let panic = std::panic::catch_unwind(|| {
        wait_support::until(
            "delayed thread progress",
            Duration::from_secs(1),
            Duration::from_millis(10),
            || ready.load(Ordering::SeqCst),
        );
    })
    .unwrap_err();
    assert!(wait_panic_text(panic).contains("waited 1 s for delayed thread progress"));
    wait_support::until(
        "delayed thread progress",
        wait_support::HANG,
        Duration::from_millis(10),
        || ready.load(Ordering::SeqCst),
    );
    assert!(started.elapsed() >= Duration::from_secs(2));
    assert!(started.elapsed() < Duration::from_secs(10));
    worker.join().unwrap();
    let started = Instant::now();
    let panic = std::panic::catch_unwind(|| {
        wait_support::until(
            "stub readiness",
            wait_support::HANG,
            Duration::from_millis(10),
            || panic!("stub exited before readiness"),
        );
    })
    .unwrap_err();
    assert_eq!(wait_panic_text(panic), "stub exited before readiness");
    assert!(started.elapsed() < Duration::from_secs(1));
}

#[tokio::test]
async fn wait_child_output_timeout_names_the_child_and_exit_state() {
    use std::os::{fd::OwnedFd, unix::net::UnixStream};

    for exited in [true, false] {
        // Holding a writer keeps output collection pending even after the child exits.
        let (reader, writer) = UnixStream::pair().unwrap();
        let output: OwnedFd = reader.into();
        let stdout: OwnedFd = writer.try_clone().unwrap().into();
        let mut child = tokio::process::Command::new("sh")
            .args(["-c", if exited { "exit 0" } else { "exec sleep 3600" }])
            .stdin(Stdio::null())
            .stdout(Stdio::from(stdout))
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let pid = child.id().unwrap() as libc::pid_t;
        child.stdout = Some(tokio::process::ChildStdout::from_std(output.into()).unwrap());
        if exited {
            assert!(
                wait_support::async_child("output fixture exit", wait_support::HANG, &mut child)
                    .await
                    .success()
            );
        }
        let panic = tokio::spawn(wait_support::child_output(
            "a child's captured reply",
            Duration::ZERO,
            child,
        ))
        .await
        .unwrap_err();
        let text = wait_panic_text(panic.into_panic());
        drop(writer);
        assert!(
            text.contains("waited 0 s for a child's captured reply"),
            "{text}"
        );
        assert!(text.contains("child exit state: Ok("), "{text}");
        // The child is already reaped when the helper returns its panic.
        let mut status = 0;
        assert_eq!(
            unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) },
            -1
        );
        assert_eq!(
            std::io::Error::last_os_error().raw_os_error(),
            Some(libc::ECHILD)
        );
    }
}

#[tokio::test]
async fn wait_child_output_collects_both_streams() {
    let child = tokio::process::Command::new("sh")
        .args(["-c", "printf captured-stdout; printf captured-stderr >&2"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let output =
        wait_support::child_output("captured test output", wait_support::HANG, child).await;
    assert!(output.status.success());
    assert_eq!(output.stdout, b"captured-stdout");
    assert_eq!(output.stderr, b"captured-stderr");
}

fn repository() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..")
}
fn context() -> Context {
    let mut context = boundary::context(&repository()).unwrap();
    context.own_launch_receiver = true;
    context
}

#[test]
fn default_grants_and_offered_operations_are_separate() {
    let c = context();
    let doc = |name: &str| {
        c.builtin
            .as_ref()
            .unwrap()
            .documents
            .iter()
            .find(|d| d["metadata"]["name"] == name)
            .unwrap()
    };
    let expected = [
        "register.v1",
        "inspect.v1",
        "list.v1",
        "set-up.v1",
        "retire.v1",
        "reconcile.v1",
        "sign-in.v1",
        "answer.v1",
    ]
    .map(|op| format!("{}#{op}", c.core_package));
    for template in ["root-pool", "root-fleet"] {
        assert_eq!(doc(template)["spec"]["operations"], json!(expected));
    }
    for offer in ["pool-management.v1", "fleet-management.v1"] {
        let operations = doc(offer)["spec"]["operations"].as_array().unwrap();
        assert_eq!(operations.len(), expected.len() + 2);
        assert!(expected.iter().all(|op| operations.contains(&json!(op))));
        for op in ["propose-creation.v1", "approve-creation.v1"] {
            assert!(operations.contains(&json!(format!("{}#{op}", c.core_package))));
        }
    }
    for name in ["root-management", "object-management.v1"] {
        let operations = doc(name)["spec"]["operations"].as_array().unwrap();
        assert!(operations.contains(&json!(format!("{}#purge.v1", c.core_package))));
    }
}

#[test]
fn every_controller_operation_is_executable_or_unfinished_with_its_order() {
    // MAN-012: the shell accounts for every operation implemented by the core's controller item.
    let context = context();
    let manifest = context.builtin.as_ref().unwrap().manifest.as_ref().unwrap();
    let prefix = format!("{}#", context.core_package);
    let controller: std::collections::BTreeSet<_> =
        manifest["implementations"]["controller"]["implements"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| entry.as_str().unwrap().strip_prefix(&prefix).unwrap())
            .collect();
    assert_eq!(
        controller.len(),
        manifest["implementations"]["controller"]["implements"]
            .as_array()
            .unwrap()
            .len()
    );
    let inventory = |executable: &[&str]| {
        let mut listed = BTreeMap::new();
        let mut faults = Vec::new();
        for (operation, list) in executable
            .iter()
            .map(|operation| (*operation, "EXECUTABLE_CONTROLLER_OPERATIONS"))
            .chain(
                server::UNFINISHED_CONTROLLER_OPERATIONS
                    .iter()
                    .map(|(operation, _)| (*operation, "UNFINISHED_CONTROLLER_OPERATIONS")),
            )
        {
            if let Some(previous) = listed.insert(operation, list) {
                faults.push(format!("{operation}: duplicate in {previous} and {list}"));
            }
            if !controller.contains(operation) {
                faults.push(format!(
                    "{operation}: stale in {list}; absent from core controller"
                ));
            }
        }
        for operation in &controller {
            if !listed.contains_key(operation) {
                faults.push(format!(
                "{operation}: missing from EXECUTABLE_CONTROLLER_OPERATIONS and UNFINISHED_CONTROLLER_OPERATIONS"
            ));
            }
        }
        for (operation, order) in server::UNFINISHED_CONTROLLER_OPERATIONS {
            let bytes = order.as_bytes();
            let work_order = order.strip_prefix("V-").is_some_and(|name| {
                let b = name.as_bytes();
                b.len() == 3 && b[..2].iter().all(u8::is_ascii_digit) && b[2].is_ascii_lowercase()
            });
            let numbered = (bytes.len() == 3 || bytes.len() == 4)
                && bytes[..3].iter().all(u8::is_ascii_digit)
                && (bytes.len() == 3 || bytes[3].is_ascii_lowercase());
            let decision = order.strip_prefix("DEC-").is_some_and(|digits| {
                digits.len() == 3 && digits.bytes().all(|byte| byte.is_ascii_digit())
            });
            if !numbered
                && !work_order
                && !decision
                && order != "none yet: ROADMAP.md S3, AUDIT.md A35"
            {
                faults.push(format!(
                    "{operation}: invalid order {order:?} in UNFINISHED_CONTROLLER_OPERATIONS"
                ));
            }
        }
        faults
    };
    let operations = server::EXECUTABLE_CONTROLLER_OPERATIONS;
    let faults = inventory(&operations);
    assert!(faults.is_empty(), "{}", faults.join("\n"));
    for missing in operations {
        let reduced: Vec<_> = operations
            .iter()
            .copied()
            .filter(|op| *op != missing)
            .collect();
        let faults = inventory(&reduced);
        assert_eq!(faults.len(), 1);
        assert!(faults[0].starts_with(&format!("{missing}: missing")));
    }
}

pub(crate) fn open(path: &Path) -> Shell {
    Shell::open(path, context(), Config::default()).unwrap()
}

#[test]
fn commit_measures_one_line_per_commit() {
    let temp = temporary();
    let shell = open(temp.path());
    let path = temp.path().join("commit-measures.jsonl");
    assert!(!path.exists());
    let read = || -> Vec<Value> {
        fs::read_to_string(&path)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    };
    let mode = || fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    let check_keys = |line: &Value, extra: Option<&str>| {
        let mut keys = vec![
            "at",
            "input",
            "stateBytes",
            "writtenBytes",
            "invocations",
            "writes",
            "stepMicros",
            "writeMicros",
            "commitMicros",
        ];
        keys.extend(extra);
        keys.sort();
        assert_eq!(
            line.as_object()
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            keys
        );
    };
    shell.submit(first_start_input(), &MissingExecutor).unwrap();
    assert_eq!(mode(), 0o600);
    let lines = read();
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0]["input"], "first-start");
    assert!(lines[0]["openMicros"].as_u64().is_some());
    assert!(lines[0].get("unwritten").is_none());
    let input = json!({"kind":"list-tools","identity":{"kind":"object","id":actor(&shell,"root")}});
    shell.submit(input.clone(), &MissingExecutor).unwrap();
    let lines = read();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[1]["input"], "list-tools");
    for (index, line) in lines.iter().enumerate() {
        check_keys(line, (index == 0).then_some("openMicros"));
        assert_eq!(line["writes"], if index == 1 { 0 } else { 1 });
        let at = line["at"].as_str().unwrap();
        DateTime::parse_from_rfc3339(at).unwrap();
        assert!(at.ends_with('Z'));
        assert!(
            line["stepMicros"].as_u64().unwrap() + line["writeMicros"].as_u64().unwrap()
                <= line["commitMicros"].as_u64().unwrap()
        );
    }
    assert_eq!(
        lines[1]["stateBytes"],
        crate::store_checks::stored_bytes(temp.path())
    );
    assert_eq!(
        lines[1]["invocations"],
        shell.state().unwrap().invocations.len()
    );
    let original = fs::read(&path).unwrap();
    shell.writer.lock().unwrap().store.clear_state_digest();
    *shell.writer.lock().unwrap().store.fault.borrow_mut() = Some(store::WriteFault::Write);
    assert!(shell.submit(input.clone(), &MissingExecutor).is_err());
    assert_eq!(fs::read(&path).unwrap(), original);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    shell.submit(input.clone(), &MissingExecutor).unwrap();
    assert_eq!(fs::read(&path).unwrap(), original);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    fs::rename(&path, temp.path().join("commit-measures.old")).unwrap();
    std::os::unix::fs::symlink(temp.path().join("missing-target"), &path).unwrap();
    shell.submit(input.clone(), &MissingExecutor).unwrap();
    assert!(!temp.path().join("missing-target").exists());
    fs::remove_file(&path).unwrap();
    shell.submit(input, &MissingExecutor).unwrap();
    assert!(path.exists());
    assert_eq!(mode(), 0o600);
    let lines = read();
    assert_eq!(lines.len(), 1);
    check_keys(&lines[0], Some("unwritten"));
    assert_eq!(lines[0]["unwritten"], 2);
    drop(shell);
    let _shell = open(temp.path());
    let lines = read();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[1]["input"], "recover");
    check_keys(&lines[1], Some("openMicros"));
}

#[test]
fn missing_local_directory_does_not_prove_remote_storage_empty() {
    let temp = temporary();
    let shell = open(temp.path());
    let writer = shell.writer.lock().unwrap();
    let mut state = State::default();
    let id = "00000000-0000-4000-8000-000000000099";
    store::private_directory(&writer.store.directory.join("objects")).unwrap();
    state
        .objects
        .push(json!({"kind":"Machine","first_start":true,"id":"local"}));
    state.objects.push(json!({"kind":"Resource","id":id}));
    for (placement, runtime, uncertain) in [
        ("local", Value::Null, false),
        ("remote", Value::Null, true),
        ("local", json!({"id":"provider"}), true),
    ] {
        state.objects[1]["machine"] = json!({"kind":"Machine","id":placement});
        state.objects[1]["runtime"] = runtime;
        state.resource_data.clear();
        writer.store.observe_resource_data(&mut state);
        assert_eq!(
            state.resource_data.get(id).copied(),
            uncertain.then_some(conduit_controller::ResourceData::Unknown),
            "{placement}"
        );
    }
}

#[test]
fn only_positive_cleanup_evidence_allows_deletion() {
    let temp = temporary();
    let shell = open(temp.path());
    let writer = shell.writer.lock().unwrap();
    let mut state = State::default();
    let id = "00000000-0000-4000-8000-000000000099";
    let home = writer.store.directory.join("objects").join(id);
    store::private_directory(home.parent().unwrap()).unwrap();
    store::private_directory(&home).unwrap();
    state.objects.push(json!({"id":id,"kind":"Resource"}));
    writer.store.observe_resource_data(&mut state);
    assert_eq!(
        state.resource_data[id],
        conduit_controller::ResourceData::Retained
    );
    state.objects.clear();
    writer.store.clean_state_directories(&state).unwrap();
    assert!(home.exists());
    state.invocations.push(json!({"removed_temporary_home":id}));
    writer.store.clean_state_directories(&state).unwrap();
    assert!(!home.exists());
}

#[test]
fn private_state_directory_is_empty_distinct_and_stable_after_restart() {
    // INST-009: object IDs, rather than names or run IDs, select the directory.
    let temp = temporary();
    let shell = open(temp.path());
    shell
        .submit(
            json!({"kind":"first-start","machine":local_machine(BTreeMap::new()).unwrap()}),
            &MissingExecutor,
        )
        .unwrap();
    let ids: Vec<String> = shell
        .state()
        .unwrap()
        .objects
        .iter()
        .filter(|o| o.get("spec").is_none())
        .take(2)
        .map(|o| o["id"].as_str().unwrap().into())
        .collect();
    let path = shell.state_directory(&ids[0]).unwrap();
    assert_eq!(path.file_name().unwrap(), ids[0].as_str());
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o700
    );
    assert_eq!(fs::read_dir(&path).unwrap().count(), 0);
    let other = shell.state_directory(&ids[1]).unwrap();
    assert_ne!(path, other);
    fs::write(path.join("sentinel"), "synthetic state").unwrap();
    assert_eq!(shell.state_directory(&ids[0]).unwrap(), path);
    assert_eq!(fs::read_dir(&other).unwrap().count(), 0);
    assert!(shell.state_directory("../escape").is_err());
    drop(shell);
    let shell = open(temp.path());
    assert_eq!(shell.state_directory(&ids[0]).unwrap(), path);
    assert_eq!(
        fs::read_to_string(path.join("sentinel")).unwrap(),
        "synthetic state"
    );
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(shell.state_directory(&ids[0]).is_err());
}
fn case() -> Value {
    boundary::value(&fixtures::cases().join("conventions/s1/whole/case.yaml")).unwrap()
}

fn expand(v: &Value, symbols: &BTreeMap<String, Value>, core: &str) -> Value {
    match v {
        Value::String(s) if s.starts_with('$') => symbols.get(&s[1..]).unwrap_or(v).clone(),
        Value::String(s) if s.starts_with("@core#") => json!(format!("{core}#{}", &s[6..])),
        Value::Array(a) => json!(
            a.iter()
                .map(|v| expand(v, symbols, core))
                .collect::<Vec<_>>()
        ),
        Value::Object(m) => Value::Object(
            m.iter()
                .map(|(k, v)| (k.clone(), expand(v, symbols, core)))
                .collect(),
        ),
        _ => v.clone(),
    }
}
fn fixture_input(raw: &Value, shell: &Shell, symbols: &BTreeMap<String, Value>) -> Value {
    let mut input = expand(raw, symbols, &shell.context.core_package);
    input.as_object_mut().unwrap().remove("evidence");
    if input["kind"] == "first-start" {
        input.as_object_mut().unwrap().remove("trustDomain");
    }
    if input["kind"] == "resolve-project" || input["kind"] == "register-project" {
        input.as_object_mut().unwrap().remove("file");
        input.as_object_mut().unwrap().remove("reverse");
        let mut snapshots = fixtures::snapshots(&repository()).unwrap();
        for s in &mut snapshots {
            s.project.directory = None;
        }
        input["snapshots"] = json!(snapshots);
        input["builtin"] = json!(shell.context.builtin);
        let spec = conduit_loader::Specification::read(&repository().join("spec")).unwrap();
        let mut project =
            boundary::project(&repository().join("conformance/fixtures/s1/project"), &spec)
                .unwrap();
        project.directory = None;
        input["project"] = json!(project);
    }
    input
}

fn project_assert(actual: &Value, expected: &Value) {
    match expected {
        Value::Object(map) if !map.is_empty() => {
            for (k, v) in map {
                project_assert(
                    actual
                        .get(k)
                        .unwrap_or_else(|| panic!("missing {k} in {actual}")),
                    v,
                );
            }
        }
        Value::Array(a) => {
            let b = actual.as_array().unwrap();
            assert_eq!(a.len(), b.len(), "array lengths");
            for (b, a) in b.iter().zip(a) {
                project_assert(b, a);
            }
        }
        _ => assert_eq!(actual, expected),
    }
}

fn projection_matches(actual: &Value, expected: &Value) -> bool {
    match expected {
        Value::Object(map) if !map.is_empty() => map
            .iter()
            .all(|(k, v)| actual.get(k).is_some_and(|a| projection_matches(a, v))),
        Value::Array(values) => actual.as_array().is_some_and(|a| {
            a.len() == values.len() && a.iter().zip(values).all(|(a, e)| projection_matches(a, e))
        }),
        _ => actual == expected,
    }
}

struct Scripted {
    replies: Mutex<VecDeque<Value>>,
    directory: PathBuf,
    dispatched: AtomicUsize,
}
impl Scripted {
    fn answer(&self, intent: &Value) -> Result<Execution> {
        // Every executor sees the already-fsynced invocation and dispatch record.
        let stored = crate::store_checks::committed(&self.directory);
        assert!(
            stored
                .state
                .invocations
                .iter()
                .any(|v| v["id"] == intent["invocation"] && v["state"] == "in-progress")
        );
        self.dispatched.fetch_add(1, Ordering::SeqCst);
        let next = self
            .replies
            .lock()
            .unwrap()
            .pop_front()
            .expect("script exhausted");
        Ok(if next["kind"] == "complete" {
            Execution::Complete(next["completion"].clone())
        } else {
            let mut report = next["report"].clone();
            if report["kind"] == "start-instance" {
                assert_eq!(intent["inputs"]["object"], report["object"]);
                assert_eq!(intent["inputs"]["machine"], report["machine"]);
                report["instance"] = intent["inputs"]["instance"].clone();
            }
            Execution::SetupReport(report)
        })
    }
}
impl Executor for Scripted {
    fn dispatch(&self, intent: &Value) -> Result<Execution> {
        self.answer(intent)
    }
    fn refresh_tools_and_call(&self, intent: &Value) -> Result<Execution> {
        self.answer(intent)
    }
    fn builtin_runner(&self, intent: &Value, identity: Option<&RunIdentity>) -> Result<Execution> {
        assert_eq!(
            identity.is_some(),
            intent["operation"]
                .as_str()
                .unwrap()
                .ends_with("#start-instance.v1")
        );
        self.answer(intent)
    }
    fn provider_call(&self, intent: &Value, _: Option<&RunIdentity>) -> Result<Execution> {
        self.answer(intent)
    }
}

// Observe the transition in place, before publication moves its State into the store.
// The writer lock is held here, so observers must not call back into the shell.
pub(super) type Trace = Box<dyn FnMut(&Transition) + Send>;

// DL2: exports and inspection replies can contain records too. Walk only
// observer copies, leaving the caller's reply and publication evidence intact.
fn redact_source_records(value: &mut Value) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(redact_source_records),
        Value::Object(fields) => {
            if fields.get("type").and_then(Value::as_str) == Some("provider-call")
                && let Some(data) = fields.get_mut("data").and_then(Value::as_object_mut)
                && data.contains_key("sourceRequest")
            {
                data.remove("inputs");
                data.remove("outputs");
            }
            fields.values_mut().for_each(redact_source_records);
        }
        _ => {}
    }
}

fn redact_observer_outputs(
    records: &mut [Value],
    reply: &mut Value,
    request_replies: &mut [conduit_controller::RequestReply],
) {
    records.iter_mut().for_each(redact_source_records);
    redact_source_records(reply);
    for request in request_replies {
        redact_source_records(&mut request.reply);
    }
}

impl Shell {
    fn observe<T: Send + 'static>(
        &self,
        initial: T,
        mut record: impl FnMut(&mut T, &Transition) + Send + 'static,
    ) -> Arc<Mutex<T>> {
        let result = Arc::new(Mutex::new(initial));
        let output = result.clone();
        *self.trace.lock().unwrap() = Some(Box::new(move |t| {
            record(&mut output.lock().unwrap(), t);
        }));
        result
    }

    fn trace_all(&self) -> Arc<Mutex<Vec<Transition>>> {
        self.observe(Vec::new(), |trace, t| {
            let mut entry = t.clone();
            redact_observer_outputs(
                &mut entry.records,
                &mut entry.reply,
                &mut entry.request_replies,
            );
            // A later transition can still carry an inspection in retained
            // outputs, including those of a previous attempt.
            entry
                .state
                .records
                .iter_mut()
                .chain(&mut entry.state.invocations)
                .for_each(redact_source_records);
            trace.push(entry);
        })
    }

    fn trace_last<T: Send + 'static>(
        &self,
        project: impl Fn(&Transition) -> T + Send + 'static,
        run: impl FnOnce(),
    ) -> T {
        let last = self.observe(None, move |last, t| *last = Some(project(t)));
        run();
        *self.trace.lock().unwrap() = None;
        last.lock()
            .unwrap()
            .take()
            .expect("step committed no transition")
    }
}

// A step may drive several commits. Resolve pointers against its last transition
// only, and keep no history between steps. Most steps capture just a reply.
fn capture_step(
    shell: &Shell,
    step: &Value,
    symbols: &mut BTreeMap<String, Value>,
    run: impl FnOnce(),
) {
    let Some(pointers) = step["capture"].as_object() else {
        return run();
    };
    let pointers = pointers.clone();
    let captures = shell.trace_last(move |t| capture_values(t, &pointers), run);
    for (name, value) in captures {
        symbols.insert(name, value.expect("missing capture in final transition"));
    }
}

fn capture_values(
    t: &Transition,
    pointers: &serde_json::Map<String, Value>,
) -> Vec<(String, Option<Value>)> {
    let mut full = None;
    pointers
        .iter()
        .map(|(name, pointer)| {
            let path = pointer.as_str().unwrap();
            let value = if let Some(pointer) = path.strip_prefix("/reply")
                && (pointer.is_empty() || pointer.starts_with('/'))
            {
                capture_reply(&t.reply, pointer)
            } else {
                full.get_or_insert_with(|| capture_value(t))
                    .pointer(path)
                    .cloned()
            };
            (name.clone(), value)
        })
        .collect()
}

fn capture_reply(reply: &Value, pointer: &str) -> Option<Value> {
    // A pointer into a record's data needs the enclosing type and sourceRequest
    // until after redaction. Otherwise copy just the selected value.
    let root = pointer
        .split_once("/data/")
        .map(|(parent, _)| parent)
        .or_else(|| pointer.strip_suffix("/data"))
        .unwrap_or(pointer);
    let mut selected = reply.pointer(root)?.clone();
    redact_source_records(&mut selected);
    selected
        .pointer_mut(&pointer[root.len()..])
        .map(Value::take)
}

/// Establish S1 through setup using the same fixture evidence, then use OS evidence.
fn established(path: &Path) -> Shell {
    establish(open(path))
}
fn establish(shell: Shell) -> Shell {
    establish_steps(shell, 11)
}
fn establish_steps(shell: Shell, count: usize) -> Shell {
    let case = case();
    let steps = case["steps"].as_array().unwrap();
    let mut symbols = BTreeMap::new();
    for step in &steps[..count] {
        let input = fixture_input(&step["input"], &shell, &symbols);
        if let Some(evidence) = step["input"].get("evidence") {
            shell.evidence.lock().unwrap().push_back(evidence.clone());
        }
        // This fixture helper deliberately supplies the next report itself, as the vector
        // does. The full-loop test below sends every intent through its scripted executor.
        capture_step(&shell, step, &mut symbols, || {
            drop(shell.commit(input).unwrap());
        });
    }
    shell.evidence.lock().unwrap().clear();
    shell
}
// LIF-040 / ACC-053: expose the same opaque tombstone captures as the portable runner.
fn capture_value(transition: &conduit_controller::Transition) -> Value {
    let mut value = serde_json::to_value(transition).unwrap();
    redact_source_records(&mut value["records"]);
    redact_source_records(&mut value["state"]["records"]);
    if let Some(invocations) = value["state"].get_mut("invocations") {
        redact_source_records(invocations);
    }
    redact_source_records(&mut value["reply"]);
    redact_source_records(&mut value["request_replies"]);
    value["tombstones"] = json!(transition.state.tombstones.values().collect::<Vec<_>>());
    value
}
fn actor(shell: &Shell, name: &str) -> String {
    shell
        .state()
        .unwrap()
        .objects
        .iter()
        .find(|v| v["name"] == name && v.get("spec").is_none())
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .into()
}
fn invoke(shell: &Shell, name: &str, tool: &str, key: Option<&str>) -> Value {
    json!({"kind":"invoke","request":{"identity":{"kind":"object","id":actor(shell,name)},"tool":tool,"arguments":{"path":"hello.txt","content":"test write"}},"key":key})
}

#[test]
fn s1_whole_through_store_loop_and_scripted_executor() {
    let temp = temporary();
    let shell = open(temp.path());
    // Check every transition of each call, including the scripted completions.
    let transitions = shell.trace_all();
    let case = case();
    let steps = case["steps"].as_array().unwrap();
    let replies = steps
        .iter()
        .filter(|s| {
            matches!(
                s["input"]["kind"].as_str(),
                Some("complete" | "setup-report")
            )
        })
        .map(|s| s["input"].clone())
        .collect();
    let executor = Scripted {
        replies: Mutex::new(replies),
        directory: temp.path().into(),
        dispatched: AtomicUsize::new(0),
    };
    *shell.evidence.lock().unwrap() = steps
        .iter()
        .filter_map(|s| s["input"].get("evidence").cloned())
        .collect();
    let mut symbols = BTreeMap::new();
    let mut expected_records = Vec::new();
    let mut index = 0;
    while index < steps.len() {
        let input = fixture_input(&steps[index]["input"], &shell, &symbols);
        let ticket = shell
            .begin(input, &executor)
            .unwrap_or_else(|e| panic!("S1 step {index}: {e}"));
        assert!(
            ticket.try_reply().unwrap().is_some(),
            "pending must not escape the full loop"
        );
        let trace = std::mem::take(&mut *transitions.lock().unwrap());
        assert!(!trace.is_empty());
        for transition in trace {
            let step = &steps[index];
            if let Some(captures) = step["capture"].as_object() {
                for (name, value) in capture_values(&transition, captures) {
                    symbols.insert(name, value.unwrap());
                }
            }
            let expected = expand(&step["expect"], &symbols, &shell.context.core_package);
            if let Some(count) = expected.get("object_count") {
                assert_eq!(
                    json!(transition.state.objects.len()),
                    *count,
                    "S1 step {}",
                    index + 1
                );
            }
            if let Some(facts) = expected["object_facts"].as_array() {
                for fact in facts {
                    let object = transition
                        .state
                        .objects
                        .iter()
                        .find(|object| object["id"] == fact["id"])
                        .unwrap_or_else(|| {
                            panic!("S1 step {} missing object {}", index + 1, fact["id"])
                        });
                    project_assert(object, fact);
                    if fact["name"] == "agent-a" {
                        assert!(
                            object.get("machine").is_none(),
                            "the reader has machine: none"
                        );
                    }
                }
            }
            if let Some(records) = expected.get("records") {
                project_assert(&json!(transition.records), records);
            }
            if let Some(facts) = expected["record_facts"].as_array() {
                let mut cursor = 0;
                for fact in facts {
                    let found = transition.records[cursor..]
                        .iter()
                        .position(|r| projection_matches(r, fact))
                        .expect("missing ordered S1 record fact");
                    cursor += found + 1;
                }
            }
            if let Some(reply) = expected.get("reply") {
                project_assert(&transition.reply, reply);
            }
            expected_records.extend(transition.records);
            index += 1;
        }
    }
    assert!(executor.replies.lock().unwrap().is_empty());
    assert!(executor.dispatched.load(Ordering::SeqCst) > 10);
    let exported = shell
        .submit(json!({"kind":"export-records"}), &MissingExecutor)
        .unwrap();
    assert_eq!(exported["records"], json!(expected_records));
    assert!(
        shell
            .state()
            .unwrap()
            .invocations
            .iter()
            .all(|v| v["state"] != "in-progress")
    );
}

pub(crate) fn scripted_discovery(intent: &Value) -> Option<Execution> {
    (intent["call"]["method"] == "server/discover").then(|| {
        Execution::Complete(json!({"kind":"result","result":{"capabilities":{
            "extensions":intent["call"]["params"]["_meta"]
                ["io.modelcontextprotocol/clientCapabilities"]["extensions"]
        }}}))
    })
}

struct Deferred;
impl Executor for Deferred {
    fn dispatch(&self, intent: &Value) -> Result<Execution> {
        Ok(scripted_discovery(intent).unwrap_or(Execution::Deferred))
    }
}

#[test]
fn pending_waiters_concurrent_repeats_and_stale_completions() {
    let temp = temporary();
    let shell = Arc::new(established(temp.path()));
    let input = invoke(&shell, "agent-b", "project.file.write.v1", Some("same-key"));
    let first = shell.begin(input.clone(), &Deferred).unwrap();
    assert!(first.try_reply().unwrap().is_none());
    let mut threads = vec![];
    for _ in 0..8 {
        let shell = shell.clone();
        let input = input.clone();
        threads.push(std::thread::spawn(move || {
            shell.begin(input, &Deferred).unwrap()
        }));
    }
    let tickets: Vec<_> = threads.into_iter().map(|t| t.join().unwrap()).collect();
    assert!(
        tickets
            .iter()
            .all(|t| t.try_reply().unwrap().unwrap()["_meta"]
                [format!("{}reason", shell.context.meta_prefix)]
                == "conflict")
    );
    let id = first.invocation().unwrap().to_string();
    assert_eq!(
        shell
            .state()
            .unwrap()
            .records
            .iter()
            .filter(|r| r["type"] == "invocation-dispatched" && r["data"]["invocation"] == id)
            .count(),
        1
    );
    let waiter = std::thread::spawn(move || first.wait().unwrap());
    shell
        .complete(
            &id,
            1,
            json!({"kind":"result","result":{"content":[{"type":"text","text":"written"}]}}),
            &MissingExecutor,
        )
        .unwrap();
    let reply = waiter.join().unwrap();
    assert_eq!(reply["isError"], false);
    shell
        .complete(&id, 1, json!({"kind":"missing"}), &MissingExecutor)
        .unwrap();
    assert_eq!(
        shell
            .state()
            .unwrap()
            .invocations
            .iter()
            .find(|v| v["id"] == id)
            .unwrap()["state"],
        "succeeded"
    );
}

#[test]
fn missing_executor_is_reported_to_core() {
    let temp = temporary();
    let shell = established(temp.path());
    let reply = shell
        .submit(
            invoke(&shell, "agent-b", "project.file.write.v1", None),
            &MissingExecutor,
        )
        .unwrap();
    assert_eq!(
        reply["_meta"][format!("{}outcome", shell.context.meta_prefix)],
        "unknown"
    );
    let run = json!({"kind":"builtin-runner","operation":format!("{}#inspect-instance.v1",shell.context.core_package)});
    assert!(
        matches!(missing(&run,&shell.context).unwrap(),Execution::SetupReport(v) if v["state"] == "unknown")
    );
    assert!(missing(&json!({"kind":"unknown-intent"}), &shell.context).is_err());
}

fn retained_output_count(shell: &Shell) -> usize {
    shell
        .state()
        .unwrap()
        .invocations
        .iter()
        .filter(|v| retained_results(v).next().is_some())
        .count()
}

fn state_write_calls(shell: &Shell) -> usize {
    shell.writer.lock().unwrap().store.state_write_calls.get()
}

fn last_commit_measures(path: &Path) -> Value {
    let lines = fs::read_to_string(path.join("commit-measures.jsonl")).unwrap();
    serde_json::from_str(lines.lines().last().unwrap()).unwrap()
}

fn complete_two_retained_calls(shell: &Shell, path: &Path) -> usize {
    let executor = Scripted {
        replies: Mutex::new(VecDeque::from([
            json!({"kind":"complete","completion":{"kind":"result","result":{"content":[{"type":"text","text":"a".repeat(1000)}]}}}),
            json!({"kind":"complete","completion":{"kind":"result","result":{"content":[{"type":"text","text":"b".repeat(1000)}]}}}),
        ])),
        directory: path.into(),
        dispatched: AtomicUsize::new(0),
    };
    for key in ["older", "newer"] {
        let reply = shell
            .submit(
                invoke(shell, "agent-b", "project.file.write.v1", Some(key)),
                &executor,
            )
            .unwrap();
        assert_eq!(reply["isError"], false);
        assert_eq!(
            reply["_meta"][format!("{}outcome", shell.context.meta_prefix)],
            "succeeded"
        );
    }
    assert_eq!(executor.dispatched.load(Ordering::SeqCst), 2);
    let count = retained_output_count(shell);
    println!("retained outputs: {count}");
    assert!(count >= 2);
    count
}

#[test]
fn a_commit_that_expires_many_outputs_writes_the_state_once() {
    let temp = temporary();
    let mut shell = established(temp.path());
    complete_two_retained_calls(&shell, temp.path());
    shell.config.max_output_age = Duration::ZERO;
    let before = state_write_calls(&shell);
    shell
        .submit(
            json!({"kind":"list-tools","identity":{"kind":"object","id":actor(&shell,"root")}}),
            &MissingExecutor,
        )
        .unwrap();
    assert_eq!(retained_output_count(&shell), 0);
    assert_eq!(state_write_calls(&shell) - before, 1);
    let measures = last_commit_measures(temp.path());
    assert_eq!(measures["writes"], 1);
    assert_eq!(
        measures["stateBytes"],
        crate::store_checks::stored_bytes(temp.path())
    );
    assert_memory_equals_disk(&shell);
}

#[test]
fn a_commit_that_changes_nothing_leaves_the_state_file_untouched() {
    let temp = temporary();
    let shell = established(temp.path());
    let input = json!({"kind":"list-tools","identity":{"kind":"object","id":actor(&shell,"root")}});
    let reply = shell.submit(input.clone(), &MissingExecutor).unwrap();
    let mark = crate::store_checks::mark(temp.path());
    let before = state_write_calls(&shell);
    assert_eq!(shell.submit(input, &MissingExecutor).unwrap(), reply);
    assert!(crate::store_checks::unchanged(temp.path(), &mark));
    assert_eq!(state_write_calls(&shell), before);
    let measures = last_commit_measures(temp.path());
    assert_eq!(measures["writes"], 0);
    assert_eq!(
        shell.writer.lock().unwrap().store.committed_bytes(),
        measures["stateBytes"].as_u64()
    );
    assert_eq!(
        measures["stateBytes"],
        crate::store_checks::stored_bytes(temp.path())
    );
    shell
        .begin(
            invoke(&shell, "agent-b", "project.file.write.v1", None),
            &Deferred,
        )
        .unwrap();
    assert!(state_write_calls(&shell) > before);
    assert!(crate::store_checks::changed(temp.path(), &mark));
    assert_memory_equals_disk(&shell);
}

#[test]
fn a_failed_expiry_write_keeps_every_output_for_the_next_commit() {
    let temp = temporary();
    let mut shell = established(temp.path());
    let outputs = complete_two_retained_calls(&shell, temp.path());
    shell.config.max_output_age = Duration::ZERO;
    let input = json!({"kind":"list-tools","identity":{"kind":"object","id":actor(&shell,"root")}});
    *shell.writer.lock().unwrap().store.fault.borrow_mut() = Some(store::WriteFault::Write);
    let error = match shell.commit(input.clone()) {
        Err(error) => error,
        Ok(_) => panic!("fault did not fail the expiry commit"),
    };
    assert!(error.contains("injected state write failure"));
    assert_memory_equals_disk(&shell);
    assert_eq!(retained_output_count(&shell), outputs);
    let before = state_write_calls(&shell);
    shell.submit(input, &MissingExecutor).unwrap();
    assert_eq!(retained_output_count(&shell), 0);
    assert_eq!(state_write_calls(&shell) - before, 1);
    assert_eq!(last_commit_measures(temp.path())["writes"], 1);
    assert_memory_equals_disk(&shell);
}

#[test]
fn a_directory_sync_failure_leaves_due_expiries_in_the_renamed_state() {
    let temp = temporary();
    let mut shell = established(temp.path());
    complete_two_retained_calls(&shell, temp.path());
    shell.config.max_output_age = Duration::ZERO;
    let input = json!({"kind":"list-tools","identity":{"kind":"object","id":actor(&shell,"root")}});
    let before = state_write_calls(&shell);
    *shell.writer.lock().unwrap().store.fault.borrow_mut() = Some(store::WriteFault::DirectorySync);
    let error = match shell.commit(input) {
        Err(error) => error,
        Ok(_) => panic!("directory sync fault did not fail the expiry commit"),
    };
    assert!(error.contains("injected state write failure: DirectorySync"));
    assert_eq!(state_write_calls(&shell) - before, 1);
    // The next read reloads the renamed file, even though its directory sync failed.
    assert_memory_equals_disk(&shell);
    assert_eq!(retained_output_count(&shell), 0);
}

#[test]
fn retention_cap_oldest_first_and_age_survive_restart() {
    let temp = temporary();
    let mut shell = established(temp.path());
    let executor = Scripted {
        replies: Mutex::new(VecDeque::from([
            json!({"kind":"complete","completion":{"kind":"result","result":{"content":[{"type":"text","text":"a".repeat(1000)}]}}}),
            json!({"kind":"complete","completion":{"kind":"result","result":{"content":[{"type":"text","text":"b".repeat(1000)}]}}}),
        ])),
        directory: temp.path().into(),
        dispatched: AtomicUsize::new(0),
    };
    let first = shell
        .submit(
            invoke(&shell, "agent-b", "project.file.write.v1", Some("older")),
            &executor,
        )
        .unwrap();
    let id = first["_meta"][format!("{}invocation", shell.context.meta_prefix)]
        .as_str()
        .unwrap()
        .to_string();
    let original = shell.state().unwrap();
    let retained_size = serde_json::to_vec(
        &original.invocations.iter().find(|v| v["id"] == id).unwrap()["retained"],
    )
    .unwrap()
    .len();
    shell.config.max_output_bytes = retained_size + 128;
    let measures_path = temp.path().join("commit-measures.jsonl");
    let read_measures = || -> Vec<Value> {
        fs::read_to_string(&measures_path)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    };
    let count_outputs = || {
        shell
            .state()
            .unwrap()
            .invocations
            .iter()
            .filter(|v| retained_results(v).next().is_some())
            .count()
    };
    let before_measures = read_measures();
    let before_outputs = count_outputs();
    let committed = shell
        .commit_input(
            invoke(&shell, "agent-b", "project.file.write.v1", Some("newer")),
            true,
        )
        .unwrap();
    let after_invoke_outputs = count_outputs();
    shell
        .drive_committed(
            committed.intents,
            committed.notifications,
            committed.guard_asks,
            committed.fault_endings.is_some(),
            &executor,
        )
        .unwrap();
    committed.ticket.wait().unwrap();
    let after_measures = read_measures();
    let after_outputs = count_outputs();
    assert!(
        before_measures
            .iter()
            .all(|line| line["writes"].as_u64().unwrap() <= 1)
    );
    assert_eq!(after_measures.len(), before_measures.len() + 2);
    let appended = &after_measures[before_measures.len()..];
    assert_eq!(appended[0]["input"], "invoke");
    assert_eq!(appended[1]["input"], "complete");
    let invoke_writes = appended[0]["writes"].as_u64().unwrap();
    let complete_writes = appended[1]["writes"].as_u64().unwrap();
    assert_eq!(complete_writes, 2);
    assert_eq!(
        invoke_writes,
        1 + u64::from(after_invoke_outputs < before_outputs)
    );
    println!(
        "retention measures: writes {invoke_writes}, {complete_writes}; outputs before {before_outputs}, after {after_outputs}"
    );
    let state = shell.state().unwrap();
    assert_eq!(state.invocations.len(), original.invocations.len() + 1);
    assert!(
        state
            .invocations
            .iter()
            .find(|v| v["id"] == id)
            .unwrap()
            .get("retained")
            .is_none()
    );
    assert!(state.invocations.last().unwrap().get("retained").is_some());
    let reply = shell
        .submit(
            invoke(&shell, "agent-b", "project.file.write.v1", Some("older")),
            &MissingExecutor,
        )
        .unwrap();
    assert_eq!(
        reply["_meta"][format!("{}reason", shell.context.meta_prefix)],
        "conflict"
    );
    let record_count = shell.state().unwrap().records.len();
    drop(shell);
    let config = Config {
        max_output_age: Duration::ZERO,
        ..Config::default()
    };
    let shell = Shell::open(temp.path(), context(), config).unwrap();
    assert!(
        shell
            .state()
            .unwrap()
            .invocations
            .iter()
            .all(|v| v.get("retained").is_none())
    );
    assert_eq!(shell.state().unwrap().records.len(), record_count);
}

// Test-only observed implementation, like the conformance runner's aware fixtures.
// Requests, completions and expiry under test still go through the shell/core loop.
pub(crate) fn filtered_shell(path: &Path) -> Shell {
    let shell = established(path);
    let writer = shell.writer.lock().unwrap();
    // DL2: adapt the fixture's state access to the shared committed snapshot.
    let mut stored = writer.store.take().unwrap();
    let mut filtered_paths = 0;
    for object in &mut Arc::make_mut(&mut stored.state).objects {
        if object["kind"] == "Conduit" && object["nested"]["name"] == "project" {
            object["requirements"]["deadline"] = filter();
            filtered_paths += 1;
        }
        if let Some(implementations) = object
            .get_mut("resolved_implementations")
            .and_then(Value::as_object_mut)
        {
            for implementation in implementations.values_mut() {
                if implementation["item"]["plain"] == true {
                    implementation["item"]["plain"] = json!(false);
                }
            }
        }
        for pointer in ["/schema_environment/scopes", "/held/environment/scopes"] {
            if let Some(scopes) = object.pointer_mut(pointer).and_then(Value::as_object_mut) {
                for scope in scopes.values_mut() {
                    if let Some(contract) = scope["contracts"].get_mut("file.read.v1") {
                        contract["spec"]["outputSchema"] = json!({"type":"object"});
                    }
                }
            }
        }
    }
    assert_eq!(filtered_paths, 2);
    let ids: Vec<_> = stored
        .state
        .invocations
        .iter()
        .map(|v| v["id"].clone())
        .collect();
    // Clear the fixture's setup outputs through the core, before testing retention.
    for id in ids {
        let mut transition = shell
            .transition(
                Arc::unwrap_or_clone(std::mem::take(&mut stored.state)),
                &writer.store,
                json!({"kind":"expire-outputs","invocation":id}),
            )
            .unwrap();
        shell
            .persist(&writer, &mut stored, &mut transition)
            .unwrap();
        stored.state = Arc::new(transition.state);
    }
    writer.store.remember(stored);
    drop(writer);
    shell
}
fn filter() -> Value {
    json!({"requirement":"example.org/requirements#deadline.v1","arguments":{"until":"2026-11-09T00:00:00Z"}})
}
pub(crate) fn filtered_read(shell: &Shell, key: &str) -> Value {
    let mut request = invoke(shell, "agent-b", "project.file.read.v1", Some(key));
    request["request"]["arguments"] = json!({"path":"hello.txt"});
    request
}
fn filter_refusal(shell: &Shell) -> Value {
    json!({"kind":"result","result":{"content":[],"isError":true,"_meta":{
        format!("{}reason",shell.context.meta_prefix):"refused",
        format!("{}restriction",shell.context.meta_prefix):filter()
    }}})
}
fn complete_read(shell: &Shell, ticket: &Ticket, attempt: u64, text: &str) {
    shell
        .complete(
            ticket.invocation().unwrap(),
            attempt,
            json!({"kind":"result","result":{
                "content":[],"isError":false,"structuredContent":{"text":text},
                "_meta":{format!("{}outcome",shell.context.meta_prefix):"succeeded"}
            }}),
            &MissingExecutor,
        )
        .unwrap();
    assert_eq!(
        ticket.try_reply().unwrap().unwrap()["structuredContent"]["text"],
        text
    );
}
fn assert_filter_reply(shell: &Shell, ticket: &Ticket, completion: &Ticket) {
    let actual = ticket
        .try_reply()
        .unwrap()
        .expect("filtered caller must be released");
    assert_eq!(actual, completion.try_reply().unwrap().unwrap());
    assert_eq!(actual["isError"], true);
    assert_eq!(
        actual["_meta"][format!("{}reason", shell.context.meta_prefix)],
        "refused"
    );
    assert_eq!(
        actual["_meta"][format!("{}restriction", shell.context.meta_prefix)],
        filter()
    );
    assert!(
        actual["_meta"]
            .get(format!("{}outcome", shell.context.meta_prefix))
            .is_none()
    );
    assert_eq!(
        actual["structuredContent"]["diagnostics"][0]["ruleId"],
        "IFC-026"
    );
    assert_eq!(
        actual["structuredContent"]["diagnostics"][0]["properties"]["refusal"]["tier"],
        1
    );
}

#[test]
fn first_filter_rejection_delivers_core_reply_to_ticket() {
    let temp = temporary();
    let shell = filtered_shell(temp.path());
    let ticket = shell
        .begin(filtered_read(&shell, "first"), &Deferred)
        .unwrap();
    let id = ticket.invocation().unwrap();
    assert_eq!(
        shell
            .state()
            .unwrap()
            .invocations
            .iter()
            .find(|v| v["id"] == id)
            .unwrap()["filters"],
        json!([filter()])
    );
    let completed = shell
        .complete(id, 1, filter_refusal(&shell), &MissingExecutor)
        .unwrap();
    assert_filter_reply(&shell, &ticket, &completed);
    assert!(
        !shell
            .state()
            .unwrap()
            .invocations
            .iter()
            .any(|v| v["id"] == id)
    );
}

#[test]
fn rejected_repeat_delivers_refusal_instead_of_previous_success() {
    let temp = temporary();
    let shell = filtered_shell(temp.path());
    let request = filtered_read(&shell, "repeat");
    let first = shell.begin(request.clone(), &Deferred).unwrap();
    complete_read(&shell, &first, 1, "previous success");
    let repeated = shell.begin(request, &Deferred).unwrap();
    assert!(repeated.try_reply().unwrap().is_none());
    let completed = shell
        .complete(
            repeated.invocation().unwrap(),
            2,
            filter_refusal(&shell),
            &MissingExecutor,
        )
        .unwrap();
    assert_filter_reply(&shell, &repeated, &completed);
    assert_eq!(first.try_reply().unwrap().unwrap()["isError"], false);
    let state = shell.state().unwrap();
    let restored = state
        .invocations
        .iter()
        .find(|v| v["id"] == repeated.invocation().unwrap())
        .unwrap();
    assert_eq!(restored["state"], "succeeded");
    assert_eq!(restored["retained"]["outputs"]["text"], "previous success");
}

#[test]
fn retention_cap_includes_previous_outputs_during_pending_repeat() {
    let temp = temporary();
    let mut shell = filtered_shell(temp.path());
    let request = filtered_read(&shell, "older");
    let first = shell.begin(request.clone(), &Deferred).unwrap();
    complete_read(&shell, &first, 1, &"a".repeat(1000));
    let state = shell.state().unwrap();
    let retained = &state
        .invocations
        .iter()
        .find(|v| v["id"] == first.invocation().unwrap())
        .unwrap()["retained"];
    shell.config.max_output_bytes = serde_json::to_vec(retained).unwrap().len() + 128;
    let repeated = shell.begin(request, &Deferred).unwrap();
    let other = shell
        .begin(filtered_read(&shell, "newer"), &Deferred)
        .unwrap();
    complete_read(&shell, &other, 1, &"b".repeat(1000));
    let state = shell.state().unwrap();
    let pending = state
        .invocations
        .iter()
        .find(|v| v["id"] == repeated.invocation().unwrap())
        .unwrap();
    assert_eq!(pending["state"], "in-progress");
    assert_eq!(pending["previous"]["state"], "succeeded");
    assert!(pending["previous"].get("retained").is_none());
    assert!(repeated.try_reply().unwrap().is_none());
    assert!(
        state
            .invocations
            .iter()
            .find(|v| v["id"] == other.invocation().unwrap())
            .unwrap()
            .get("retained")
            .is_some()
    );
    let completed = shell
        .complete(
            repeated.invocation().unwrap(),
            2,
            filter_refusal(&shell),
            &MissingExecutor,
        )
        .unwrap();
    assert_filter_reply(&shell, &repeated, &completed);
    let state = shell.state().unwrap();
    let restored = state
        .invocations
        .iter()
        .find(|v| v["id"] == repeated.invocation().unwrap())
        .unwrap();
    assert_eq!(restored["state"], "succeeded");
    assert!(restored.get("retained").is_none());
}

#[test]
fn retention_preserves_age_on_rejection_and_expires_pending_previous_outputs() {
    let temp = temporary();
    let mut shell = filtered_shell(temp.path());
    let request = filtered_read(&shell, "aged");
    let first = shell.begin(request.clone(), &Deferred).unwrap();
    complete_read(&shell, &first, 1, "old result");
    let id = first.invocation().unwrap();
    // Adjust only the shell's clock metadata, never core invocation state.
    let original = (Utc::now() - chrono::Duration::days(6)).to_rfc3339();
    {
        let writer = shell.writer.lock().unwrap();
        let mut stored = writer.store.read().unwrap();
        stored.output_times.insert(id.into(), original.clone());
        writer.store.write(&stored).unwrap();
    }
    let repeated = shell.begin(request.clone(), &Deferred).unwrap();
    let completed = shell
        .complete(id, 2, filter_refusal(&shell), &MissingExecutor)
        .unwrap();
    assert_filter_reply(&shell, &repeated, &completed);
    assert_eq!(
        shell
            .writer
            .lock()
            .unwrap()
            .store
            .read()
            .unwrap()
            .output_times[id],
        original
    );
    let repeated = shell.begin(request, &Deferred).unwrap();
    shell.config.max_output_age = Duration::from_secs(5 * 24 * 60 * 60);
    shell
        .submit(json!({"kind":"export-records"}), &MissingExecutor)
        .unwrap();
    let state = shell.state().unwrap();
    let pending = state.invocations.iter().find(|v| v["id"] == id).unwrap();
    assert_eq!(pending["state"], "in-progress");
    assert!(pending["previous"].get("retained").is_none());
    let completed = shell
        .complete(id, 3, filter_refusal(&shell), &MissingExecutor)
        .unwrap();
    assert_filter_reply(&shell, &repeated, &completed);
    let state = shell.state().unwrap();
    let restored = state.invocations.iter().find(|v| v["id"] == id).unwrap();
    assert_eq!(restored["state"], "succeeded");
    assert!(restored.get("retained").is_none());
    assert!(
        !shell
            .writer
            .lock()
            .unwrap()
            .store
            .read()
            .unwrap()
            .output_times
            .contains_key(id)
    );
}

fn descriptor(shell: &Shell, object: &str) -> Value {
    shell.context.identity_descriptor(&json!(object)).unwrap()
}

#[test]
fn identities_verify_revoke_and_never_enter_state_records_or_output() {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
    use p256::{
        ecdsa::{
            Signature, SigningKey, VerifyingKey,
            signature::{Signer, Verifier},
        },
        pkcs8::DecodePrivateKey,
    };
    use x509_parser::prelude::{FromDer, X509Certificate};
    let temp = temporary();
    let shell = established(temp.path());
    let id = actor(&shell, "agent-a");
    let desc = descriptor(&shell, &id);
    let identity = shell.materialize_identity(&desc).unwrap();
    let files = desc["fileNames"].as_array().unwrap();
    let token = fs::read_to_string(identity.directory.join(files[3].as_str().unwrap())).unwrap();
    assert!(
        matches!(shell.verify_token(Some(&token)).unwrap(),Identity::Object { id: got, .. } if got == id)
    );
    assert!(matches!(shell.verify_token(None).unwrap(), Identity::None));
    assert!(matches!(
        shell.verify_token(Some("broken")).unwrap(),
        Identity::Unreadable
    ));
    assert!(matches!(
        shell.authority.verify(
            Some(&token),
            "http://127.0.0.1:9999/other",
            &shell.state().unwrap()
        ),
        Identity::Unreadable
    ));
    let parts: Vec<_> = token.split('.').collect();
    let jwks: Value = serde_json::from_slice(
        &fs::read(identity.directory.join(files[1].as_str().unwrap())).unwrap(),
    )
    .unwrap();
    let mut public = vec![4];
    public.extend(B64.decode(jwks["keys"][0]["x"].as_str().unwrap()).unwrap());
    public.extend(B64.decode(jwks["keys"][0]["y"].as_str().unwrap()).unwrap());
    let verifying = VerifyingKey::from_sec1_bytes(&public).unwrap();
    verifying
        .verify(
            format!("{}.{}", parts[0], parts[1]).as_bytes(),
            &Signature::from_slice(&B64.decode(parts[2]).unwrap()).unwrap(),
        )
        .unwrap();
    let certificate = fs::read(identity.directory.join(files[0].as_str().unwrap())).unwrap();
    let (_, pem) = x509_parser::pem::parse_x509_pem(&certificate).unwrap();
    let (_, certificate) = X509Certificate::from_der(&pem.contents).unwrap();
    assert_eq!(
        certificate.public_key().subject_public_key.data.as_ref(),
        public
    );
    assert_eq!(certificate.issuer(), certificate.subject());
    assert!(certificate.basic_constraints().unwrap().unwrap().value.ca);
    verifying
        .verify(
            certificate.tbs_certificate.as_ref(),
            &Signature::from_der(certificate.signature_value.data.as_ref()).unwrap(),
        )
        .unwrap();
    let claims: Value = serde_json::from_slice(&B64.decode(parts[1]).unwrap()).unwrap();
    let issued = DateTime::from_timestamp(claims["iat"].as_i64().unwrap(), 0).unwrap();
    assert_eq!(
        claims["exp"].as_i64().unwrap(),
        issued
            .checked_add_months(chrono::Months::new(1200))
            .unwrap()
            .timestamp()
    );
    let controller_id =
        fs::read_to_string(identity.directory.join(files[2].as_str().unwrap())).unwrap();
    let random_domain = controller_id
        .strip_prefix("spiffe://")
        .unwrap()
        .strip_suffix("/conduit/controller")
        .unwrap();
    assert_eq!(random_domain.len(), 64);
    assert!(
        random_domain
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
    );
    let authority: Value =
        serde_json::from_slice(&fs::read(temp.path().join("authority.json")).unwrap()).unwrap();
    let key = SigningKey::from_pkcs8_pem(authority["key"].as_str().unwrap()).unwrap();
    // Signed but expired, missing or malformed expiration claims must all fail.
    for expiration in [
        Some(json!(Utc::now().timestamp() - 1)),
        None,
        Some(json!("later")),
    ] {
        let mut invalid = claims.clone();
        if let Some(exp) = expiration {
            invalid["exp"] = exp;
        } else {
            invalid.as_object_mut().unwrap().remove("exp");
        }
        let signed = format!(
            "{}.{}",
            parts[0],
            B64.encode(serde_json::to_vec(&invalid).unwrap())
        );
        let signature: Signature = key.sign(signed.as_bytes());
        let token = format!("{signed}.{}", B64.encode(signature.to_bytes()));
        assert!(matches!(
            shell.verify_token(Some(&token)).unwrap(),
            Identity::Unreadable
        ));
    }
    let mut other_domain = claims.clone();
    other_domain["sub"] = json!(format!("spiffe://other.conduit.local/object/{id}"));
    let signing_input = format!(
        "{}.{}",
        parts[0],
        B64.encode(serde_json::to_vec(&other_domain).unwrap())
    );
    let signature: Signature = key.sign(signing_input.as_bytes());
    let other_domain = format!("{signing_input}.{}", B64.encode(signature.to_bytes()));
    assert!(matches!(
        shell.verify_token(Some(&other_domain)).unwrap(),
        Identity::Unreadable
    ));
    assert!(
        claims["sub"]
            .as_str()
            .unwrap()
            .ends_with(&format!("/object/{id}"))
    );
    let forged = format!(
        "{}.{}.{}",
        B64.encode(br#"{"alg":"none"}"#),
        parts[1],
        parts[2]
    );
    assert!(matches!(
        shell.verify_token(Some(&forged)).unwrap(),
        Identity::Unreadable
    ));
    let mut removed = shell.state().unwrap();
    Arc::make_mut(&mut removed)
        .objects
        .retain(|v| v["id"] != id);
    assert!(matches!(
        shell
            .authority
            .verify(Some(&token), &shell.config.controller_url, &removed),
        Identity::Unreadable
    ));
    for suffix in ["/extra", "?query", "#fragment"] {
        let wrong = shell
            .authority
            .token(&format!("{id}{suffix}"), &shell.config.controller_url)
            .unwrap();
        assert!(matches!(
            shell.verify_token(Some(&wrong)).unwrap(),
            Identity::Unreadable
        ));
    }
    let state = crate::store_checks::committed_document(temp.path()).to_string();
    let files_on_disk: Vec<_> = crate::store_checks::store_files(temp.path())
        .into_iter()
        .map(|file| fs::read(file).unwrap())
        .collect();
    let excluded = |value: &str| {
        let escaped = serde_json::to_string(value).unwrap();
        for marker in [value, &escaped[1..escaped.len() - 1]] {
            for bytes in &files_on_disk {
                assert!(
                    !bytes
                        .windows(marker.len())
                        .any(|part| part == marker.as_bytes()),
                    "a store file contained synthetic identity material"
                );
            }
        }
    };
    let output = shell
        .submit(json!({"kind":"export-records"}), &MissingExecutor)
        .unwrap()
        .to_string();
    for file in files {
        let path = identity.directory.join(file.as_str().unwrap());
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let secret = fs::read_to_string(path).unwrap();
        excluded(&secret);
        assert!(!state.contains(&secret));
        assert!(!output.contains(&secret));
        // JSON escaping must not hide a leaked PEM/JWK value.
        let escaped = serde_json::to_string(&secret).unwrap();
        assert!(!state.contains(&escaped));
        assert!(!output.contains(&escaped));
    }
    for value in identity.environment.values() {
        excluded(value);
        assert!(!state.contains(value));
        assert!(!output.contains(value));
    }
    excluded(claims["jti"].as_str().unwrap());
    assert!(!state.contains(claims["jti"].as_str().unwrap()));
    assert!(!output.contains(claims["jti"].as_str().unwrap()));
    assert_eq!(
        fs::metadata(&identity.directory)
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    assert_eq!(
        fs::metadata(temp.path().join("authority.json"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    let authority = fs::read(temp.path().join("authority.json")).unwrap();
    drop(shell);
    let reopened = open(temp.path());
    assert!(matches!(
        reopened.verify_token(Some(&token)).unwrap(),
        Identity::Object { .. }
    ));
    assert_eq!(
        authority,
        fs::read(temp.path().join("authority.json")).unwrap()
    );
}

#[test]
fn store_rejects_versions_permissions_and_competing_owners() {
    let temp = temporary();
    let shell = open(temp.path());
    shell.submit(first_start_input(), &MissingExecutor).unwrap();
    assert!(Shell::open(temp.path(), context(), Config::default()).is_err());
    assert_eq!(
        fs::metadata(crate::store_checks::store_file(temp.path()))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    drop(shell);
    fs::remove_file(temp.path().join("writer.lock")).unwrap();
    std::os::unix::fs::symlink(
        temp.path().join("missing-target"),
        temp.path().join("writer.lock"),
    )
    .unwrap();
    assert!(Shell::open(temp.path(), context(), Config::default()).is_err());
    assert!(!temp.path().join("missing-target").exists());
    fs::remove_file(temp.path().join("writer.lock")).unwrap();
    // File only: a file store's bytes from before the marker, which SQLite never held.
    let old = temporary();
    let file = crate::store_checks::FILE_STORE;
    store::atomic_write(old.path(), file, br#"{"version":999}"#).unwrap();
    assert!(
        Shell::open(old.path(), context(), Config::default())
            .err()
            .unwrap()
            .contains("version")
    );
    fs::set_permissions(temp.path(), fs::Permissions::from_mode(0o755)).unwrap();
    assert!(Shell::open(temp.path(), context(), Config::default()).is_err());
}

#[test]
fn store_roundtrips_document_depth_plus_state_wrappers() {
    let temp = temporary();
    let store = crate::store_checks::open_store(temp.path()).unwrap();
    let mut stored = Stored::default();
    let mut value = json!("deep document value");
    for _ in 0..140 {
        value = json!({"child":value});
    }
    stored.state.objects.push(value);
    store.write(&stored).unwrap();
    assert_eq!(stored.state, store.read().unwrap().state);
}

#[test]
fn evidence_retry_allocates_large_registration_without_partial_commit() {
    let temp = temporary();
    let shell = open(temp.path());
    shell
        .submit(
            json!({"kind":"first-start","machine":local_machine(BTreeMap::new()).unwrap()}),
            &MissingExecutor,
        )
        .unwrap();
    let before = shell.state().unwrap();
    let documents:Vec<_> = (0..150).map(|n|json!({"apiVersion":shell.context.templates["core"]["apiVersion"],"kind":"Pool","metadata":{"name":format!("pool-template-{n}")},"spec":{"type":format!("{}#pool.v1",shell.context.core_package)}})).collect();
    let input = json!({"kind":"register-project","snapshots":[],"builtin":shell.context.builtin,"project":{"manifest":null,"documents":documents,"directory":null},"request":{"sender":before.objects[4]["id"],"caller":before.objects[4]["id"],"conduit":before.objects[5]["id"],"target":before.objects[2]["id"],"operation":format!("{}#register.v1",shell.context.core_package)}});
    let reply = shell.submit(input, &MissingExecutor).unwrap();
    assert_eq!(reply["accepted"], true);
    let after = shell.state().unwrap();
    assert_eq!(after.objects.len(), 160);
    assert!(after.allocated_ids.len() - before.allocated_ids.len() > 256);
    assert_eq!(
        after
            .records
            .iter()
            .filter(|r| r["data"]["action"] == "registered")
            .count(),
        160
    );
    assert!(
        after
            .allocated_ids
            .iter()
            .all(|id| Uuid::parse_str(id).unwrap().get_version_num() == 4)
    );
}

#[test]
fn failed_evidence_retry_keeps_committed_state() {
    let temp = temporary();
    let shell = established(temp.path());
    let pending = shell
        .begin(
            invoke(&shell, "agent-b", "project.file.write.v1", Some("retry")),
            &Deferred,
        )
        .unwrap();
    let before = crate::store_checks::mark(temp.path());
    shell
        .evidence
        .lock()
        .unwrap()
        .push_back(json!({"time":"2026-11-09T12:00:00Z","ids":[]}));
    let error = shell
        .complete(
            pending.invocation().unwrap(),
            1,
            json!({"kind":"missing"}),
            &MissingExecutor,
        )
        .err()
        .unwrap();
    assert!(error.contains("exhausted"));
    assert!(crate::store_checks::unchanged(temp.path(), &before));
    assert!(pending.try_reply().unwrap().is_none());
    shell
        .complete(
            pending.invocation().unwrap(),
            1,
            json!({"kind":"missing"}),
            &MissingExecutor,
        )
        .unwrap();
    assert!(pending.try_reply().unwrap().is_some());
}

struct CrashExecutor {
    directory: PathBuf,
    after_dispatch: bool,
}
impl Executor for CrashExecutor {
    fn dispatch(&self, intent: &Value) -> Result<Execution> {
        let stored = crate::store_checks::committed(&self.directory);
        assert!(
            stored
                .state
                .records
                .iter()
                .any(|r| r["type"] == "invocation-dispatched"
                    && r["data"]["invocation"] == intent["invocation"])
        );
        if self.after_dispatch {
            // This fsynced marker stands for the transport's externally visible send.
            store::atomic_write(&self.directory, "sent", b"one dispatch").unwrap();
        }
        store::atomic_write(
            &self.directory,
            "ready",
            intent["invocation"].as_str().unwrap().as_bytes(),
        )
        .unwrap();
        loop {
            std::thread::park();
        }
    }
}

#[test]
fn interrupted_write_child() {
    let Some(path) = std::env::var_os("SHELL_TEST_INTERRUPTED_STORE") else {
        return;
    };
    let shell = open(Path::new(&path));
    *shell.writer.lock().unwrap().store.fault.borrow_mut() =
        Some(store::WriteFault::PauseBeforeRename);
    shell
        .submit(
            invoke(
                &shell,
                "agent-b",
                "project.file.write.v1",
                Some("interrupted-write"),
            ),
            &MissingExecutor,
        )
        .unwrap();
}

#[test]
fn a_killed_controller_mid_write_leaves_no_orphan_after_open() {
    let temp = temporary();
    let shell = established(temp.path());
    let object_id = shell
        .state()
        .unwrap()
        .objects
        .iter()
        .find(|object| object["name"] == "agent-b" && object.get("spec").is_none())
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let object_dir = shell.state_directory(&object_id).unwrap();
    drop(shell);
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "tests::interrupted_write_child", "--nocapture"])
        .env("SHELL_TEST_INTERRUPTED_STORE", temp.path())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let end = Instant::now() + Duration::from_secs(60);
    while !temp.path().join("write-ready").exists() {
        assert!(child.try_wait().unwrap().is_none(), "write child exited");
        if Instant::now() >= end {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("write barrier deadline");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let orphans = |path: &Path| {
        fs::read_dir(path)
            .unwrap()
            .filter(|entry| {
                let name = entry.as_ref().unwrap().file_name();
                name.to_str()
                    .and_then(|name| name.strip_prefix(".write-"))
                    .is_some_and(|name| {
                        uuid::Uuid::parse_str(name).is_ok_and(|id| id.to_string() == name)
                    })
            })
            .count()
    };
    // The file store's write leaves its temporary file; SQLite's open transaction leaves none.
    let file = crate::store_checks::store_file(temp.path());
    let file_store = file.ends_with(crate::store_checks::FILE_STORE);
    assert_eq!(orphans(temp.path()), usize::from(file_store));
    child.kill().unwrap();
    child.wait().unwrap();
    for name in ["client-tokens", "run-groups"] {
        fs::create_dir_all(temp.path().join(name)).unwrap();
        fs::write(
            temp.path()
                .join(name)
                .join(format!(".write-{}", uuid::Uuid::new_v4())),
            b"orphan",
        )
        .unwrap();
    }
    fs::write(temp.path().join(".write-kept"), b"kept").unwrap();
    let kept = object_dir.join(format!(".write-{}", uuid::Uuid::new_v4()));
    fs::write(&kept, b"object").unwrap();
    let shell = open(temp.path());
    assert!(
        !serde_json::to_string(shell.state().unwrap().as_ref())
            .unwrap()
            .contains("interrupted-write")
    );
    for path in [
        temp.path().to_owned(),
        temp.path().join("client-tokens"),
        temp.path().join("run-groups"),
    ] {
        assert_eq!(orphans(&path), 0, "orphan survived open");
    }
    assert_eq!(fs::read(temp.path().join(".write-kept")).unwrap(), b"kept");
    assert_eq!(fs::read(kept).unwrap(), b"object");
    let refused_orphan = temp.path().join(format!(".write-{}", uuid::Uuid::new_v4()));
    fs::write(&refused_orphan, b"orphan").unwrap();
    assert!(
        matches!(Shell::open(temp.path(), context(), Config::default()), Err(error) if error.contains("store already has an active shell"))
    );
    assert!(refused_orphan.exists());
    drop(shell);
    let _shell = open(temp.path());
    assert!(!refused_orphan.exists());
}

#[test]
fn crash_child() {
    let Some(path) = std::env::var_os("SHELL_TEST_STORE") else {
        return;
    };
    let directory = PathBuf::from(path);
    let shell = open(&directory);
    shell
        .submit(
            invoke(
                &shell,
                "agent-b",
                "project.file.write.v1",
                Some("crash-write"),
            ),
            &CrashExecutor {
                directory,
                after_dispatch: std::env::var_os("SHELL_TEST_AFTER_SEND").is_some(),
            },
        )
        .unwrap();
}
fn crash_test(after_dispatch: bool) {
    let temp = temporary();
    drop(established(temp.path()));
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", "tests::crash_child", "--nocapture"])
        .env("SHELL_TEST_STORE", temp.path())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    if after_dispatch {
        command.env("SHELL_TEST_AFTER_SEND", "1");
    } else {
        command.env_remove("SHELL_TEST_AFTER_SEND");
    }
    let mut child = command.spawn().unwrap();
    // Reaching the crash barrier checks progress, not startup speed.
    let barrier = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        wait_support::until(
            "crash child to reach its barrier",
            wait_support::HANG,
            Duration::from_millis(10),
            || {
                if temp.path().join("ready").exists() {
                    return true;
                }
                if let Some(status) = child.try_wait().unwrap() {
                    panic!("child exited {status}");
                }
                false
            },
        );
    }));
    if let Err(panic) = barrier {
        let _ = child.kill();
        let _ = child.wait();
        std::panic::resume_unwind(panic);
    }
    child.kill().unwrap();
    child.wait().unwrap();
    let id = fs::read_to_string(temp.path().join("ready")).unwrap();
    assert_eq!(temp.path().join("sent").exists(), after_dispatch);
    let shell = open(temp.path());
    let state = shell.state().unwrap();
    assert_eq!(
        state.invocations.iter().find(|v| v["id"] == id).unwrap()["state"],
        "unknown"
    );
    assert_eq!(
        state
            .records
            .iter()
            .filter(|r| r["type"] == "invocation-ended" && r["data"]["invocation"] == id)
            .count(),
        1
    );
    // Late completion and another restart neither settle unknown nor replay the send.
    shell
        .complete(
            &id,
            1,
            json!({"kind":"result","result":{"content":[]}}),
            &MissingExecutor,
        )
        .unwrap();
    drop(shell);
    let shell = open(temp.path());
    assert_eq!(
        shell
            .state()
            .unwrap()
            .records
            .iter()
            .filter(|r| r["type"] == "invocation-dispatched" && r["data"]["invocation"] == id)
            .count(),
        1
    );
    assert_eq!(temp.path().join("sent").exists(), after_dispatch);
}
#[test]
fn killed_after_commit_before_send() {
    crash_test(false);
}
#[test]
fn killed_after_send_before_completion_commit() {
    crash_test(true);
}

pub(crate) fn login_case(path: &Path) -> Shell {
    let case = fixtures::cases().join("conventions/requests/limits-latest");
    drop(http::established_case(path, &case, 8));
    open(path)
}

#[path = "server_tests.rs"]
mod http;
#[path = "loopback_tests.rs"]
mod loopback_tests;

#[test]
fn generated_trust_domain_survives_restart() {
    let temp = temporary();
    let domain;
    {
        let shell = Shell::open(temp.path(), context(), Config::default()).unwrap();
        shell
            .submit(
                json!({"kind":"first-start","machine":local_machine(BTreeMap::new()).unwrap()}),
                &MissingExecutor,
            )
            .unwrap();
        domain = shell.state().unwrap().objects[0]["status"]["trustDomain"]
            .as_str()
            .unwrap()
            .to_owned();
        assert!(conduit_controller::valid_trust_domain(&domain));
        assert_eq!(domain.len(), 64);
        assert_eq!(
            fs::read_to_string(temp.path().join("controller-id")).unwrap(),
            format!("spiffe://{domain}/conduit/controller")
        );
        assert!(
            shell
                .issue_client_token(shell.state().unwrap().objects[7]["id"].as_str().unwrap())
                .is_err()
        );
    }
    let shell = Shell::open(temp.path(), context(), Config::default()).unwrap();
    assert_eq!(
        shell.state().unwrap().objects[0]["status"]["trustDomain"],
        domain
    );
}

#[test]
fn first_start_presents_final_lists_and_unbuilt_operations_name_their_orders() {
    let temp = temporary();
    let shell = open(temp.path());
    shell
        .submit(
            json!({"kind":"first-start","machine":local_machine(BTreeMap::new()).unwrap()}),
            &MissingExecutor,
        )
        .unwrap();
    let root = shell.state().unwrap().objects[4]["id"].clone();
    let tools = shell
        .submit(
            json!({"kind":"list-tools","identity":{"kind":"object","id":root}}),
            &MissingExecutor,
        )
        .unwrap();
    let mut expected = vec![];
    for (prefix, operations) in [
        (
            "management",
            vec![
                "register",
                "replace",
                "unregister",
                "inspect",
                "set-up",
                "retire",
                "reconcile",
                "install",
                "declare-lost",
                "purge",
                "admit-client",
                "remove-client",
                "propose-creation",
                "approve-creation",
                "list",
                "answer",
            ],
        ),
        ("access", vec!["open", "close", "reconcile", "lift"]),
        (
            "core",
            vec![
                "register",
                "inspect",
                "list",
                "set-up",
                "retire",
                "reconcile",
                "sign-in",
                "answer",
            ],
        ),
        ("local", vec!["inspect", "list"]),
    ] {
        expected.extend(operations.into_iter().map(|op| format!("{prefix}.{op}.v1")));
    }
    expected.sort();
    let names: Vec<_> = tools["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, expected);
    // IFC-012 hides only the placement legs. The grant still holds both.
    let state = shell.state().unwrap();
    let local = state
        .objects
        .iter()
        .find(|p| p["local_name"] == "local")
        .unwrap();
    let mut held = conduit_controller::grants::mcp_operations(local)
        .unwrap()
        .collect::<Vec<_>>();
    held.sort_unstable();
    assert_eq!(
        held,
        ["inspect", "list", "register", "set-up"]
            .map(|op| format!("{}#{op}.v1", shell.context.core_package))
    );
    // ACC-053 / OPS-029: lift is built; an unbounded unknown ID is invalid before dispatch.
    let lift = shell.submit(json!({"kind":"invoke","request":{"identity":{"kind":"object","id":root},"tool":"access.lift.v1","arguments":{"id":"00000000-0000-4000-8000-000000009999"}}}), &MissingExecutor).unwrap();
    assert_eq!(
        lift["_meta"][format!("{}reason", shell.context.meta_prefix)],
        "invalid"
    );
    assert_eq!(
        lift["structuredContent"]["diagnostics"][0]["ruleId"],
        "OPS-029"
    );
    let reply = shell.submit(json!({"kind":"invoke","request":{"identity":{"kind":"object","id":root},"tool":"core.sign-in.v1","arguments":{"object":{"kind":"Resource","name":"management"}}}}), &MissingExecutor).unwrap();
    assert_eq!(
        reply["_meta"][format!("{}reason", shell.context.meta_prefix)],
        "invalid"
    );
    assert_eq!(
        reply["structuredContent"]["diagnostics"][0]["ruleId"],
        "LGN-004"
    );
    assert!(
        reply["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("the object's Type states no signIn")
    );
    let answer = shell.submit(json!({"kind":"invoke","request":{"identity":{"kind":"object","id":root},"tool":"management.answer.v1","arguments":{"action":"00000000-0000-4000-8000-000000009999","answer":"dismissed"}}}), &MissingExecutor).unwrap();
    assert_eq!(
        answer["_meta"][format!("{}reason", shell.context.meta_prefix)],
        "refused"
    );
    assert_eq!(
        answer["structuredContent"]["diagnostics"][0]["ruleId"],
        "PND-009"
    );
    assert!(
        !shell
            .state()
            .unwrap()
            .records
            .iter()
            .any(|r| r["type"] == "invocation-dispatched")
    );
}

// DL2/DL6: compare memory with a fresh parse without exposing store credentials.
fn assert_memory_equals_disk(shell: &Shell) {
    let snapshot = shell.state().unwrap();
    let writer = shell.writer.lock().unwrap();
    assert_eq!(
        writer.store.committed_bytes(),
        Some(crate::store_checks::stored_bytes(&writer.store.directory))
    );
    let disk = writer.store.read().unwrap();
    let memory = writer.store.take().unwrap();
    assert!(
        *snapshot == disk.state,
        "reader differs from the last commit"
    );
    assert!(
        *memory.state == disk.state,
        "writer differs from the last commit"
    );
    assert_eq!(memory.output_times, disk.output_times);
    // DL2: the committed document is the bytes a fresh encode of memory gives.
    assert!(
        writer.store.encode(&memory.state).unwrap()
            == crate::store::checks::last_commit(&writer.store.directory).0,
        "a fresh encode differs from the committed document"
    );
    writer.store.remember(memory);
}

// DL2/IMP-007/REC-003/OPS-013: a failed persistence boundary discards memory;
// after rename, the committed file rather than the failed proposed state wins.
fn memory_equals_disk_after_fault(fault: store::WriteFault) {
    let temp = temporary();
    let shell = established(temp.path());
    let pending = shell
        .begin(
            invoke(&shell, "agent-b", "project.file.write.v1", None),
            &Deferred,
        )
        .unwrap();
    let input = json!({"kind":"complete","invocation":pending.invocation.as_ref().unwrap(),"attempt":1,
        "completion":{"kind":"result","result":{"content":[{"type":"text","text":"retained fault-test output"}]}}});
    let held = shell.state().unwrap();
    let before = crate::store_checks::mark(&shell.directory);
    assert!(Arc::ptr_eq(&held, &shell.state().unwrap()));
    *shell.writer.lock().unwrap().store.fault.borrow_mut() = Some(fault);
    let error = match shell.commit(input.clone()) {
        Err(error) => error,
        Ok(_) => panic!("fault did not fail the commit"),
    };
    assert!(error.contains("injected state write failure"));
    assert_eq!(
        crate::store_checks::unchanged(&shell.directory, &before),
        fault != store::WriteFault::DirectorySync,
        "only the directory-fsync fault must leave the renamed commit on disk"
    );
    assert_memory_equals_disk(&shell);
    shell.commit(input).unwrap();
    assert_memory_equals_disk(&shell);
    // DL2: a held reader retains its immutable previous commit across the next write.
    assert!(!Arc::ptr_eq(&held, &shell.state().unwrap()));
}

#[test]
fn memory_equals_disk_after_temporary_write_failure() {
    // DL2: the per-store fault must leave memory equal to the authoritative file.
    memory_equals_disk_after_fault(store::WriteFault::Write);
}
#[test]
fn memory_equals_disk_after_file_fsync_failure() {
    // DL2: the per-store fault must leave memory equal to the authoritative file.
    memory_equals_disk_after_fault(store::WriteFault::FileSync);
}
#[test]
fn memory_equals_disk_after_rename_failure() {
    // DL2: the per-store fault must leave memory equal to the authoritative file.
    memory_equals_disk_after_fault(store::WriteFault::Rename);
}
#[test]
fn memory_equals_disk_after_directory_fsync_failure() {
    // DL2: the per-store fault must leave memory equal to the authoritative file.
    memory_equals_disk_after_fault(store::WriteFault::DirectorySync);
}

#[test]
fn memory_equals_disk_after_step_failure_and_evidence_retry() {
    // DL6: both exhausted-ID attempts consume their State, then reload the last commit.
    let temp = temporary();
    let shell = established(temp.path());
    let input = invoke(&shell, "agent-b", "project.file.write.v1", None);
    shell
        .evidence
        .lock()
        .unwrap()
        .push_back(json!({"time":"2026-11-11T00:00:00Z","ids":[],"revisions":[],"suffixes":[]}));
    let error = match shell.commit(input.clone()) {
        Err(error) => error,
        Ok(_) => panic!("empty evidence unexpectedly succeeded"),
    };
    assert!(error.starts_with("embedding error: exhausted "));
    assert_memory_equals_disk(&shell);
    shell.commit(input).unwrap();
    assert_memory_equals_disk(&shell);
}

#[test]
fn state_write_fault_is_private_to_its_store_and_state_file() {
    // DL2/DL13: token writes and another store cannot consume this store's state fault.
    let first = temporary();
    let shell = open(first.path());
    let bootstrap = json!({"kind":"first-start","machine":local_machine(BTreeMap::new()).unwrap()});
    shell.submit(bootstrap.clone(), &MissingExecutor).unwrap();
    let root = actor(&shell, "root");
    *shell.writer.lock().unwrap().store.fault.borrow_mut() = Some(store::WriteFault::Write);
    shell.issue_client_token(&root).unwrap();

    let second = temporary();
    let other = open(second.path());
    other.submit(bootstrap, &MissingExecutor).unwrap();
    assert_memory_equals_disk(&other);

    let input = json!({"kind":"list-tools","identity":{"kind":"object","id":root}});
    shell.writer.lock().unwrap().store.clear_state_digest();
    let error = shell.submit(input.clone(), &MissingExecutor).unwrap_err();
    assert!(error.contains("injected state write failure"));
    assert_memory_equals_disk(&shell);
    shell.submit(input, &MissingExecutor).unwrap();
    assert_memory_equals_disk(&shell);
}

fn fail_writes(shell: &Shell, fault: store::WriteFault, count: usize) {
    shell
        .writer
        .lock()
        .unwrap()
        .store
        .faults
        .borrow_mut()
        .extend(std::iter::repeat_n(fault, count));
}

fn list_tools_after_fault(shell: &Shell) {
    shell
        .submit(
            json!({"kind":"list-tools","identity":{"kind":"object","id":actor(shell, "root")}}),
            &MissingExecutor,
        )
        .unwrap();
    assert_memory_equals_disk(shell);
}

fn assert_record_fault_reply(shell: &Shell, reply: &Value, field: &str, expected: &str) {
    assert_eq!(reply["isError"], true);
    assert_eq!(
        reply["_meta"][format!("{}{field}", shell.context.meta_prefix)],
        expected
    );
    let diagnostics = reply["structuredContent"]["diagnostics"]
        .as_array()
        .unwrap();
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(diagnostics[0]["ruleId"], "REC-007");
    assert_eq!(diagnostics[0]["level"], "error");
}

#[test]
fn failed_retirement_commit_keeps_the_resource_and_home_on_reopen() {
    let temp = temporary();
    let shell = established(temp.path());
    let id = actor(&shell, "shared");
    let marker = shell.state_directory(&id).unwrap().join("synthetic");
    fs::write(&marker, b"kept").unwrap();
    let before = shell.state().unwrap().objects.clone();
    let mut request = invoke(&shell, "root", "root-workspace.retire.v1", None);
    request["request"]["arguments"] = json!({"object":{"kind":"Resource","name":"shared"}});
    fail_writes(&shell, store::WriteFault::Write, 2);
    let reply = shell.submit(request, &MissingExecutor).unwrap();
    assert_record_fault_reply(&shell, &reply, "reason", "unavailable");
    drop(shell);
    let shell = open(temp.path());
    assert!(shell.state().unwrap().objects == before);
    assert_eq!(fs::read(marker).unwrap(), b"kept");
}

#[test]
fn a_request_whose_record_cannot_be_kept_reports_unavailable() {
    struct NoDispatch;
    impl Executor for NoDispatch {
        fn dispatch(&self, _: &Value) -> Result<Execution> {
            panic!("an unrecorded request reached the executor");
        }
    }

    for tool in ["project.file.write.v1", "project.file.absent.v1"] {
        for fault in [
            store::WriteFault::Write,
            store::WriteFault::FileSync,
            store::WriteFault::Rename,
        ] {
            let temp = temporary();
            let shell = established(temp.path());
            let before = shell.state().unwrap().records.len();
            fail_writes(&shell, fault, 2);
            let reply = shell
                .submit(invoke(&shell, "agent-b", tool, None), &NoDispatch)
                .expect("an unrecorded request must return a result");
            assert_record_fault_reply(&shell, &reply, "reason", "unavailable");
            assert_eq!(shell.state().unwrap().records.len(), before);
            list_tools_after_fault(&shell);
            let state = shell.state().unwrap();
            let decision = &state.records[before];
            let end = &state.records[before + 1];
            assert_eq!(decision["type"], "access-decision");
            assert_eq!(decision["data"]["dispatched"], false);
            assert_eq!(end["type"], "request-ended");
            for record in [decision, end] {
                assert_eq!(record["data"]["reason"], "unavailable");
                assert_eq!(record["data"]["ruleId"], "REC-007");
            }
        }
    }
    let temp = temporary();
    let shell = established(temp.path());
    let before = shell.state().unwrap().records.len();
    fail_writes(&shell, store::WriteFault::Write, 4);
    for tool in ["project.file.write.v1", "project.file.absent.v1"] {
        let reply = shell
            .submit(invoke(&shell, "agent-b", tool, None), &NoDispatch)
            .unwrap();
        assert_record_fault_reply(&shell, &reply, "reason", "unavailable");
        assert_eq!(shell.state().unwrap().records.len(), before);
    }
    list_tools_after_fault(&shell);
    let state = shell.state().unwrap();
    assert_eq!(state.records.len(), before + 4);
    for (records, tool) in state.records[before..]
        .chunks_exact(2)
        .zip(["project.file.write.v1", "project.file.absent.v1"])
    {
        assert_eq!(records[0]["type"], "access-decision");
        assert_eq!(records[0]["data"]["tool"], tool);
        assert_eq!(records[1]["type"], "request-ended");
        assert_eq!(records[1]["data"]["ruleId"], "REC-007");
    }
}

#[test]
fn an_invocation_whose_end_cannot_be_recorded_ends_unknown() {
    let temp = temporary();
    let shell = established(temp.path());
    let pending = shell
        .begin(
            invoke(&shell, "agent-b", "project.file.write.v1", None),
            &Deferred,
        )
        .unwrap();
    let id = pending.invocation().unwrap();
    let before = shell.state().unwrap().records.len();
    fail_writes(&shell, store::WriteFault::Write, 2);
    shell.complete(id, 1, json!({"kind":"result","result":{"content":[{"type":"text","text":"uncommitted implementation output"}]}}), &MissingExecutor)
        .expect("a lost end record must settle the invocation");
    let reply = pending
        .try_reply()
        .unwrap()
        .expect("completion must release the caller");
    assert_record_fault_reply(&shell, &reply, "outcome", "unknown");
    assert!(
        !reply
            .to_string()
            .contains("uncommitted implementation output")
    );
    assert_eq!(shell.state().unwrap().records.len(), before);
    list_tools_after_fault(&shell);
    let state = shell.state().unwrap();
    for (record, kind) in state.records[before..]
        .iter()
        .zip(["invocation-ended", "request-ended"])
    {
        assert_eq!(record["type"], kind);
        assert_eq!(record["data"]["invocation"], id);
        assert_eq!(record["data"]["outcome"], "unknown");
    }
    assert!(state.records.len() >= before + 2);
}

#[test]
fn a_completion_read_back_after_rename_keeps_its_result_and_end_records() {
    let temp = temporary();
    let shell = established(temp.path());
    let pending = shell
        .begin(
            invoke(&shell, "agent-b", "project.file.write.v1", None),
            &Deferred,
        )
        .unwrap();
    let id = pending.invocation().unwrap();
    let before = shell.state().unwrap().records.len();
    fail_writes(&shell, store::WriteFault::DirectorySync, 1);
    let completed = shell.complete(
        id, 1,
        json!({"kind":"result","result":{"isError":false,"content":[{"type":"text","text":"completion output"}]}}),
        &MissingExecutor,
    ).unwrap();
    let reply = pending.try_reply().unwrap().unwrap();
    assert_eq!(Some(reply.clone()), completed.try_reply().unwrap());
    assert_eq!(
        reply["_meta"][format!("{}outcome", shell.context.meta_prefix)],
        "succeeded"
    );
    assert_eq!(reply["content"][0]["text"], "completion output");
    assert_memory_equals_disk(&shell);
    let state = shell.state().unwrap();
    assert_eq!(state.records.len(), before + 2);
    for (record, kind) in state.records[before..]
        .iter()
        .zip(["invocation-ended", "request-ended"])
    {
        assert_eq!(record["type"], kind);
        assert_eq!(record["data"]["invocation"], id);
        assert_eq!(record["data"]["outcome"], "succeeded");
    }
    list_tools_after_fault(&shell);
    assert_eq!(shell.state().unwrap().records.len(), before + 2);
}

#[test]
fn an_ordinary_request_waiting_for_discovery_ends_unavailable_at_recovery() {
    struct PendingDiscovery;
    impl Executor for PendingDiscovery {
        fn dispatch(&self, intent: &Value) -> Result<Execution> {
            assert_eq!(intent["call"]["method"], "server/discover");
            Ok(Execution::Deferred)
        }
    }

    let temp = temporary();
    let shell = filtered_shell(temp.path());
    let pending = shell
        .begin(
            filtered_read(&shell, "discovery-restart"),
            &PendingDiscovery,
        )
        .unwrap();
    let id = pending.invocation().unwrap();
    assert!(pending.try_reply().unwrap().is_none());
    let before = shell.state().unwrap();
    let access = before
        .records
        .iter()
        .find(|record| record["data"]["invocation"] == id && record["type"] == "access-decision")
        .expect("access must be recorded before discovery");
    assert_eq!(access["data"]["permitted"], true);
    assert!(!before.records.iter().any(|record| {
        record["data"]["invocation"] == id && record["type"] == "invocation-dispatched"
    }));
    let context = shell.context.clone();
    drop(shell);

    let reopened = Shell::open(temp.path(), context, Config::default()).unwrap();
    let state = reopened.state().unwrap();
    let end = state.records[before.records.len()..]
        .iter()
        .find(|record| record["data"]["invocation"] == id && record["type"] == "request-ended")
        .expect("recovery must append a request end");
    assert_eq!(end["data"]["reason"], "unavailable");
    assert_eq!(end["data"]["ruleId"], "REC-007");
    let records: Vec<_> = state
        .records
        .iter()
        .filter(|record| record["data"]["invocation"] == id)
        .collect();
    assert_eq!(records.len(), 2);
    assert!(records[0] == access, "the recorded access decision changed");
    assert!(
        records[1] == end,
        "recovery appended a different request end"
    );
    assert_memory_equals_disk(&reopened);
}

#[test]
fn an_invocation_whose_end_cannot_be_recorded_keeps_the_implementation_reason() {
    let temp = temporary();
    let shell = filtered_shell(temp.path());
    let pending = shell
        .begin(filtered_read(&shell, "filter-end"), &Deferred)
        .unwrap();
    let id = pending.invocation().unwrap();
    let before = shell.state().unwrap().records.len();
    fail_writes(&shell, store::WriteFault::Write, 2);
    let completed = shell
        .complete(id, 1, filter_refusal(&shell), &MissingExecutor)
        .expect("the implementation's reason must settle the invocation");
    assert_filter_reply(&shell, &pending, &completed);
    assert_eq!(shell.state().unwrap().records.len(), before);
    list_tools_after_fault(&shell);
    let state = shell.state().unwrap();
    for (record, kind) in state.records[before..]
        .iter()
        .zip(["invocation-ended", "request-ended"])
    {
        assert_eq!(record["type"], kind);
        assert_eq!(record["data"]["invocation"], id);
        assert_eq!(record["data"]["reason"], "refused");
        assert!(record["data"].get("outcome").is_none());
    }
    assert!(state.records.len() >= before + 2);
}

#[test]
fn a_write_that_fails_after_its_rename_ends_the_undispatched_request_unavailable() {
    struct NoDispatch;
    impl Executor for NoDispatch {
        fn dispatch(&self, _: &Value) -> Result<Execution> {
            panic!("a recorded but unsent dispatch reached the executor");
        }
    }
    let temp = temporary();
    let shell = established(temp.path());
    let before = shell.state().unwrap().records.len();
    fail_writes(&shell, store::WriteFault::DirectorySync, 1);
    let reply = shell
        .submit(
            invoke(&shell, "agent-b", "project.file.write.v1", None),
            &NoDispatch,
        )
        .expect("a recorded but unsent dispatch must return a result");
    assert_record_fault_reply(&shell, &reply, "reason", "unavailable");
    assert!(
        reply["structuredContent"]["diagnostics"][0]["message"]["text"]
            .as_str()
            .is_some_and(|message| message.contains("the record could be read back"))
    );
    let state = shell.state().unwrap();
    assert_eq!(state.records[before]["type"], "access-decision");
    assert_eq!(state.records[before + 1]["type"], "invocation-dispatched");
    let end = &state.records[before + 2];
    assert_eq!(end["type"], "request-ended");
    assert_eq!(end["data"]["reason"], "unavailable");
    assert_eq!(end["data"]["ruleId"], "REC-007");
    assert_memory_equals_disk(&shell);
}

#[test]
fn a_dispatched_agent_read_cannot_deliver_a_client_token() {
    for newline in [false, true] {
        secret_read_record_fault(SecretReadFault::AgentToken(newline));
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SecretReadFault {
    CloseDuringRead,
    RestartCloseDuringRead,
    RestartCloseAfterRun,
    InspectProvider,
    InspectConsumer,
    Discovery,
    Restart,
    NullRestriction,
    DirectorySync,
    AgentToken(bool),
}

// SEC-016: inject the fault as the secret provider answers discovery, or
// inject it on the first run inspection to check that setup stops before discovery.
fn secret_read_record_fault(fault: SecretReadFault) {
    struct StoreServer<'a> {
        shell: &'a Shell,
        store_id: Value,
        discoveries: AtomicUsize,
        inspections: AtomicUsize,
        reads: AtomicUsize,
        starts: AtomicUsize,
        withheld: String,
        fault: SecretReadFault,
    }
    impl Executor for StoreServer<'_> {
        fn dispatch(&self, intent: &Value) -> Result<Execution> {
            assert_eq!(intent["target"], self.store_id);
            match intent["call"]["method"].as_str().unwrap() {
                "server/discover" => {
                    self.discoveries.fetch_add(1, Ordering::SeqCst);
                    let stage = if self.fault == SecretReadFault::DirectorySync {
                        store::WriteFault::DirectorySync
                    } else {
                        store::WriteFault::Write
                    };
                    if !matches!(
                        self.fault,
                        SecretReadFault::AgentToken(_)
                            | SecretReadFault::CloseDuringRead
                            | SecretReadFault::RestartCloseDuringRead
                            | SecretReadFault::RestartCloseAfterRun
                    ) {
                        fail_writes(
                            self.shell,
                            stage,
                            if self.fault == SecretReadFault::Restart {
                                2
                            } else {
                                1
                            },
                        );
                    }
                    if self.fault == SecretReadFault::NullRestriction {
                        let prefix = &self.shell.context.meta_prefix;
                        return Ok(Execution::Complete(json!({"kind":"result","result":{
                            "isError":true,"_meta":{format!("{prefix}reason"):"unavailable",format!("{prefix}restriction"):null}
                        }})));
                    }
                    let extension =
                        format!("{}implementation-interface", self.shell.context.meta_prefix);
                    Ok(Execution::Complete(json!({"kind":"result","result":{
                        "capabilities":{"extensions":{extension:{"revision":"v0"}}}
                    }})))
                }
                "tools/call" => {
                    assert_eq!(intent["call"]["params"]["name"], "get-secret.v1");
                    let previous = self.reads.fetch_add(1, Ordering::SeqCst);
                    if self.fault == SecretReadFault::CloseDuringRead
                        || self.fault == SecretReadFault::RestartCloseDuringRead && previous == 0
                    {
                        let grant = self
                            .shell
                            .state()?
                            .objects
                            .iter()
                            .find(|p| p["local_name"] == "local")
                            .unwrap()["name"]
                            .clone();
                        let reply=self.shell.submit(json!({"kind":"invoke","request":{
                            "identity":{"kind":"object","id":actor(self.shell,"root")},"tool":"access.close.v1",
                            "arguments":{"conduit":{"kind":"Conduit","name":grant}}}}),&MissingExecutor)?;
                        assert_eq!(reply["isError"], false, "{reply}");
                    }
                    if matches!(self.fault, SecretReadFault::AgentToken(_)) {
                        // SEC-009 now prevents making an Agent's secret grant.
                        // Exercise CLT-002 on an already dispatched read by
                        // changing only its sender's family in this test store.
                        let writer = self.shell.writer.lock().unwrap();
                        let mut stored = writer.store.read().unwrap();
                        let consumer = stored
                            .state
                            .objects
                            .iter_mut()
                            .find(|o| o["kind"] == "Resource" && o["name"] == "consumer")
                            .unwrap();
                        consumer["kind"] = json!("Agent");
                        writer.store.write(&stored).unwrap();
                    }
                    let outcome = format!("{}outcome", self.shell.context.meta_prefix);
                    Ok(Execution::Complete(json!({"kind":"result","result":{
                        "content":[],"structuredContent":{"value":self.withheld},"_meta":{outcome:"succeeded"}
                    }})))
                }
                _ => panic!("unexpected store server request"),
            }
        }

        fn builtin_runner(&self, intent: &Value, _: Option<&RunIdentity>) -> Result<Execution> {
            let core = &self.shell.context.core_package;
            let inspect = format!("{core}#inspect-instance.v1");
            let run = format!("{core}#start-instance.v1");
            if intent["operation"] == inspect {
                if self.inspections.fetch_add(1, Ordering::SeqCst) == 0
                    && matches!(
                        self.fault,
                        SecretReadFault::InspectProvider | SecretReadFault::InspectConsumer
                    )
                {
                    fail_writes(self.shell, store::WriteFault::Write, 1);
                }
                return Ok(Execution::SetupReport(
                    json!({"kind":"inspect-instance","instance":intent["inputs"]["instance"],"machine":intent["inputs"]["machine"],"object":intent["inputs"]["object"],"state":"running"}),
                ));
            }
            assert_eq!(intent["operation"], run);
            assert_ne!(intent["subject"], self.store_id);
            self.starts.fetch_add(1, Ordering::SeqCst);
            Ok(Execution::SetupReport(
                json!({"kind":"start-instance","outcome":"succeeded","machine":intent["inputs"]["machine"],"object":intent["inputs"]["object"],"instance":intent["inputs"]["instance"]}),
            ))
        }
    }

    let temp = temporary();
    let shell = open(temp.path());
    shell
        .submit(
            json!({"kind":"first-start","machine":local_machine(BTreeMap::new()).unwrap()}),
            &MissingExecutor,
        )
        .unwrap();
    let root = actor(&shell, "root");
    let registered = shell
        .submit(
            json!({"kind":"invoke","request":{
                "identity":{"kind":"object","id":root},"tool":"management.register.v1",
                "arguments":placement_tests::provider_project()
            }}),
            &MissingExecutor,
        )
        .unwrap();
    assert_eq!(registered["isError"], false);
    let locator = |name| {
        shell
            .state()
            .unwrap()
            .objects
            .iter()
            .find(|object| object["kind"] == "Resource" && object["name"] == name)
            .unwrap()["id"]
            .clone()
    };
    let probe = StoreServer {
        shell: &shell,
        store_id: locator("fixture-secret"),
        discoveries: AtomicUsize::new(0),
        inspections: AtomicUsize::new(0),
        reads: AtomicUsize::new(0),
        starts: AtomicUsize::new(0),
        withheld: if let SecretReadFault::AgentToken(newline) = fault {
            let mut value = shell
                .authority
                .admitted_client_token(
                    &root,
                    &Uuid::new_v4().to_string(),
                    &shell.config.controller_url,
                )
                .unwrap();
            if newline {
                value.push('\n');
            }
            value
        } else {
            format!("withheld-{}", Uuid::new_v4())
        },
        fault,
    };
    let setup = |name: &str| {
        shell.submit(
            json!({"kind":"invoke","request":{
                "identity":{"kind":"object","id":root},"tool":"demo.set-up.v1",
                "arguments":{"object":{"kind":"Resource","name":name}}
            }}),
            &probe,
        )
    };
    let mut transitions = None;
    let replace_source = |value: Value| {
        let writer = shell.writer.lock().unwrap();
        let mut stored = writer.store.read().unwrap();
        let old = std::mem::replace(
            &mut stored
                .state
                .objects
                .iter_mut()
                .find(|o| o["name"] == "consumer")
                .unwrap()["config"]["source"],
            value,
        );
        writer.store.write(&stored).unwrap();
        old
    };
    let restarting = matches!(
        fault,
        SecretReadFault::RestartCloseDuringRead | SecretReadFault::RestartCloseAfterRun
    );
    let source = (restarting || fault == SecretReadFault::InspectConsumer)
        .then(|| replace_source(Value::Null));
    let result = if fault == SecretReadFault::InspectProvider {
        assert_eq!(setup("fixture-provider").unwrap()["isError"], false);
        setup("fixture-provider")
    } else {
        assert_eq!(setup("fixture-secret").unwrap()["isError"], false);
        assert_eq!(probe.inspections.load(Ordering::SeqCst), 0);
        if fault == SecretReadFault::InspectConsumer {
            assert_eq!(setup("consumer").unwrap()["isError"], false);
            replace_source(source.clone().unwrap());
        }
        transitions = Some(shell.trace_all());
        setup("consumer")
    };
    if matches!(
        fault,
        SecretReadFault::RestartCloseDuringRead | SecretReadFault::RestartCloseAfterRun
    ) {
        assert_eq!(result.unwrap()["isError"], false);
        let consumer = locator("consumer");
        let sent = fault == SecretReadFault::RestartCloseAfterRun;
        if !sent {
            replace_source(source.unwrap());
        }
        shell.boot().unwrap();
        let dep = shell
            .submit(
                json!({"kind":"restart-resource","object":probe.store_id}),
                &probe,
            )
            .unwrap();
        assert_eq!(dep["skipped"], true, "{dep}");
        let s = shell.state().unwrap();
        let setup = s
            .invocations
            .iter()
            .find(|v| v["object"] == consumer && v["placement"]["started"] == true)
            .unwrap();
        let restart = json!({"kind":"restart-resource","object":consumer});
        let reply = shell.submit(restart.clone(), &probe).unwrap();
        if sent {
            assert_eq!(reply["outcome"], "succeeded", "{reply}");
            let grant = &s
                .objects
                .iter()
                .find(|p| p["local_name"] == "local")
                .unwrap()["name"];
            let closed = shell
                .submit(
                    json!({"kind":"invoke","request":{
                "identity":{"kind":"object","id":root},"tool":"access.close.v1",
                "arguments":{"conduit":{"kind":"Conduit","name":grant}}}}),
                    &MissingExecutor,
                )
                .unwrap();
            assert_eq!(closed["isError"], false, "{closed}");
        } else {
            assert!(reply.to_string().contains("CON-036"), "{reply}");
        }
        assert_eq!(shell.submit(restart, &probe).unwrap()["skipped"], true);
        assert_eq!(probe.reads.load(Ordering::SeqCst), usize::from(!sent));
        assert_eq!(probe.starts.load(Ordering::SeqCst), 1 + usize::from(sent));
        assert!(
            !serde_json::to_string(shell.state().unwrap().as_ref())
                .unwrap()
                .contains("synthetic-secret")
        );
        let after = shell.state().unwrap();
        let records = &after.records[s.records.len()..];
        let placements = records
            .iter()
            .filter(|r| r["type"] == "access-decision" && r["data"]["placement"].is_string())
            .collect::<Vec<_>>();
        assert_eq!(placements.len(), 1);
        let p = &placements[0]["data"];
        assert_eq!(p["setup"], setup["id"]);
        assert!(p.get("serving").is_none());
        let reads = records
            .iter()
            .filter(|r| {
                r["type"] == "access-decision"
                    && r["data"]["operation"]
                        == format!("{}#get-secret.v1", shell.context.core_package)
            })
            .collect::<Vec<_>>();
        assert_eq!(reads.len(), usize::from(!sent));
        if !sent {
            let read = &reads[0]["data"]["invocation"];
            assert_ne!(setup["id"], p["invocation"]);
            for kind in ["access-decision", "invocation-ended", "request-ended"] {
                let r = records
                    .iter()
                    .find(|r| r["type"] == kind && &r["data"]["invocation"] == read)
                    .unwrap();
                assert_eq!(r["data"]["consumer"], consumer);
                assert_eq!(r["data"]["setup"], setup["id"]);
                assert!(r["data"].get("serving").is_none());
                assert_eq!(r["data"]["caller"], root);
            }
        }
        assert_eq!(
            records.iter().any(|r| r["type"] == "request-ended"
                && r["data"]["placement"] == p["placement"]
                && r["data"]["dispatched"] == false),
            !sent
        );
        assert!(
            !serde_json::to_string(records)
                .unwrap()
                .contains(&probe.withheld)
        );
        assert_memory_equals_disk(&shell);
        return;
    }
    if fault == SecretReadFault::CloseDuringRead {
        let reply = result.unwrap();
        assert!(reply.to_string().contains("CON-036"), "{reply}");
        assert_eq!(probe.reads.load(Ordering::SeqCst), 1);
        assert_eq!(probe.starts.load(Ordering::SeqCst), 0);
        assert!(
            !serde_json::to_string(shell.state().unwrap().as_ref())
                .unwrap()
                .contains("synthetic-secret")
        );
        let s = shell.state().unwrap();
        let consumer = locator("consumer");
        let records = &s.records;
        assert!(
            !serde_json::to_string(records)
                .unwrap()
                .contains(&probe.withheld)
        );
        let placement = records
            .iter()
            .find(|r| {
                r["type"] == "access-decision"
                    && r["data"]["object"] == consumer
                    && r["data"]["placement"].is_string()
                    && r["data"]["operation"] == format!("{}#set-up.v1", shell.context.core_package)
            })
            .unwrap();
        assert!(records.iter().any(|r| r["type"] == "request-ended"
            && r["data"]["operation"] == format!("{}#get-secret.v1", shell.context.core_package)
            && r["data"]["outcome"] == "succeeded"));
        assert!(records.iter().any(|r| r["type"] == "request-ended"
            && r["data"]["placement"] == placement["data"]["placement"]
            && r["data"]["dispatched"] == false));
        assert_memory_equals_disk(&shell);
        return;
    }
    let inspect_fault = matches!(
        fault,
        SecretReadFault::InspectProvider | SecretReadFault::InspectConsumer
    );
    let recover = fault == SecretReadFault::Restart;
    assert_eq!(
        probe.discoveries.load(Ordering::SeqCst),
        usize::from(!inspect_fault)
    );
    let token = matches!(fault, SecretReadFault::AgentToken(_));
    assert_eq!(probe.reads.load(Ordering::SeqCst), usize::from(token));
    assert_eq!(
        probe.starts.load(Ordering::SeqCst),
        usize::from(inspect_fault)
    );
    assert!(
        !serde_json::to_string(shell.state().unwrap().as_ref())
            .unwrap()
            .contains("synthetic-secret")
    );
    let context = shell.context.clone();
    let withheld = probe.withheld.clone();
    let trace = serde_json::to_string(&transitions.as_deref()).unwrap();
    let marker = withheld.trim().rsplit('.').next().unwrap();
    assert!(!marker.is_empty() && !trace.contains(marker));
    let shell = if recover {
        drop(shell);
        Shell::open(temp.path(), context, Config::default()).unwrap()
    } else {
        let result = result.expect("setup must return a final result when a record write fails");
        assert!(!result.to_string().contains(&withheld));
        if inspect_fault {
            assert_record_fault_reply(&shell, &result, "outcome", "unknown");
        }
        if fault == SecretReadFault::DirectorySync {
            assert!(
                result["structuredContent"]["diagnostics"]
                    .as_array()
                    .is_some_and(|diagnostics| {
                        diagnostics.iter().any(|diagnostic| {
                            diagnostic["ruleId"] == "SEC-016"
                                && diagnostic["message"]["text"]
                                    .as_str()
                                    .is_some_and(|message| {
                                        message.contains("the record could be read back")
                                            && message.contains("the write reported a failure")
                                    })
                        })
                    })
            );
        }
        shell
    };
    let state = shell.state().unwrap();
    assert!(
        !serde_json::to_string(state.as_ref())
            .unwrap()
            .contains(&withheld)
    );
    assert_memory_equals_disk(&shell);
    if inspect_fault {
        assert!(
            state
                .records
                .iter()
                .any(|record| record["type"] == "request-ended"
                    && record["data"]["operation"]
                        == format!("{}#set-up.v1", shell.context.core_package)
                    && record["data"]["outcome"] == "unknown")
        );
        return;
    }
    let read = state
        .invocations
        .iter()
        .find(|invocation| {
            invocation["operation"] == format!("{}#get-secret.v1", shell.context.core_package)
        })
        .expect("discovery did not commit");
    // CLT-002 fails the dispatched read. SEC-012 separately makes
    // the dependent launch unavailable.
    assert_eq!(read["state"], if token { "failed" } else { "unavailable" });
    let read_records: Vec<_> = state
        .records
        .iter()
        .filter(|record| record["data"]["invocation"] == read["id"])
        .collect();
    if token {
        let ended: Vec<_> = read_records
            .iter()
            .filter(|r| r["type"] == "request-ended")
            .collect();
        assert_eq!(ended.len(), 1);
        assert_eq!(ended[0]["data"]["ruleId"], "CLT-002");
        assert_eq!(ended[0]["data"]["outcome"], "failed");
        assert!(ended[0]["data"].get("reason").is_none());
        let invocation_ends: Vec<_> = read_records
            .iter()
            .filter(|r| r["type"] == "invocation-ended")
            .collect();
        assert_eq!(invocation_ends.len(), 1);
        assert_eq!(invocation_ends[0]["data"]["outcome"], "failed");
        assert_eq!(invocation_ends[0]["data"]["ruleId"], "CLT-002");
        let kept = serde_json::to_string(&state.records).unwrap();
        for part in withheld.trim().split('.') {
            assert!(!kept.contains(part));
        }
        return;
    }
    let read_back = fault == SecretReadFault::DirectorySync;
    assert_eq!(read_records.len(), if read_back { 3 } else { 2 });
    assert_eq!(read_records[0]["type"], "access-decision");
    if read_back {
        assert_eq!(read_records[0]["data"]["permitted"], true);
        assert_eq!(read_records[1]["type"], "invocation-dispatched");
    } else {
        assert_eq!(read_records[0]["data"]["dispatched"], false);
        assert_eq!(read_records[0]["data"]["reason"], "unavailable");
        assert_eq!(read_records[0]["data"]["ruleId"], "SEC-016");
    }
    let end = read_records.last().unwrap();
    assert_eq!(end["type"], "request-ended");
    assert_eq!(end["data"]["reason"], "unavailable");
    assert_eq!(end["data"]["ruleId"], "SEC-016");
    assert!(state.invocations.iter().any(|invocation| invocation["id"]
        == read["secret_read"]["run"]
        && if recover {
            invocation["state"] == "unknown"
        } else {
            invocation["setup"]["parts"]
                .as_array()
                .unwrap()
                .iter()
                .any(|part| part["name"] == "run" && part["outcome"] == "unavailable")
        }));
}

#[test]
fn a_setup_whose_records_cannot_be_kept_asks_for_no_run() {
    secret_read_record_fault(SecretReadFault::InspectProvider);
}

#[test]
fn a_secret_consumer_inspection_record_fault_stops_before_discovery() {
    secret_read_record_fault(SecretReadFault::InspectConsumer);
}

#[test]
fn a_read_whose_record_cannot_be_kept_ends_unavailable_at_once() {
    secret_read_record_fault(SecretReadFault::Discovery);
}

#[test]
fn an_undispatched_secret_read_ends_unavailable_at_recovery() {
    secret_read_record_fault(SecretReadFault::Restart);
}

#[test]
fn a_failed_secret_discovery_record_does_not_preserve_a_null_restriction() {
    secret_read_record_fault(SecretReadFault::NullRestriction);
}

#[test]
fn a_secret_dispatch_read_back_after_rename_ends_unavailable_under_sec_016() {
    secret_read_record_fault(SecretReadFault::DirectorySync);
}

#[test]
fn sweep_keeps_outside_entries_when_the_store_ancestor_is_replaced() {
    let parent = temporary();
    let directory = parent.path().join("store");
    let store = crate::store_checks::open_store(&directory).unwrap();
    let name = uuid::Uuid::new_v4().to_string();
    let own = directory.join("work").join(&name);
    fs::create_dir_all(&own).unwrap();
    fs::write(own.join("marker"), b"own").unwrap();
    let outside = parent.path().join("outside");
    let protected = outside.join("work").join(&name).join("marker");
    fs::create_dir_all(protected.parent().unwrap()).unwrap();
    fs::write(&protected, b"outside").unwrap();
    fs::rename(&directory, parent.path().join("held-store")).unwrap();
    std::os::unix::fs::symlink(&outside, &directory).unwrap();
    store.sweep_for_test();
    assert!(
        protected.exists(),
        "sweep followed the replaced store ancestor"
    );
    assert_eq!(fs::read(protected).unwrap(), b"outside");
}

#[test]
fn cleanup_keeps_outside_files_when_a_parent_changes_after_its_check() {
    let parent = temporary();
    let directory = parent.path().join("store");
    let store = crate::store_checks::open_store(&directory).unwrap();
    let name = uuid::Uuid::new_v4().to_string();
    let work = directory.join("work");
    fs::create_dir_all(work.join(&name)).unwrap();
    let entry = store
        .cleanup
        .entry("work", std::ffi::OsStr::new(&name))
        .unwrap()
        .unwrap();
    let outside = parent.path().join("outside");
    let protected = outside.join(&name).join("marker");
    fs::create_dir_all(protected.parent().unwrap()).unwrap();
    fs::write(&protected, b"outside").unwrap();
    let result = entry.remove_after_check_for_test(|| {
        fs::rename(&work, directory.join("parked-work")).unwrap();
        std::os::unix::fs::symlink(&outside, &work).unwrap();
    });
    assert!(result.is_err());
    assert_eq!(fs::read(protected).unwrap(), b"outside");
}

#[test]
fn cleanup_keeps_a_replacement_empty_directory_after_its_check() {
    let parent = temporary();
    let store = crate::store_checks::open_store(&parent.path().join("store")).unwrap();
    let name = uuid::Uuid::new_v4().to_string();
    let work = store.directory.join("work");
    let own = work.join(&name);
    fs::create_dir_all(&own).unwrap();
    let live = work.join(uuid::Uuid::new_v4().to_string());
    fs::create_dir(&live).unwrap();
    let entry = store
        .cleanup
        .entry("work", std::ffi::OsStr::new(&name))
        .unwrap()
        .unwrap();
    let result = entry.remove_after_check_for_test(|| {
        fs::rename(&own, work.join("parked-run")).unwrap();
        fs::rename(&live, &own).unwrap();
    });
    assert!(result.is_err());
    assert!(own.is_dir(), "cleanup unlinked the replacement directory");
}

#[test]
fn the_selector_picks_the_test_store() {
    use crate::store::checks::selector;
    assert_eq!(selector(None).unwrap(), crate::StoreKind::Sqlite);
    assert_eq!(
        selector(Some("file".as_ref())).unwrap(),
        crate::StoreKind::File
    );
    assert_eq!(
        selector(Some("sqlite".as_ref())).unwrap(),
        crate::StoreKind::Sqlite
    );
    let error = selector(Some("disk".as_ref())).unwrap_err();
    assert!(error.contains("\"disk\"") && error.contains("file or sqlite"));
    let temp = temporary();
    let shell = open(temp.path());
    assert_absent(&shell);
    shell.submit(first_start_input(), &MissingExecutor).unwrap();
    drop(shell);
    let name = match crate::store_checks::kind() {
        crate::StoreKind::File => crate::store_checks::FILE_STORE,
        crate::StoreKind::Sqlite => crate::store_checks::SQLITE_STORE,
    };
    assert_eq!(
        crate::store_checks::store_file(temp.path()),
        temp.path().join(name)
    );
}

#[test]
fn sqlite_measures_match_the_file_store_and_write_little() {
    use crate::store::backend::{Backend, Marker};
    let temps = [temporary(), temporary()];
    let stores = [Backend::File, Backend::Sqlite]
        .iter()
        .zip(&temps)
        .map(|(backend, temp)| Store::open(temp.path(), *backend, Marker::of(*backend)).unwrap())
        .collect::<Vec<_>>();
    let mut state = State::default();
    let times = BTreeMap::from([("invocation".into(), "2026-12-13T00:00:00Z".into())]);
    let record = |n: usize| json!({"type":"measure-test","data":{"n":n,"text":"r".repeat(200)}});
    for count in [1000, 1001] {
        while state.records.len() < count {
            state.records.push(record(state.records.len()));
        }
        let written = stores
            .iter()
            .map(|store| store.write_state(&state, &times).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(written[0].state_bytes, written[1].state_bytes);
        assert_eq!(
            written[0].state_bytes as u64,
            crate::store_checks::stored_bytes(temps[1].path())
        );
        assert_eq!(written[0].written_bytes, {
            let path = temps[0].path().join(crate::store_checks::FILE_STORE);
            fs::metadata(path).unwrap().len() as usize
        });
        if count == 1001 {
            // One more record writes its row and the counter, not the document.
            assert!(
                written[1].written_bytes * 10 < written[1].state_bytes,
                "{} of {}",
                written[1].written_bytes,
                written[1].state_bytes
            );
        }
    }
}

#[test]
fn a_commit_whose_outcome_is_unknown_stops_the_controller() {
    let temp = temporary();
    let sqlite = Config {
        store: Some(crate::StoreKind::Sqlite),
        ..Config::default()
    };
    let shell = establish(Shell::open(temp.path(), context(), sqlite.clone()).unwrap());
    let before = crate::store_checks::committed_document(temp.path());
    let mark = crate::store_checks::mark(temp.path());
    *shell.writer.lock().unwrap().store.fault.borrow_mut() = Some(store::WriteFault::AtCommit);
    let input = invoke(&shell, "agent-b", "project.file.write.v1", Some("unknown"));
    let error = shell.submit(input.clone(), &Deferred).err().unwrap();
    assert!(
        error.starts_with("store commit outcome unknown: SQLite reported an error from COMMIT (")
            && error.contains("(D-04, D-36); this controller takes no further input and stops")
            && error.contains("SQLite's recovery settles what landed"),
        "{error}"
    );
    assert!(shell.outcome_unknown.is_cancelled());
    // No reply, no record fault and no further commit: every later input is refused.
    assert_eq!(shell.submit(input, &Deferred).err().unwrap(), error);
    assert_eq!(shell.state().err().unwrap(), error);
    assert!(crate::store_checks::unchanged(temp.path(), &mark));
    drop(shell);
    // The next open settles the store; the at-COMMIT fault rolled the commit back.
    let shell = Shell::open(temp.path(), context(), sqlite).unwrap();
    let state = shell.state().unwrap();
    let count = |value: &Value| value.as_array().map_or(0, Vec::len);
    assert_eq!(state.invocations.len(), count(&before["invocations"]));

    // A terminal refusal reaches every outstanding attempt, including unrelated tickets.
    let pending = ["first", "second"].map(|key| {
        let ticket = shell
            .begin(
                invoke(&shell, "agent-b", "project.file.write.v1", Some(key)),
                &Deferred,
            )
            .unwrap();
        assert!(ticket.try_reply().unwrap().is_none());
        ticket
    });
    fail_writes(&shell, store::WriteFault::AtCommit, 1);
    let error = shell
        .complete(
            pending[0].invocation().unwrap(),
            1,
            json!({"kind":"result","result":{"content":[]}}),
            &MissingExecutor,
        )
        .err()
        .unwrap();
    assert!(error.starts_with("store commit outcome unknown"));
    for ticket in pending {
        assert_eq!(ticket.try_reply().unwrap_err(), error);
        assert_eq!(ticket.wait().unwrap_err(), error);
    }
}

// A deferred setup report arrives from the runner after the caller has started waiting.
fn unknown_deferred_setup(explicit: bool, start: bool) {
    use std::sync::mpsc;
    let config = Config {
        store: Some(crate::StoreKind::Sqlite),
        ..Config::default()
    };
    struct Setup(mpsc::Sender<Value>);
    impl Executor for Setup {
        fn builtin_runner(&self, intent: &Value, _: Option<&RunIdentity>) -> Result<Execution> {
            self.0.send(intent.clone()).unwrap();
            Ok(Execution::Deferred)
        }
    }
    let temp = temporary();
    // Step five opens the Pool. Step seven also gives shared a live Instance.
    let shell = Arc::new(establish_steps(
        Shell::open(temp.path(), context(), config).unwrap(),
        if explicit && start { 5 } else { 7 },
    ));
    if !explicit {
        shell.boot().unwrap();
    }
    let (started, waiting) = mpsc::channel();
    let (done, finish) = mpsc::channel();
    let setup = shell.clone();
    let worker = std::thread::spawn(move || {
        let executor = Setup(started);
        let shutdown = tokio_util::sync::CancellationToken::new();
        let result = if explicit {
            setup.submit(json!({"kind":"invoke","request":{"identity":{"kind":"object","id":actor(&setup,"root")},
               "tool":"root-workspace.set-up.v1","arguments":{"object":{"kind":"Resource","name":"shared"}}}}),&executor).map(|_|true)
        } else {
            daemon::set_up_objects(&setup, &executor, None, Some(&shutdown))
        };
        done.send(result).unwrap();
    });
    let intent = waiting
        .recv_timeout(Duration::from_secs(15))
        .expect("setup never deferred");
    let id = intent["invocation"].as_str().unwrap().to_owned();
    let k = &intent["inputs"];
    let mut report = if start {
        json!({"kind":"start-instance","outcome":"failed"})
    } else {
        json!({"kind":"inspect-instance","state":"unknown"})
    };
    assert_eq!(
        intent["operation"],
        format!(
            "{}#{}.v1",
            shell.context.core_package,
            report["kind"].as_str().unwrap()
        )
    );
    for field in ["object", "machine", "instance"] {
        report[field] = k[field].clone();
    }
    fail_writes(&shell, store::WriteFault::AtCommit, 1);
    let error = shell
        .setup_report(&id, report, &MissingExecutor)
        .err()
        .unwrap();
    assert!(error.starts_with("store commit outcome unknown"), "{error}");
    assert_eq!(shell.state().unwrap_err(), error);
    let result = finish
        .recv_timeout(Duration::from_secs(2))
        .expect("setup still waiting after unknown COMMIT");
    assert_eq!(result.unwrap_err(), error);
    worker.join().unwrap();
}

#[test]
fn unknown_deferred_setup_stops_startup() {
    unknown_deferred_setup(false, true);
}

#[test]
fn unknown_deferred_setup_stops_explicit_start_and_inspection() {
    unknown_deferred_setup(true, false);
    unknown_deferred_setup(true, true);
}

#[test]
#[should_panic(expected = "store-checks: the commit read back")]
fn unchanged_commit_detects_wrong_output_times() {
    let temp = temporary();
    let config = Config {
        store: Some(crate::StoreKind::File),
        ..Config::default()
    };
    let shell = Shell::open(temp.path(), context(), config).unwrap();
    shell.submit(first_start_input(), &MissingExecutor).unwrap();
    let path = temp.path().join(crate::store_checks::FILE_STORE);
    let mut wrapper: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(wrapper["output_times"], json!({}));
    wrapper["output_times"] = json!({"test-id":"2026-01-01T00:00:00Z"});
    fs::write(&path, serde_json::to_vec(&wrapper).unwrap()).unwrap();
    shell
        .submit(json!({"kind":"recover"}), &MissingExecutor)
        .unwrap();
    assert_eq!(last_commit_measures(temp.path())["writtenBytes"], 0);
}

// V-11s-b: the parity group. Each scenario runs on both stores at once, with the same inputs
// and evidence, comparing documents, output_times and measures after every step; `writes` is
// not compared on the retry and reopen paths, where only the file store rewrites (SB 5.1).
mod parity {
    use super::*;

    type Seen = Vec<(Value, BTreeMap<String, String>)>;

    struct Pair {
        seal: conduit_controller::feed::Seal,
        temps: [tempfile::TempDir; 2],
        shells: Vec<Shell>,
        seen: Seen,
        measures: usize,
    }

    const TWO_CALLS: &[&str] = &["invoke", "complete", "invoke", "complete"];

    fn parity_pair() -> Pair {
        let temps = [temporary(), temporary()];
        let config = |kind| Config {
            store: Some(kind),
            ..Config::default()
        };
        let mut file =
            Shell::open(temps[0].path(), context(), config(crate::StoreKind::File)).unwrap();
        // Both stores keep one trust domain, so their documents can be compared byte for byte.
        fs::copy(
            temps[0].path().join("authority.json"),
            temps[1].path().join("authority.json"),
        )
        .unwrap();
        let mut sqlite =
            Shell::open(temps[1].path(), context(), config(crate::StoreKind::Sqlite)).unwrap();
        file.output_time = Some(Utc::now());
        sqlite.output_time = file.output_time;
        let mut seal = conduit_controller::feed::Seal([0; 32]);
        getrandom::fill(&mut seal.0).unwrap();
        for shell in [&file, &sqlite] {
            shell.writer.lock().unwrap().store.parity_seal = Some(seal.clone());
        }
        let mut pair = Pair {
            seal,
            temps,
            shells: vec![establish(file), establish(sqlite)],
            seen: Vec::new(),
            measures: 0,
        };
        let fixture = case();
        let expected: Vec<_> = fixture["steps"].as_array().unwrap()[..11]
            .iter()
            .map(|step| step["input"]["kind"].as_str().unwrap())
            .collect();
        pair.compare(&expected, true);
        pair
    }

    impl Pair {
        fn step(
            &mut self,
            expected: &[&str],
            writes: bool,
            mut action: impl FnMut(&mut Shell, &Path),
        ) {
            let now = Utc::now();
            let time = now.to_rfc3339_opts(SecondsFormat::Millis, true);
            let evidence = (0..4)
                .map(|_| evidence("invoke", &time, 256).unwrap())
                .collect::<Vec<_>>();
            for (shell, temp) in self.shells.iter_mut().zip(&self.temps) {
                shell.output_time = Some(now);
                shell
                    .evidence
                    .lock()
                    .unwrap()
                    .extend(evidence.iter().cloned());
                action(shell, temp.path());
            }
            self.compare(expected, writes);
        }
        fn reopen(&mut self) {
            self.shells.clear();
            for temp in &self.temps {
                let shell = open(temp.path());
                shell.writer.lock().unwrap().store.parity_seal = Some(self.seal.clone());
                self.shells.push(shell);
            }
            self.compare(&["recover"], false);
        }
        fn compare(&mut self, expected: &[&str], writes: bool) {
            let read = |path: &Path| {
                let (bytes, times) = crate::store::checks::last_commit(path);
                let lines = fs::read_to_string(path.join("commit-measures.jsonl")).unwrap();
                assert_eq!(lines.lines().count(), self.measures + expected.len());
                let measures: Vec<Value> = lines
                    .lines()
                    .skip(self.measures)
                    .map(|line| serde_json::from_str(line).unwrap())
                    .collect();
                (bytes, times, measures)
            };
            let (file, sqlite) = (read(self.temps[0].path()), read(self.temps[1].path()));
            assert!(file.0 == sqlite.0, "the stores' documents differ");
            assert_eq!(file.1, sqlite.1, "output_times differ");
            for ((a, b), kind) in file.2.iter().zip(&sqlite.2).zip(expected) {
                assert_eq!(a["stateBytes"], b["stateBytes"]);
                if writes {
                    assert_eq!(a["writes"], b["writes"], "{kind}");
                }
                for measure in [a, b] {
                    assert_eq!(measure["input"], *kind);
                    assert_eq!(measure["writes"] == 0, measure["writtenBytes"] == 0);
                }
            }
            self.measures += expected.len();
            self.seen
                .push((serde_json::from_slice(&file.0).unwrap(), file.1));
        }
    }

    fn list_tools(shell: &mut Shell, _: &Path) {
        let root = actor(shell, "root");
        let input = json!({"kind":"list-tools","identity":{"kind":"object","id":root}});
        let reply = shell.submit(input, &MissingExecutor).unwrap();
        assert!(reply["tools"].is_array());
    }

    fn established_pair() -> Seen {
        parity_pair().seen
    }

    fn retained_calls() -> Seen {
        let mut pair = parity_pair();
        pair.step(TWO_CALLS, true, |shell, path| {
            complete_two_retained_calls(shell, path);
        });
        pair.seen
    }

    fn expiry() -> Seen {
        let mut pair = parity_pair();
        pair.step(TWO_CALLS, true, |shell, path| {
            complete_two_retained_calls(shell, path);
            shell.config.max_output_age = Duration::ZERO;
        });
        pair.step(&["list-tools"], true, list_tools);
        pair.seen
    }

    fn write_fault_and_retry() -> Seen {
        let mut pair = parity_pair();
        pair.step(TWO_CALLS, true, |shell, path| {
            complete_two_retained_calls(shell, path);
            shell.config.max_output_age = Duration::ZERO;
        });
        pair.step(&[], false, |shell, _| {
            fail_writes(shell, store::WriteFault::Write, 1);
            let root = actor(shell, "root");
            let input = json!({"kind":"list-tools","identity":{"kind":"object","id":root}});
            let error = shell.commit(input).err().unwrap();
            assert!(
                error.contains("injected state write failure: Write"),
                "{error}"
            );
        });
        pair.step(&["list-tools"], false, list_tools);
        pair.seen
    }

    fn directory_sync_fault() -> Seen {
        let mut pair = parity_pair();
        pair.step(&["invoke"], false, |shell, _| {
            fail_writes(shell, store::WriteFault::DirectorySync, 1);
            let input = invoke(shell, "agent-b", "project.file.write.v1", Some("landed"));
            let reply = shell.submit(input, &MissingExecutor).unwrap();
            assert_record_fault_reply(shell, &reply, "reason", "unavailable");
        });
        pair.step(&["list-tools"], false, list_tools);
        pair.seen
    }

    fn deferred_and_completed() -> Seen {
        let mut pair = parity_pair();
        pair.step(&["invoke", "complete"], true, |shell, _| {
            let input = invoke(shell, "agent-b", "project.file.write.v1", Some("deferred"));
            let ticket = shell.begin(input, &Deferred).unwrap();
            assert!(ticket.try_reply().unwrap().is_none());
            let id = ticket.invocation().unwrap().to_owned();
            let result =
                json!({"kind":"result","result":{"content":[{"type":"text","text":"ok"}]}});
            shell.complete(&id, 1, result, &MissingExecutor).unwrap();
            assert_eq!(ticket.try_reply().unwrap().unwrap()["isError"], false);
        });
        pair.seen
    }

    fn reopen_and_stop() -> Seen {
        let mut pair = parity_pair();
        pair.step(TWO_CALLS, true, |shell, path| {
            complete_two_retained_calls(shell, path);
        });
        pair.reopen();
        pair.step(&["stop"], true, |shell, _| {
            let reply = shell
                .submit(json!({"kind":"stop","means":"token"}), &MissingExecutor)
                .unwrap();
            assert_eq!(reply["stopping"], true);
        });
        pair.step(&["recover"], false, |shell, _| {
            let reply = shell
                .submit(json!({"kind":"recover"}), &MissingExecutor)
                .unwrap();
            assert_eq!(reply["restored"], true);
        });
        pair.seen
    }

    // The store alone, on both kinds: every State member non-empty, then each array grown,
    // moved and cut, each map grown and cut, and a reopen.
    fn every_member() -> Seen {
        use crate::store::backend::{Backend, Marker};
        let temps = [temporary(), temporary()];
        let kinds = [Backend::File, Backend::Sqlite];
        let open = |i: usize| Store::open(temps[i].path(), kinds[i], Marker::of(kinds[i])).unwrap();
        let mut stores = vec![open(0), open(1)];
        let snapshot =
            serde_json::to_value(&fixtures::snapshots(&repository()).unwrap()[0]).unwrap();
        let mut installed = snapshot.clone();
        installed["source"] = json!("installed-archive");
        let at = "2026-12-13T00:00:00.000Z";
        let mut document = json!({
            "stop":"asked","started":true,"instances":{"rows":{},"highWater":null},
            "objects":[{"id":"o-1","kind":"Agent"},{"id":"o-2","kind":"Resource"},
                {"id":"o-core","kind":"Pool","name":"core",
                 "status":{"trustDomain":"fixture.example","epoch":1}}],
            "records":[{"type":"r","n":1},{"type":"r","n":2}],"allocated_ids":["a-1","a-2"],
            "cursor_seal": vec![7u8;32],
            "journals":{"f":{"generation":1,"head":1,"floor":0,"boundary":""}},
            "journal":[{"scope":"f","position":1,"id":"event-1","kind":"pending-added","change":{"action":"p-1"}}],
            "tombstones":{"t-1":{"kind":"Agent"}},"pending_actions":{"p-1":{"kind":"answer"}},
            "sign_in_holds":{"h-1":{"login":"l-1"}},
            "limit_observations":{"o-1":{"newest":{"observedAt":at},"windows":{}}},
            "guard_reports":{"l-1":{"report":{"allow":true},"invocation":"i-1","keptAt":at,"ended":null}},
            "guard_asks":{"l-1":{"invocation":"i-1","started_at":at,"waiters":[]}},
            "guard_no_reports":{"l-2":{"invocation":"i-2","cause":"timeout","ended_at":at}},
            "assignment_usage":{"c-1":{"name":"work","revision":"r-1","consumer":"interface-1",
                "target":"o-1","turns":2,"deadline":at,"used":0,"expired":false}},
            "source_requests":{"access-1":{"access":{"caller":"o-1","fetching":true},
                "provider":null}},
            "bound_targets":{"b-1":{"kind":"Agent"}},"record_gaps":[{"from":1,"to":2}],
            "invocations":[{"id":"i-1","state":"in-progress"},{"id":"i-2","state":"succeeded"}],
            "installed_packages":[{"package":installed,"files":{}}],
            "preinstalled_snapshots":[snapshot]
        });
        let mut times = BTreeMap::from([("i-2".into(), at.into())]);
        let mut seen = Seen::new();
        for round in 0..4 {
            match round {
                1 => {
                    for member in ["objects", "records", "record_gaps", "invocations"] {
                        let first = document[member][0].clone();
                        document[member]
                            .as_array_mut()
                            .unwrap()
                            .push(json!({"copy":first}));
                    }
                    document["journals"]["g"] =
                        json!({"generation":1,"head":1,"floor":0,"boundary":""});
                    document["journal"].as_array_mut().unwrap().push(json!({"scope":"g","position":1,"id":"event-2","kind":"pending-answered","change":{"action":"p-1"}}));
                    document["tombstones"]["t-2"] = json!({"kind":"Pool"});
                    document["assignment_usage"]["c-1"]["used"] = json!(1);
                    document["source_requests"]["access-2"] = json!({
                        "access":{"caller":"o-1","fetching":true},
                        "provider":{"id":"call-1","target":"o-2","operation":"fetch-package.v1"}
                    });
                    times.insert("i-3".into(), at.into());
                }
                2 => {
                    for member in ["objects", "records", "invocations", "journal"] {
                        document[member].as_array_mut().unwrap().rotate_left(1);
                    }
                    document["pending_actions"]["p-1"]["kind"] = json!("dismiss");
                    document["assignment_usage"]["c-1"]["expired"] = json!(true);
                    document["source_requests"]
                        .as_object_mut()
                        .unwrap()
                        .remove("access-1");
                    times.remove("i-2");
                }
                3 => {
                    for member in [
                        "record_gaps",
                        "tombstones",
                        "assignment_usage",
                        "journals",
                        "journal",
                        "cursor_seal",
                        "source_requests",
                    ] {
                        document.as_object_mut().unwrap().remove(member);
                    }
                    document["records"] = json!([]);
                    // An unstarted store cannot retain its first-start core Pool.
                    document["objects"]
                        .as_array_mut()
                        .unwrap()
                        .retain(|object| object["id"] != "o-core");
                    document["started"] = json!(false);
                }
                _ => {}
            }
            let state: State = serde_json::from_value(document.clone()).unwrap();
            let written = stores
                .iter()
                .map(|store| store.write_state(&state, &times).unwrap())
                .collect::<Vec<_>>();
            assert_eq!(written[0].state_bytes, written[1].state_bytes);
            let read = temps
                .iter()
                .map(|temp| crate::store_checks::committed_document(temp.path()))
                .collect::<Vec<_>>();
            assert!(
                read[0] == read[1],
                "round {round}: the stores' documents differ"
            );
            for store in &stores {
                let stored = store.read().unwrap();
                assert!(stored.state == state && stored.output_times == times);
            }
            seen.push((read[0].clone(), times.clone()));
            if round == 2 {
                stores.clear();
                stores.extend([open(0), open(1)]);
            }
        }
        seen
    }

    #[test]
    fn parity_established() {
        established_pair();
    }
    #[test]
    fn parity_retained_calls() {
        retained_calls();
    }
    #[test]
    fn parity_expiry() {
        expiry();
    }
    #[test]
    fn parity_write_fault_and_retry() {
        write_fault_and_retry();
    }
    #[test]
    fn parity_directory_sync_fault() {
        directory_sync_fault();
    }
    #[test]
    fn parity_deferred_and_completed() {
        deferred_and_completed();
    }
    #[test]
    fn parity_reopen_and_stop() {
        reopen_and_stop();
    }
    #[test]
    fn parity_every_member() {
        every_member();
    }

    /// Every member of State, by its serialized name, from its derived Deserialize.
    fn state_members() -> &'static [&'static str] {
        use serde::de::{self, Deserializer, Visitor};
        struct Probe<'a>(&'a mut &'static [&'static str]);
        impl<'de> Deserializer<'de> for Probe<'_> {
            type Error = de::value::Error;
            fn deserialize_any<V: Visitor<'de>>(
                self,
                _: V,
            ) -> std::result::Result<V::Value, Self::Error> {
                Err(de::Error::custom("not a struct"))
            }
            fn deserialize_struct<V: Visitor<'de>>(
                self,
                _: &'static str,
                fields: &'static [&'static str],
                _: V,
            ) -> std::result::Result<V::Value, Self::Error> {
                *self.0 = fields;
                Err(de::Error::custom("probed"))
            }
            serde::forward_to_deserialize_any! {
                bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes
                byte_buf option unit unit_struct newtype_struct seq tuple tuple_struct map enum
                identifier ignored_any
            }
        }
        let mut fields: &'static [&'static str] = &[];
        let _ = <State as serde::Deserialize>::deserialize(Probe(&mut fields));
        fields
    }

    #[test]
    fn the_parity_group_covers_every_state_field() {
        let scenarios: [fn() -> Seen; 8] = [
            established_pair,
            retained_calls,
            expiry,
            write_fault_and_retry,
            directory_sync_fault,
            deferred_and_completed,
            reopen_and_stop,
            every_member,
        ];
        let seen: Seen = scenarios.iter().flat_map(|scenario| scenario()).collect();
        let filled = |value: &Value| match value {
            Value::Null => false,
            Value::Bool(value) => *value,
            Value::Array(items) => !items.is_empty(),
            Value::Object(members) => !members.is_empty(),
            Value::String(text) => !text.is_empty(),
            Value::Number(_) => true,
        };
        let members = state_members();
        assert!(members.len() >= 17, "{members:?}");
        for member in members {
            assert!(
                seen.iter()
                    .any(|(document, _)| document.get(*member).is_some_and(filled)),
                "no parity scenario fills State member {member}"
            );
        }
        assert!(seen.iter().any(|(_, times)| !times.is_empty()));
    }
}

#[test]
fn lower_lease_epoch_is_reported_once() {
    let temp = temporary();
    let shell = Arc::new(open(&temp.path().join("store")));
    shell
        .submit(
            json!({"kind":"first-start","machine":local_machine(BTreeMap::new()).unwrap()}),
            &MissingExecutor,
        )
        .unwrap();
    let runner = crate::runner::Runner::for_test(&shell, "no-guard".into()).unwrap();
    runner.test_epoch("lease", 2).unwrap();
    for _ in 0..4 {
        assert!(!runner.test_renewal(1, 1, true));
    }
    let state = shell.state().unwrap();
    let mut refused = state
        .records
        .iter()
        .filter(|r| r["type"] == "refuse-lower-epoch");
    assert_eq!(
        refused.next().unwrap()["data"],
        json!({"kind":"lease","received":1,"highest":2})
    );
    assert!(refused.next().is_none());
}

#[test]
fn epoch_fences_both_kinds_and_is_durable_without_renewal_commits() {
    let temp = temporary();
    let path = temp.path().join("store");
    let shell = Arc::new(open(&path));
    let first = json!({"kind":"first-start","machine":local_machine(BTreeMap::new()).unwrap()});
    shell.submit(first.clone(), &MissingExecutor).unwrap();
    shell.submit(first.clone(), &MissingExecutor).unwrap();
    let mut other = first;
    other["epoch"] = json!(2);
    assert!(
        shell
            .submit(other, &MissingExecutor)
            .unwrap_err()
            .contains("FST-007")
    );
    let state = shell.state().unwrap();
    assert_eq!(state.core_status().unwrap()["epoch"], 1);
    assert!(!state.records.is_empty() && state.records.iter().all(|r| r["epoch"] == 1));
    let before = crate::store_checks::mark(&path);
    let runner = crate::runner::Runner::for_test(&shell, "no-guard".into()).unwrap();
    assert!(crate::store_checks::unchanged(&path, &before));
    runner.test_epoch("lease", 2).unwrap();
    assert!(
        runner
            .test_epoch("lease", 1)
            .unwrap_err()
            .contains("MCH-036")
    );
    let inspect = json!({"epoch":1,"operation":"test#inspect-instance.v1","subject":"test"});
    assert!(
        matches!(runner.builtin_runner(&inspect,None),Err(reason) if reason.contains("MCH-036"))
    );
    assert_eq!(runner.running_count(), 0);
    let export = shell
        .submit(json!({"kind":"export-records"}), &MissingExecutor)
        .unwrap();
    let refused = export["records"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["type"] == "refuse-lower-epoch")
        .collect::<Vec<_>>();
    assert_eq!(refused.len(), 2);
    for (record, kind) in refused.iter().zip(["lease", "instruction"]) {
        assert_eq!(
            record["data"],
            json!({"kind":kind,"received":1,"highest":2})
        );
        assert_eq!(record["epoch"], 1);
    }
    fail_writes(&shell, store::WriteFault::Write, 2);
    assert!(runner.cancel(&json!({"epoch":1})).is_err());
    assert!(runner.diagnostics().iter().any(|s| s.contains("MCH-036")
        && s.contains("epoch 1")
        && s.contains("epoch 2")
        && s.contains("could not be committed")));
    drop(runner);
    assert!(crate::runner::Runner::for_test(&shell, "no-guard".into()).is_err());
}

// Reproduce an earlier store whose registration records are already gone.
// Only the fixture writer changes history. No controller request authorizes this.
fn without_registration_history(shell: &Shell, before: &str) {
    let writer = shell.writer.lock().unwrap();
    let mut stored = writer.store.read().unwrap();
    let mut removed = vec![];
    let cutoff = chrono::DateTime::parse_from_rfc3339(before).unwrap();
    stored.state.records.retain(|r| {
        let keep =
            chrono::DateTime::parse_from_rfc3339(r["time"].as_str().unwrap()).unwrap() >= cutoff;
        if !keep {
            removed.push(json!({"id":r["id"],"source":r["source"]}));
        }
        keep
    });
    assert!(!removed.is_empty());
    stored
        .state
        .record_gaps
        .push(json!({"cause":"purged","before":before,"records":removed}));
    writer.store.write(&stored).unwrap();
}

#[test]
fn machine_reports_survive_reopen_without_upgrading_old_stores_or_grants() {
    use conduit_controller::{Evidence, machines};
    let temp = temporary();
    let path = temp.path();
    let shell = open(path);
    let labels = json!({"kubernetes.io/hostname":"work.example","kubernetes.io/os":"darwin","kubernetes.io/arch":"arm64","example.org/extra":"kept"});
    shell.submit(json!({"kind":"first-start","machine":{"hostname":"work.example","labels":labels,"state":"reachable"}}),&MissingExecutor).unwrap();
    let local = actor(&shell, "local");
    let root = actor(&shell, "root");
    let invoke = |tool: &str, args: Value| json!({"kind":"invoke","request":{"identity":{"kind":"object","id":root},"tool":tool,"arguments":args}});
    let result=shell.submit(invoke("management.register.v1",json!({"documents":[{"apiVersion":"github.com/shrav-k/conduit/v0","kind":"Machine","metadata":{"name":"other"},"from":format!("{}#computer",shell.context.core_package),"platform":"linux/arm64"}]})),&MissingExecutor).unwrap();
    assert_eq!(result["isError"], false);
    let other = actor(&shell, "other");
    let marker = crate::store_checks::marker(path);
    // Recreate a pre-report document at the current version with the old first-start status.
    let original = {
        let w = shell.writer.lock().unwrap();
        let mut stored = w.store.read().unwrap();
        let state = &mut stored.state;
        state.machine_reports.clear();
        state.objects.iter_mut().find(|o| o["id"] == local).unwrap()["status"] =
            json!({"hostname":"work.example","labels":labels});
        for r in &mut state.records {
            r["data"].as_object_mut().unwrap().remove("check");
        }
        w.store.write(&stored).unwrap();
        stored.state
    };
    drop(shell);
    assert!(
        crate::store_checks::committed_document(path)
            .get("machine_reports")
            .is_none()
    );
    let before = crate::store_checks::last_commit(path);
    let shell = open(path);
    assert_eq!(*shell.state().unwrap(), original);
    assert_eq!(crate::store_checks::last_commit(path), before);
    assert_eq!(crate::store_checks::marker(path), marker);
    let view = shell
        .submit(
            invoke(
                "management.inspect.v1",
                json!({"object":{"kind":"Machine","name":"local"}}),
            ),
            &MissingExecutor,
        )
        .unwrap();
    assert_eq!(
        view["structuredContent"]["status"]["facts"]["hostname"],
        "work.example"
    );
    assert!(view["structuredContent"]["status"].get("labels").is_none());
    let status = &view["structuredContent"]["status"];
    let facts = &status["facts"];
    assert_eq!(
        facts,
        &json!({"hostname":"work.example","os":"darwin","arch":"arm64"})
    );
    let original_time = &original
        .records
        .iter()
        .find(|r| r["data"]["target"] == local && r["data"]["cause"] == "first-start")
        .unwrap()["time"];
    for key in ["hostname", "os", "arch"] {
        let condition = status["conditions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["type"] == format!("machine-{key}"))
            .unwrap();
        assert_eq!(condition["source"], "urn:conduit:first-start");
        assert_eq!(&condition["lastHeartbeatTime"], original_time);
    }
    let purge = shell
        .submit(
            invoke(
                "management.purge.v1",
                json!({"before":"9999-01-01T00:00:00Z"}),
            ),
            &MissingExecutor,
        )
        .unwrap();
    assert_eq!(
        purge["structuredContent"]["diagnostics"][0]["ruleId"],
        "CNF-010"
    );
    without_registration_history(&shell, "9999-01-01T00:00:00Z");
    assert!(
        !shell
            .state()
            .unwrap()
            .records
            .iter()
            .any(|r| r["data"]["cause"] == "first-start")
    );
    drop(shell);
    let shell = open(path);
    let again = shell
        .submit(
            invoke(
                "management.inspect.v1",
                json!({"object":{"kind":"Machine","name":"local"}}),
            ),
            &MissingExecutor,
        )
        .unwrap();
    let after = &again["structuredContent"]["status"];
    assert_eq!(&after["facts"], facts);
    assert_eq!(after["conditions"], status["conditions"]);
    let saved = crate::store_checks::committed_document(path);
    assert_eq!(
        saved["machine_reports"][&local]["legacy"],
        json!({"hostname":"work.example","labels":labels})
    );
    let ev = Evidence {
        state_bytes: None,
        time: "2026-12-01T12:00:00Z".into(),
        ids: vec!["00000000-0000-4000-b13b-000000000177".into()],
        revisions: vec![],
        suffixes: vec![],
    };
    let ticket = {
        let w = shell.writer.lock().unwrap();
        let mut stored = w.store.read().unwrap();
        let issued = machines::request_machine_observation(&stored.state, &other, &ev);
        assert_eq!(issued.reply["provider"], local);
        stored.state = issued.state;
        w.store.write(&stored).unwrap();
        serde_json::from_value(issued.reply["observation"].clone()).unwrap()
    };
    drop(shell);
    let shell = open(path);
    let accepted = {
        let w = shell.writer.lock().unwrap();
        let mut stored = w.store.read().unwrap();
        let facts = [machines::Fact {
            name: "runtimeIdentity".into(),
            observed_at: ev.time.clone(),
            value: json!("withheld-runtime"),
        }];
        let t =
            machines::machine_report(&stored.state, &ticket, &local, &facts, &ev, &shell.context);
        assert_eq!(t.reply["accepted"], true);
        let previous = stored.state;
        stored.state = t.state;
        *w.store.fault.borrow_mut() = Some(store::WriteFault::Write);
        assert!(w.store.write(&stored).is_err());
        assert_eq!(w.store.read().unwrap().state, previous);
        w.store.write(&stored).unwrap();
        stored.state
    };
    drop(shell);
    let shell = open(path);
    let state = shell.state().unwrap();
    assert_eq!(*state, accepted);
    assert_eq!(state.objects, original.objects);
    assert_eq!(crate::store_checks::marker(path), marker);
    let replay = machines::machine_report(&state, &ticket, &local, &[], &ev, &shell.context);
    assert_eq!(replay.reply["accepted"], false);
    assert_eq!(replay.state, *state);
    let result = shell
        .submit(
            invoke(
                "management.inspect.v1",
                json!({"object":{"kind":"Machine","name":"other"}}),
            ),
            &MissingExecutor,
        )
        .unwrap();
    assert_eq!(result["structuredContent"]["status"]["available"], false);
    assert!(!result.to_string().contains("withheld-runtime"));
    let records = shell
        .submit(json!({"kind":"export-records"}), &MissingExecutor)
        .unwrap();
    assert!(!records.to_string().contains("withheld-runtime"));
}

// V-18f §3.1.1–2 extends REC-009 to a change with no Fleet. Only the
// opaque event ID comes from the writer. Predict the entire controller row.
pub(crate) fn expect_controller_event(
    before: &State,
    after: &State,
    kind: &str,
    change: Value,
) -> State {
    let mut expected = before.clone();
    let head = &mut expected.journals.get_mut("").unwrap().head;
    *head += 1;
    let id = &after.journal.last().unwrap().id;
    assert_eq!(Uuid::parse_str(id).unwrap().get_version_num(), 4);
    assert!(before.journal.iter().all(|entry| entry.id != *id));
    let mut row = json!({"scope":"","position":*head,"id":id,"kind":kind,"change":change});
    if kind == "record" {
        row["record"] = change["record"].clone();
    }
    expected.journal.push(serde_json::from_value(row).unwrap());
    expected
}

mod machine_history {
    use super::*;
    use conduit_controller::{Evidence, machines};

    const REGISTERED: &str = "2026-11-21T12:00:00Z";

    fn at(n: u8) -> String {
        format!("2026-12-01T12:00:{n:02}Z")
    }

    fn call(shell: &Shell, time: &str, tool: &str, arguments: Value) -> Value {
        shell
            .evidence
            .lock()
            .unwrap()
            .push_back(evidence("invoke", time, 64).unwrap());
        let reply = shell.submit(json!({"kind":"invoke","request":{
            "identity":{"kind":"object","id":actor(shell,"root")},"tool":tool,"arguments":arguments
        }}),&MissingExecutor).unwrap();
        assert_eq!(
            reply["isError"], false,
            "{}",
            reply["structuredContent"]["diagnostics"]
        );
        reply["structuredContent"].clone()
    }

    fn register(shell: &Shell, time: &str) -> String {
        call(
            shell,
            time,
            "management.register.v1",
            json!({"documents":[{
                "apiVersion":"github.com/shrav-k/conduit/v0","kind":"Machine",
                "metadata":{"name":"other"},"from":format!("{}#computer",shell.context.core_package),
                "platform":"linux/arm64"
            }]}),
        );
        actor(shell, "other")
    }

    fn start(path: &Path) -> Shell {
        let shell = open(path);
        shell
            .evidence
            .lock()
            .unwrap()
            .push_back(evidence("first-start", REGISTERED, 30).unwrap());
        shell.submit(json!({"kind":"first-start","machine":{
            "hostname":"work.example","state":"reachable","labels":{
                "kubernetes.io/hostname":"work.example","kubernetes.io/os":"darwin","kubernetes.io/arch":"arm64"
            }
        }}),&MissingExecutor).unwrap();
        register(&shell, REGISTERED);
        shell
    }

    #[test]
    fn repeated_start_refreshes_only_controller_observations_across_reopen() {
        let temp = temporary();
        let start_with = |shell: &Shell, n: u8, host: &str, os: &str, version: Option<&str>| {
            let mut machine = json!({"hostname":host,"state":"reachable","labels":{
                "kubernetes.io/hostname":host,"kubernetes.io/os":os,"kubernetes.io/arch":"arm64",
                "example.org/extra":host
            }});
            if let Some(version) = version {
                machine["conduitdVersion"] = json!(version);
            }
            let input = if n == 1 {
                evidence("first-start", &at(n), 30).unwrap()
            } else {
                json!({"time":at(n),"ids":[]})
            };
            shell.evidence.lock().unwrap().push_back(input);
            let reply = shell
                .submit(
                    json!({"kind":"first-start","machine":machine}),
                    &MissingExecutor,
                )
                .unwrap();
            assert_eq!(reply, json!({"started":n == 1}));
        };
        let shell = open(temp.path());
        start_with(&shell, 1, "old.example", "darwin", Some("0.1.0"));
        let id = actor(&shell, "local");
        let before = shell.state().unwrap();
        let marker = crate::store_checks::marker(temp.path());
        drop(shell);

        let shell = open(temp.path());
        start_with(&shell, 2, "new.example", "linux", Some("0.2.0"));
        drop(shell);
        let shell = open(temp.path());
        let mut after = (*shell.state().unwrap()).clone();
        let report = serde_json::to_value(&after.machine_reports[&id]).unwrap();
        let original = serde_json::to_value(&before.machine_reports[&id]).unwrap();
        assert_eq!(report["legacy"], original["legacy"]);
        assert_eq!(
            report["legacy"]["labels"]["example.org/extra"],
            "old.example"
        );
        after
            .machine_reports
            .insert(id.clone(), before.machine_reports[&id].clone());
        // V-18f §3.1.1–2 requires the changed Machine status in controller history.
        let expected = expect_controller_event(
            &before,
            &after,
            "machine-status",
            json!({"machine":id,"source":"controller","time":at(2)}),
        );
        assert_eq!(after, expected);
        assert_eq!(crate::store_checks::marker(temp.path()), marker);
        let inspect = |shell: &Shell, n| {
            call(
                shell,
                &at(n),
                "management.inspect.v1",
                json!({"object":{"kind":"Machine","name":"local"}}),
            )["status"]
                .clone()
        };
        let status = inspect(&shell, 3);
        assert_eq!(status["facts"]["conduitdVersion"], "0.2.0");
        assert_eq!(status["facts"]["hostname"], "new.example");
        assert_eq!(status["facts"]["os"], "linux");
        assert_eq!(status["available"], false);
        let conditions = status["conditions"].as_array().unwrap();
        let version = conditions
            .iter()
            .find(|v| v["type"] == "machine-conduitd-version")
            .unwrap();
        assert_eq!(version["lastHeartbeatTime"], at(2));
        assert_eq!(version["lastTransitionTime"], at(1));
        assert_eq!(version["source"], "urn:conduit:first-start");
        let mismatch = conditions
            .iter()
            .find(|v| v["type"] == "machine-platform-mismatch")
            .unwrap();
        assert_eq!(
            mismatch["message"],
            "The provider reports linux/arm64 but the Machine declares darwin/arm64."
        );
        assert_eq!(mismatch["lastTransitionTime"], at(2));

        start_with(&shell, 4, "new.example", "darwin", None);
        drop(shell);
        let shell = open(temp.path());
        let recovered = inspect(&shell, 5);
        assert_eq!(recovered["available"], true);
        assert!(recovered["facts"].get("conduitdVersion").is_none());
        let conditions = recovered["conditions"].as_array().unwrap();
        assert!(
            !conditions
                .iter()
                .any(|v| v["type"] == "machine-platform-mismatch")
        );
        let version = conditions
            .iter()
            .find(|v| v["type"] == "machine-conduitd-version")
            .unwrap();
        assert_eq!(version["status"], "unknown");
        assert_eq!(version["lastHeartbeatTime"], at(2));
        assert_eq!(version["lastTransitionTime"], at(4));
        assert_eq!(actor(&shell, "local"), id);
    }

    fn reachability(shell: &Shell, n: u8) -> Value {
        let view = call(
            shell,
            &at(n),
            "management.inspect.v1",
            json!({"object":{"kind":"Machine","name":"other"}}),
        );
        assert!(!view.to_string().contains("never-public.example"));
        view["status"]["conditions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["type"] == "machine-reachable")
            .unwrap()
            .clone()
    }

    fn clock(n: u8) -> Evidence {
        Evidence {
            state_bytes: None,
            time: at(n),
            ids: vec![Uuid::new_v4().to_string()],
            revisions: vec![],
            suffixes: vec![],
        }
    }

    fn issue(shell: &Shell, n: u8) -> machines::Ticket {
        let id = actor(shell, "other");
        let w = shell.writer.lock().unwrap();
        let mut stored = w.store.read().unwrap();
        let t = machines::request_machine_observation(&stored.state, &id, &clock(n));
        stored.state = t.state;
        w.store.write(&stored).unwrap();
        serde_json::from_value(t.reply["observation"].clone()).unwrap()
    }

    fn supply(shell: &Shell, n: u8, name: &str, value: Value) {
        let ticket = issue(shell, n);
        let provider = actor(shell, "local");
        let w = shell.writer.lock().unwrap();
        let stored = w.store.read().unwrap();
        let facts = [machines::Fact {
            name: name.into(),
            value,
            observed_at: at(n),
        }];
        let mut t = machines::machine_report(
            &stored.state,
            &ticket,
            &provider,
            &facts,
            &clock(n + 1),
            &shell.context,
        );
        assert_eq!(t.reply, json!({"accepted":true}));
        w.store.commit_state(&mut t, &stored.output_times).unwrap();
        assert_eq!(t.state, w.store.read().unwrap().state);
        let entry = t.state.journal.last().unwrap();
        assert_eq!(entry.kind, "machine-status");
        assert_eq!(entry.change["machine"], ticket.machine);
        assert_eq!(entry.change["time"], at(n));
    }

    fn check_unknown(shell: &Shell, n: u8) {
        let c = reachability(shell, n);
        assert_eq!(c["status"], "unknown");
        assert!(c.get("lastHeartbeatTime").is_none());
        assert_eq!(c["lastTransitionTime"], REGISTERED);
    }

    #[test]
    fn partial_first_report_preserves_unknown_until_reachability_changes() {
        let temp = temporary();
        let shell = start(temp.path());
        check_unknown(&shell, 3);
        supply(&shell, 6, "hostname", json!("never-public.example"));
        check_unknown(&shell, 8);
        drop(shell);
        let shell = open(temp.path());
        check_unknown(&shell, 9);
        for (n, value, transition) in [(10, false, 10), (13, false, 10), (16, true, 16)] {
            supply(&shell, n, "reachable", json!(value));
            let c = reachability(&shell, n + 2);
            assert_eq!(c["status"], value.to_string());
            assert_eq!(c["lastTransitionTime"], at(transition));
            assert_eq!(c["lastHeartbeatTime"], at(n));
        }
        supply(&shell, 19, "hostname", json!("never-public.example"));
        supply(&shell, 21, "hostname", json!("never-public.example"));
        drop(shell);
        let shell = open(temp.path());
        let c = reachability(&shell, 23);
        assert_eq!(c["status"], "unknown");
        assert_eq!(c["lastTransitionTime"], at(20));
        assert_eq!(c["lastHeartbeatTime"], at(16));
    }

    #[test]
    fn purge_without_report_preserves_unknown_across_reads_and_reopen() {
        let temp = temporary();
        let shell = start(temp.path());
        check_unknown(&shell, 3);
        without_registration_history(&shell, "2026-11-30T12:00:00Z");
        assert!(
            !shell
                .state()
                .unwrap()
                .records
                .iter()
                .any(|r| r["time"] == REGISTERED)
        );
        check_unknown(&shell, 11);
        check_unknown(&shell, 12);
        drop(shell);
        let shell = open(temp.path());
        check_unknown(&shell, 13);
        supply(&shell, 14, "reachable", json!(true));
        let c = reachability(&shell, 16);
        assert_eq!(c["status"], "true");
        assert_eq!(c["lastTransitionTime"], at(14));
        assert_eq!(c["lastHeartbeatTime"], at(14));
    }

    #[test]
    fn final_removal_forgets_the_report_but_never_reuses_its_ids() {
        let temp = temporary();
        let shell = start(temp.path());
        supply(&shell, 6, "hostname", json!("never-public.example"));
        let ticket = issue(&shell, 8);
        let old = &ticket.machine;
        let ledger = shell.state().unwrap().allocated_ids.clone();
        assert!(ledger.contains(old) && ledger.contains(&ticket.id));
        call(
            &shell,
            &at(9),
            "management.retire.v1",
            json!({"object":{"kind":"Machine","name":"other"}}),
        );
        drop(shell);
        let shell = open(temp.path());
        let state = shell.state().unwrap();
        assert!(state.objects.iter().all(|o| o["id"] != *old));
        assert!(!state.machine_reports.contains_key(old));
        assert!(ledger.is_subset(&state.allocated_ids));
        assert!(
            state
                .records
                .iter()
                .any(|r| r["data"]["action"] == "removed" && r["data"]["target"] == *old)
        );
        let stone = state
            .tombstones
            .values()
            .find(|s| s["object"]["id"] == *old)
            .unwrap();
        call(&shell, &at(10), "access.lift.v1", json!({"id":stone["id"]}));
        let new = register(&shell, &at(11));
        assert_ne!(&new, old);
        let state = shell.state().unwrap();
        let late = machines::machine_report(
            &state,
            &ticket,
            &actor(&shell, "local"),
            &[],
            &clock(12),
            &shell.context,
        );
        assert_eq!(late.reply["diagnostics"][0]["ruleId"], "MCH-021");
        assert_eq!(late.state, *state);
        assert_eq!(reachability(&shell, 13)["lastTransitionTime"], at(11));
    }
}

fn first_start_input() -> Value {
    let mut input = case()["steps"][0]["input"].clone();
    input.as_object_mut().unwrap().remove("trustDomain");
    input
}

fn assert_absent(shell: &Shell) {
    let dir = &shell.directory;
    assert!(!store::exists(dir));
    assert!(!dir.join(crate::store_checks::FILE_STORE).exists());
    assert!(!dir.join(crate::store_checks::SQLITE_STORE).exists());
    assert!(store::read_committed_document(dir).is_err());
    assert!(*shell.state().unwrap() == State::default());
    assert!(!dir.join("commit-measures.jsonl").exists());
    for entry in [
        "clients",
        "client-tokens",
        ROOT_CLIENT_ID_FILE,
        "objects",
        "packages",
        "runs",
    ] {
        assert!(!dir.join(entry).exists(), "unexpected {entry}");
    }
    let writer = shell.writer.lock().unwrap();
    assert!(writer.open_micros.is_some());
    assert!(writer.held_records.is_empty());
}

#[test]
fn opening_without_a_commit_preserves_absence_and_the_signing_domain() {
    let temp = temporary();
    let dir = temp.path().join("store");
    let role = temp.path().join("config");
    let open_role = || Shell::open_with_role(&dir, context(), Config::default(), Some(&role));
    let shell = open_role().unwrap();
    assert_absent(&shell);
    assert_eq!(state_write_calls(&shell), 0);
    assert!(!role.exists());
    assert_eq!(
        open_role().err().unwrap(),
        "store already has an active shell"
    );
    let domain = shell.authority.trust_domain().to_owned();
    drop(shell);
    let sidecar = dir.join(format!("{}-wal", crate::store_checks::SQLITE_STORE));
    fs::write(&sidecar, []).unwrap();
    let shell = open_role().unwrap();
    assert_absent(&shell);
    assert_eq!(state_write_calls(&shell), 0);
    assert_eq!(shell.authority.trust_domain(), domain);
    assert!(!role.exists());
    fs::remove_file(sidecar).unwrap();

    // A higher epoch accepted between open and the first commit still wins.
    let mut fence = machine::Fence::new(&role, &domain).unwrap();
    fence.accept(2).unwrap();
    let error = shell
        .submit(first_start_input(), &MissingExecutor)
        .unwrap_err();
    assert!(error.contains("MCH-036"), "{error}");
    assert_absent(&shell);
    assert_eq!(state_write_calls(&shell), 0);
}

#[test]
fn only_a_valid_first_start_can_create_the_store() {
    let temp = temporary();
    let shell = open(temp.path());
    let guard = format!(
        "{} holds no committed store; only first-start can create it (D-33); nothing was committed; move the directory aside and run conduitd controller init",
        shell.directory.display()
    );
    let executor = &MissingExecutor;
    for error in [
        shell.commit(json!({"kind":"recover"})).err(),
        shell.submit(json!({"kind":"invoke"}), executor).err(),
        shell
            .begin(json!({"kind":"install-archive"}), executor)
            .err(),
        shell.complete("missing", 1, json!({}), executor).err(),
        shell.setup_report("missing", json!({}), executor).err(),
        shell.issue_client_token("root").err(),
        shell.state_directory("missing").err(),
        shell.submit(json!({"kind":"recover"}), executor).err(),
        shell.materialize_identity(&json!({})).err(),
        shell.materialize_provider_identity(&json!({})).err(),
    ] {
        assert_eq!(error.as_deref(), Some(guard.as_str()));
    }
    for (field, bad, reason) in [
        ("trustDomain", json!("other.example"), "FST-007"),
        ("epoch", json!(2), "FST-007"),
        ("hostname", json!(""), "MCH-021"),
        ("platform", json!("linux/amd64"), "OBJ-029"),
    ] {
        let mut input = first_start_input();
        if field == "hostname" || field == "platform" {
            input["machine"][field] = bad;
        } else {
            input[field] = bad;
        }
        let error = shell.submit(input, executor).unwrap_err();
        assert!(error.contains(reason) && error.contains(&guard), "{error}");
    }
    assert_absent(&shell);
    assert_eq!(state_write_calls(&shell), 0);
    assert_first_commit(&shell);
}

fn assert_first_commit(shell: &Shell) {
    let dir = &shell.directory;
    let before = state_write_calls(shell);
    let input = first_start_input();
    shell
        .evidence
        .lock()
        .unwrap()
        .push_back(input["evidence"].clone());
    let reply = shell.submit(input.clone(), &MissingExecutor).unwrap();
    assert_eq!(reply["started"], true);
    assert_eq!(state_write_calls(shell), before + 1);
    let expected = crate::store_checks::selected().1;
    assert_eq!(
        crate::store_checks::marker(dir),
        (expected.format, expected.epoch)
    );
    let stored = crate::store_checks::committed(dir);
    assert!(stored.output_times.is_empty());
    let state = stored.state;
    assert!(state.started && *shell.state().unwrap() == state);
    assert_eq!(
        state.core_status().unwrap()["trustDomain"],
        shell.authority.trust_domain()
    );
    assert_eq!(state.core_status().unwrap()["epoch"], 1);
    assert_eq!(state.objects.len(), 10);
    assert!(state.objects.iter().all(|o| o["state"] == "ready"));
    assert_eq!(
        state.objects.iter().filter(|o| o["open"] == true).count(),
        4
    );
    assert_eq!(state.records.len(), 20);
    assert!(state.records.iter().all(|r| r["epoch"] == 1));
    let measure = last_commit_measures(dir);
    assert_eq!(measure["input"], "first-start");
    assert_eq!(measure["writes"], 1);
    assert!(measure["openMicros"].is_u64());
    assert_eq!(
        fs::read_to_string(dir.join("commit-measures.jsonl"))
            .unwrap()
            .lines()
            .count(),
        1
    );
    assert_repeated_start(shell, input, &state);
    assert!(last_commit_measures(dir).get("openMicros").is_none());
}

fn assert_repeated_start(shell: &Shell, input: Value, image: &State) {
    // Replay the original observation. A later time refreshes Machine heartbeats.
    let time = &image.records[0]["time"];
    shell
        .evidence
        .lock()
        .unwrap()
        .push_back(json!({"time":time,"ids":[]}));
    assert_eq!(
        shell.submit(input, &MissingExecutor).unwrap()["started"],
        false
    );
    assert!(crate::store_checks::committed(&shell.directory).state == *image);
    assert!(*shell.state().unwrap() == *image);
}

#[test]
fn creation_faults_retry_only_when_no_image_landed() {
    use store::WriteFault::*;
    for fault in [Write, FileSync, Rename, DirectorySync, AtCommit] {
        // SQLite creates a temporary database. Even a failure at its COMMIT
        // is known not to have landed until the rename publishes that file.
        if fault == AtCommit && crate::store_checks::kind().name() != "sqlite" {
            continue;
        }
        for reopen in [false, true] {
            let temp = temporary();
            let dir = temp.path();
            let mut shell = open(dir);
            let domain = shell.authority.trust_domain().to_owned();
            fail_writes(&shell, fault, 1);
            let input = first_start_input();
            let error = shell.submit(input.clone(), &MissingExecutor).unwrap_err();
            assert!(error.contains("injected state write failure"), "{error}");
            assert_eq!(state_write_calls(&shell), 1);
            assert!(!shell.outcome_unknown.is_cancelled());
            assert!(!dir.join("commit-measures.jsonl").exists());
            assert!(!dir.join("client-tokens").exists());
            assert_eq!(store::exists(dir), fault == DirectorySync);
            // Check before recovery or a retry could hide a precommit side effect.
            assert!(!dir.join("objects").exists(), "{fault:?}");
            if reopen {
                drop(shell);
                shell = open(dir);
            }
            assert_eq!(shell.authority.trust_domain(), domain);
            if fault == DirectorySync {
                let image = crate::store_checks::committed(dir).state;
                assert!(image.started);
                assert_eq!(image.core_status().unwrap()["trustDomain"], domain);
                if reopen {
                    assert_eq!(last_commit_measures(dir)["input"], "recover");
                }
                assert_repeated_start(&shell, input, &image);
            } else {
                assert_eq!(
                    shell
                        .submit(json!({"kind":"recover"}), &MissingExecutor)
                        .unwrap_err(),
                    shell.no_commit()
                );
                assert_absent(&shell);
                assert_first_commit(&shell);
                assert!(dir.join("objects").is_dir());
            }
        }
    }
}

#[test]
fn a_persisted_default_recovers_once_per_open() {
    let temp = temporary();
    let dir = temp.path();
    crate::store_checks::open_store(dir)
        .unwrap()
        .write(&Stored::default())
        .unwrap();
    for count in 1..=2 {
        let shell = open(dir);
        assert!(*shell.state().unwrap() == State::default());
        let measures = fs::read_to_string(dir.join("commit-measures.jsonl")).unwrap();
        assert_eq!(measures.lines().count(), count);
        let last = last_commit_measures(dir);
        assert_eq!(last["input"], "recover");
        assert!(last["openMicros"].is_u64());
    }
}

#[test]
fn token_delivery_failure_does_not_undo_first_start() {
    let temp = temporary();
    let dir = temp.path().join("store");
    let role = temp.path().join("config");
    let shell = Shell::open_with_role(&dir, context(), Config::default(), Some(&role)).unwrap();
    assert!(!role.exists());
    shell.submit(first_start_input(), &MissingExecutor).unwrap();
    let epoch = fs::read_dir(role.join("machine-role"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path()
        .join("epoch");
    assert_eq!(fs::read_to_string(epoch).unwrap(), "1");
    let before = crate::store_checks::mark(&dir);
    fs::write(dir.join("client-tokens"), []).unwrap();
    let root = actor(&shell, "root");
    assert!(shell.issue_client_token(&root).is_err());
    assert!(!dir.join(ROOT_CLIENT_ID_FILE).exists());
    assert!(crate::store_checks::unchanged(&dir, &before));
    let state = shell.state().unwrap();
    drop(shell);

    let shell = open(&dir);
    assert_eq!(last_commit_measures(&dir)["input"], "recover");
    assert_eq!(actor(&shell, "root"), root);
    assert!(*shell.state().unwrap() == *state);
}

#[test]
fn committed_store_observations() {
    use crate::store_checks::{committed, stored_bytes};
    // Two document bytes plus the nine bytes of {"i":"t"}.
    assert_eq!(
        store::backend::state_bytes(b"{}", &BTreeMap::from([("i".into(), "t".into())])),
        11
    );
    let temp = temporary();
    let dir = temp.path().join("private-location-sentinel");
    let mut shell = open(&dir);
    shell.submit(first_start_input(), &MissingExecutor).unwrap();
    let root = actor(&shell, "root");
    let request = |tool: &str, args: Value| json!({"kind":"invoke","request":{"identity":{"kind":"object","id":root},"tool":tool,"arguments":args}});
    let api = "github.com/shrav-k/conduit/v0";
    let grant = request(
        "management.register.v1",
        json!({"manifest":{"apiVersion":api,"address":"example.org/meter"},"documents":[
            {"apiVersion":api,"kind":"Conduit","metadata":{"name":"measure","description":"private-payload-sentinel"},"spec":{"protocol":"mcp","operations":[format!("{}#store-size.v1",shell.context.core_package)]}},
            {"apiVersion":api,"kind":"Conduit","metadata":{"name":"meter"},"from":"measure","consumer":{"kind":"Interface","name":"root"},"target":{"kind":"Resource","name":"store"}}
        ]}),
    );
    for input in [grant, request("access.open.v1", json!({"conduit":"meter"}))] {
        let reply = shell.submit(input, &MissingExecutor).unwrap();
        assert_eq!(reply["isError"], false, "{reply}");
    }
    let path = repository().join("conformance/fixtures/install-archives/filesystem-0.1.1.tar.gz");
    let digest = conduit_controller::packages::bytes_digest(&fs::read(&path).unwrap());
    boundary::install_package(
        &shell,
        &repository(),
        &format!("{}#{digest}", path.display()),
    )
    .unwrap();
    assert!(dir.join("packages").join(&digest[7..]).is_file());
    assert!(
        json!(committed(&dir).state)
            .to_string()
            .contains("private-payload-sentinel")
    );
    let direct = request("meter.store-size.v1", json!({}));
    let inspect = request(
        "core.inspect.v1",
        json!({"object":{"kind":"Resource","name":"store"}}),
    );
    let check = |shell: &Shell, input: &Value| {
        let expected = stored_bytes(&dir);
        let reply = shell.submit(input.clone(), &MissingExecutor).unwrap();
        let out = &reply["structuredContent"];
        let observation = out.pointer("/status/store").unwrap_or(out);
        assert_eq!(
            observation,
            &json!({"stateBytes":expected,"warningAtBytes":1073741824,"warning":false}),
            "{reply}"
        );
        assert!(!reply.to_string().contains("private-location-sentinel"));
        assert!(!reply.to_string().contains("private-payload-sentinel"));
        expected
    };
    let mut scripted = evidence("invoke", "2026-12-01T12:00:00Z", 32).unwrap();
    scripted["stateBytes"] = json!(1);
    shell.evidence.lock().unwrap().push_back(scripted);
    let first = check(&shell, &direct);
    assert!(check(&shell, &inspect) > first);
    drop(shell);
    shell = open(&dir);
    check(&shell, &direct);
    // Independently project all due expiries before a fresh read.
    let mut prior = committed(&dir);
    assert!(!prior.output_times.is_empty());
    for id in prior.output_times.keys() {
        prior.state = conduit_controller::step_owned(
            prior.state,
            Input::ExpireOutputs {
                invocation: id.clone(),
            },
            &shell.context,
        )
        .unwrap()
        .state;
    }
    let expected = shell
        .writer
        .lock()
        .unwrap()
        .store
        .encode(&prior.state)
        .unwrap()
        .len()
        + 2;
    shell.config.max_output_bytes = 0;
    let reply = shell.submit(direct.clone(), &MissingExecutor).unwrap();
    assert_eq!(reply["structuredContent"]["stateBytes"], expected);
    // Expire old outputs, commit the read, then expire its output.
    assert_eq!(last_commit_measures(&dir)["writes"], 3);
    shell.config.max_output_bytes = Config::default().max_output_bytes;
    for fault in [store::WriteFault::Write, store::WriteFault::DirectorySync] {
        fail_writes(&shell, fault, 1);
        assert!(shell.commit(direct.clone()).is_err());
        assert!(
            shell
                .writer
                .lock()
                .unwrap()
                .store
                .committed_bytes()
                .is_none()
        );
        check(&shell, &inspect);
    }
    fail_writes(&shell, store::WriteFault::Write, 2);
    let reply = shell.submit(direct.clone(), &MissingExecutor).unwrap();
    assert_record_fault_reply(&shell, &reply, "reason", "unavailable");
    assert!(!reply.to_string().contains("stateBytes"));
    list_tools_after_fault(&shell);
    check(&shell, &direct);
    shell.scripted_state_bytes = Some(1 << 30);
    let reply = shell.submit(direct, &MissingExecutor).unwrap();
    assert_eq!(reply["structuredContent"]["warning"], true);
    let export = shell
        .submit(json!({"kind":"export-records"}), &MissingExecutor)
        .unwrap()
        .to_string();
    for forbidden in [
        "stateBytes",
        "warningAtBytes",
        "private-location-sentinel",
        "private-payload-sentinel",
        "Stored state reached",
    ] {
        assert!(!export.contains(forbidden));
    }
}

#[test]
fn placement_close_serializes_with_queued_launch_and_survives_reopen() {
    struct Runs(AtomicUsize);
    impl Executor for Runs {
        fn builtin_runner(&self, intent: &Value, _: Option<&RunIdentity>) -> Result<Execution> {
            if intent["operation"]
                .as_str()
                .unwrap()
                .ends_with("#inspect-instance.v1")
            {
                return Ok(Execution::SetupReport(
                    json!({"kind":"inspect-instance","instance":intent["inputs"]["instance"],"machine":intent["inputs"]["machine"],"object":intent["inputs"]["object"],"state":"running"}),
                ));
            }
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok(Execution::SetupReport(
                json!({"kind":"start-instance","outcome":"succeeded","machine":intent["inputs"]["machine"],"object":intent["inputs"]["object"],"instance":intent["inputs"]["instance"]}),
            ))
        }
    }
    for close_first in [true, false] {
        let temp = temporary();
        let reopen = || open(temp.path());
        let shell = reopen();
        let executor = Runs(AtomicUsize::new(0));
        shell
            .submit(
                json!({"kind":"first-start","machine":local_machine(BTreeMap::new()).unwrap()}),
                &executor,
            )
            .unwrap();
        let root = actor(&shell, "root");
        let invoke = |tool: &str, args: Value| json!({"kind":"invoke","request":{"identity":{"kind":"object","id":root},"tool":tool,"arguments":args}});
        let spec = conduit_loader::Specification::read(&repository().join("spec")).unwrap();
        let registered = shell
            .submit(
                invoke(
                    "management.register.v1",
                    placement_tests::provider_project(),
                ),
                &executor,
            )
            .unwrap();
        assert_eq!(registered["isError"], false, "{registered}");
        let grant = shell
            .state()
            .unwrap()
            .objects
            .iter()
            .find(|p| p["local_name"] == "local")
            .unwrap()
            .clone();
        let subject = actor(&shell, "fixture-provider");
        let setup = invoke(
            "demo.set-up.v1",
            json!({"object":{"kind":"Resource","name":"fixture-provider"}}),
        );
        let queued = shell.commit(setup.clone()).unwrap();
        let id = queued.intents[0].descriptor["invocation"].clone();
        assert!(queued.intents[0].descriptor["inputs"]["instance"].is_string());
        assert_eq!(queued.intents.len(), 1);
        let close = || {
            let reply = shell
                .submit(
                    invoke(
                        "access.close.v1",
                        json!({"conduit":{"kind":"Conduit","name":grant["name"]}}),
                    ),
                    &executor,
                )
                .unwrap();
            assert_eq!(reply["isError"], false, "{reply}");
        };
        if close_first {
            close();
        }
        shell
            .drive_committed(
                queued.intents,
                queued.notifications,
                queued.guard_asks,
                false,
                &executor,
            )
            .unwrap();
        if !close_first {
            close();
        }
        assert_eq!(executor.0.load(Ordering::SeqCst), usize::from(!close_first));
        let s = shell.state().unwrap();
        let decision = s
            .records
            .iter()
            .find(|r| {
                r["type"] == "access-decision"
                    && r["data"]["invocation"] == id
                    && r["data"]["placement"].is_string()
            })
            .unwrap();
        assert_eq!(decision["data"]["permitted"], true);
        let placement = &decision["data"]["placement"];
        assert_eq!(
            s.records.iter().any(|r| r["type"] == "request-ended"
                && r["data"]["placement"] == *placement
                && r["data"]["dispatched"] == false),
            close_first
        );
        let state = if close_first { "registered" } else { "ready" };
        assert!(
            s.objects
                .iter()
                .any(|o| o["id"] == subject && o["state"] == state)
        );
        drop(shell);
        let shell = reopen();
        assert!(
            !shell
                .state()
                .unwrap()
                .objects
                .iter()
                .any(|o| o["id"] == grant["id"])
        );
        if close_first {
            let explicit = || shell.submit(setup.clone(), &executor).unwrap();
            let reply = explicit();
            assert!(reply.to_string().contains("CON-036"), "{reply}");
            // Registration and the daemon's ordinary sweep cannot start a runnable object.
            assert!(
                daemon::set_up_objects(&shell, &executor, Some(&[json!({"id":subject})]), None)
                    .unwrap()
            );
            assert_eq!(executor.0.load(Ordering::SeqCst), 0);
            let api = &spec.names().api_version;
            let register = invoke(
                "management.register.v1",
                json!({
                "manifest":{"apiVersion":api,"address":"example.org/test/regrant"},
                "documents":[
                    {"apiVersion":api,"kind":"Conduit","metadata":{"name":"placement-path"},
                    "spec":{"protocol":"mcp","operations":[format!("{}#set-up.v1",shell.context.core_package)]}},
                    {"apiVersion":api,"kind":"Conduit","metadata":{"name":"new-grant"},
                    "from":"#placement-path","consumer":{"kind":"Interface","name":"root"},
                    "target":{"kind":"Machine","name":"local"},"as":"local"}
                ]}),
            );
            let reply = shell.submit(register, &executor).unwrap();
            assert_eq!(reply["isError"], false, "{reply}");
            let opened = shell
                .submit(
                    invoke(
                        "access.open.v1",
                        json!({"conduit":{"kind":"Conduit","name":"new-grant"}}),
                    ),
                    &executor,
                )
                .unwrap();
            assert_eq!(opened["isError"], false, "{opened}");
            assert_eq!(explicit()["isError"], false);
            let state = shell.state().unwrap();
            let path = state
                .objects
                .iter()
                .find(|o| o["name"] == "new-grant")
                .unwrap();
            assert_ne!(path["id"], grant["id"]);
            let placement = state
                .records
                .iter()
                .rev()
                .find(|r| r["type"] == "access-decision" && r["data"]["placement"].is_string())
                .unwrap();
            assert_eq!(placement["data"]["conduit"], path["id"]);
            assert_eq!(placement["data"]["consumer"], root);
            assert_eq!(placement["data"]["setup"], placement["data"]["invocation"]);
        } else {
            shell.boot().unwrap();
            let restart = json!({"kind":"restart-resource","object":subject});
            let rejected = shell.submit(restart.clone(), &executor).unwrap();
            assert!(rejected.to_string().contains("CON-036"), "{rejected}");
            drop(shell);
            let shell = reopen();
            assert_eq!(shell.submit(restart, &executor).unwrap()["skipped"], true);
            assert!(
                shell
                    .state()
                    .unwrap()
                    .objects
                    .iter()
                    .any(|o| o["id"] == subject && o["state"] == "ready")
            );
        }
        // Either the first run won or an explicit retry used the new grant.
        assert_eq!(executor.0.load(Ordering::SeqCst), 1);
    }
}

#[test]
fn placement_close_during_authorized_read_drops_the_value_and_vetoes_run() {
    secret_read_record_fault(SecretReadFault::CloseDuringRead);
}

#[test]
fn placement_restart_rechecks_after_the_resources_own_read() {
    secret_read_record_fault(SecretReadFault::RestartCloseDuringRead);
    secret_read_record_fault(SecretReadFault::RestartCloseAfterRun);
}

#[test]
fn placement_daemon_sweep_restores_only_attributed_ready_resources_once() {
    #[derive(Default)]
    struct Recovery(Mutex<Vec<Value>>);
    impl Executor for Recovery {
        fn builtin_runner(&self, intent: &Value, _: Option<&RunIdentity>) -> Result<Execution> {
            if intent["operation"]
                .as_str()
                .unwrap()
                .ends_with("#inspect-instance.v1")
            {
                return Ok(Execution::SetupReport(
                    json!({"kind":"inspect-instance","instance":intent["inputs"]["instance"],"machine":intent["inputs"]["machine"],"object":intent["inputs"]["object"],"state":"running"}),
                ));
            }
            self.0.lock().unwrap().push(intent["subject"].clone());
            Ok(Execution::SetupReport(
                json!({"kind":"start-instance","outcome":"succeeded","machine":intent["inputs"]["machine"],"object":intent["inputs"]["object"],"instance":intent["inputs"]["instance"]}),
            ))
        }
    }
    let temp = temporary();
    let reopen = || open(temp.path());
    let shell = establish(reopen());
    let shared = actor(&shell, "shared");
    let history = actor(&shell, "history");
    let agent = actor(&shell, "agent-b");
    // The boot set grants one attempt. Without the original placement
    // history the controller cannot prove the sender and must refuse it.
    {
        let writer = shell.writer.lock().unwrap();
        let mut stored = writer.store.read().unwrap();
        let state = &mut stored.state;
        let agent = state.objects.iter_mut().find(|v| v["id"] == agent).unwrap();
        agent["state"] = json!("ready");
        agent["resolved_implementations"] = json!({"test":{"item":{"command":["/fixture"]}}});
        for v in &mut state.invocations {
            if v["object"] == history {
                v.as_object_mut().unwrap().remove("placement");
            }
        }
        writer.store.write(&stored).unwrap();
    }
    drop(shell);
    let shell = reopen();
    shell.boot().unwrap();
    let runner = Recovery::default();
    let before = shell.state().unwrap().records.len();
    assert!(!daemon::set_up_objects(&shell, &runner, None, None).unwrap());
    assert_eq!(*runner.0.lock().unwrap(), vec![shared.clone()]);
    let state = shell.state().unwrap();
    let decisions = state.records[before..]
        .iter()
        .filter(|r| r["type"] == "access-decision" && r["data"]["placement"].is_string())
        .collect::<Vec<_>>();
    assert_eq!(decisions.len(), 2);
    assert!(decisions.iter().any(|r| r["data"]["object"] == shared
        && r["data"]["setup"].is_string()
        && r["data"]["permitted"] == true));
    assert!(decisions.iter().any(|r| r["data"]["object"] == history
        && r["data"]["ruleId"] == "CON-036"
        && r["data"].get("consumer").is_none()));
    assert!(
        state
            .objects
            .iter()
            .any(|v| v["id"] == history && v["state"] == "ready")
    );
    assert!(daemon::set_up_objects(&shell, &runner, None, None).unwrap());
    assert_eq!(runner.0.lock().unwrap().len(), 1);
    assert_memory_equals_disk(&shell);
}

#[test]
fn observing_a_missing_objects_directory_preserves_absence_and_known_ownership() {
    let temp = temporary();
    let store = crate::store_checks::open_store(temp.path()).unwrap();
    let root = temp.path().join("objects");
    let mut state = State::default();
    let id = uuid::Uuid::new_v4().to_string();
    state.objects.push(json!({"kind":"Resource","id":id}));
    state.objects.push(json!({
        "kind":"Resource","id":uuid::Uuid::new_v4().to_string(),"_resource_home":"present"
    }));
    store.observe_resource_data(&mut state);
    assert!(!root.exists());
    assert_eq!(
        state.resource_data[&id],
        conduit_controller::ResourceData::Unknown
    );
    assert_eq!(state.objects[1]["_resource_home"], "present");
}

#[test]
fn unsafe_objects_directory_keeps_resource_ownership_uncertain_until_rechecked() {
    let temp = temporary();
    let store = crate::store_checks::open_store(temp.path()).unwrap();
    let root = temp.path().join("objects");
    let id = uuid::Uuid::new_v4().to_string();
    let mut state = State::default();
    state.objects.push(json!({"kind":"Resource","id":id}));
    state.objects.push(
        json!({"kind":"Resource","id":uuid::Uuid::new_v4().to_string(),
        "_resource_home":"present"}),
    );
    state
        .objects
        .push(json!({"kind":"Resource","id":uuid::Uuid::new_v4().to_string()}));
    // A link to a directory with an apparently valid home is still unsafe.
    let other = temp.path().join("other");
    fs::create_dir_all(other.join(&id)).unwrap();
    fs::set_permissions(&other, fs::Permissions::from_mode(0o700)).unwrap();
    std::os::unix::fs::symlink(&other, &root).unwrap();
    store.observe_resource_data(&mut state);
    assert_eq!(
        state.resource_data[&id],
        conduit_controller::ResourceData::Unknown
    );
    assert_eq!(state.objects[1]["_resource_home"], "present");
    assert_eq!(
        state.resource_data[state.objects[2]["id"].as_str().unwrap()],
        conduit_controller::ResourceData::Unknown
    );
    fs::remove_file(&root).unwrap();
    fs::create_dir_all(root.join(&id)).unwrap();
    fs::set_permissions(&root, fs::Permissions::from_mode(0o500)).unwrap();
    store.observe_resource_data(&mut state);
    assert_eq!(
        state.resource_data[&id],
        conduit_controller::ResourceData::Unknown
    );
    assert_eq!(state.objects[1]["_resource_home"], "present");
    assert_eq!(
        state.resource_data[state.objects[2]["id"].as_str().unwrap()],
        conduit_controller::ResourceData::Unknown
    );
    assert!(
        store
            .clean_state_directories(&state)
            .unwrap_err()
            .contains("0700")
    );
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
    let before = state.objects.clone();
    Store::observe_resource_data_at(temp.path(), &mut state);
    assert_eq!(state.objects, before);
    assert_eq!(
        state.resource_data[&id],
        conduit_controller::ResourceData::Retained
    );
    store.observe_resource_data(&mut state);
    assert_eq!(state.objects[0]["_resource_home"], "present");
    assert_eq!(state.objects[1]["_resource_home"], "present");
    assert!(
        !state
            .resource_data
            .contains_key(state.objects[2]["id"].as_str().unwrap())
    );
}

#[test]
fn retirement_commit_faults_never_dispatch_early_or_end_twice() {
    #[derive(Default)]
    struct Hold(Mutex<Option<Value>>);
    impl Executor for Hold {
        fn builtin_runner(&self, v: &Value, _: Option<&RunIdentity>) -> Result<Execution> {
            assert!(
                v["operation"]
                    .as_str()
                    .unwrap()
                    .ends_with("#stop-instance.v1")
            );
            assert!(self.0.lock().unwrap().replace(v.clone()).is_none());
            Ok(Execution::Deferred)
        }
    }
    for stage in ["dispatch", "sent", "commit"] {
        let temp = temporary();
        let shell = established(temp.path());
        let mut request = invoke(&shell, "root", "root-workspace.retire.v1", None);
        request["request"]["arguments"] = json!({"object":{"kind":"Resource","name":"shared"}});
        let hold = Hold::default();
        if stage == "dispatch" {
            fail_writes(&shell, store::WriteFault::Write, 2);
            let reply = shell.submit(request, &hold).unwrap();
            assert_record_fault_reply(&shell, &reply, "reason", "unavailable");
            assert!(hold.0.lock().unwrap().is_none());
            drop(shell);
            let reopened = open(temp.path());
            assert!(
                reopened
                    .state()
                    .unwrap()
                    .objects
                    .iter()
                    .any(|o| o["name"] == "shared" && o["state"] == "ready")
            );
            continue;
        }
        let ticket = shell.begin(request, &hold).unwrap();
        let stop = hold.0.lock().unwrap().take().unwrap();
        let id = ticket.invocation().unwrap();
        assert_eq!(stop["invocation"], id);
        if stage == "commit" {
            fail_writes(&shell, store::WriteFault::Write, 2);
            let mut response = stop["inputs"].clone();
            response["kind"] = json!("stop-instance");
            response["outcome"] = json!("succeeded");
            shell.setup_report(id, response, &hold).unwrap();
            assert_record_fault_reply(
                &shell,
                &ticket.try_reply().unwrap().unwrap(),
                "outcome",
                "unknown",
            );
        }
        drop(shell);
        let reopened = open(temp.path());
        let state = reopened.state().unwrap();
        let o = state
            .objects
            .iter()
            .find(|o| o["id"] == stop["subject"])
            .unwrap();
        assert_eq!(o["state"], "retired");
        assert_eq!(o["shutdown"], "unknown");
        let mut ends = state
            .records
            .iter()
            .filter(|r| r["type"] == "invocation-ended" && r["data"]["invocation"] == id);
        assert_eq!(ends.next().unwrap()["data"]["outcome"], "unknown");
        assert!(ends.next().is_none());
    }
}
