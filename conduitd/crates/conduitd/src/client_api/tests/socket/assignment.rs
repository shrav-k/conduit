//! Exercise both sides of the executor handoff through authenticated HTTP.
//! The same grant, guard and worker contract drive the Shell fault tests.
use super::*;
use crate::{Execution, Executor, Shell, tests::assignment_tests};
use std::sync::{
    Weak,
    atomic::{AtomicUsize, Ordering},
    mpsc,
};
use std::time::Duration as Wall;

fn prepare(shell: &Shell, guard_ask: bool) -> String {
    let mut registration = assignment_tests::registration(shell, true);
    for doc in registration["project"]["documents"].as_array_mut().unwrap() {
        if doc["metadata"]["name"] == "first" {
            doc["consumer"]["name"] = json!("root");
        }
    }
    let reply = shell.submit(registration, &crate::MissingExecutor).unwrap();
    assert_eq!(reply["accepted"], true, "{}", reply["diagnostics"]);
    let worker = {
        let mut locked = shell.writer.lock().unwrap();
        Writer::new(&mut locked, Publisher::Shell(shell))
            .update(|s| {
                for o in &mut s.objects {
                    if matches!(o["name"].as_str(), Some("worker" | "fleet" | "first")) {
                        o["state"] = json!("ready");
                    }
                    if o["name"] == "first" {
                        o["open"] = json!(true);
                    }
                }
                Ok(
                    s.objects.iter().find(|o| o["name"] == "worker").unwrap()["id"]
                        .as_str()
                        .unwrap()
                        .to_owned(),
                )
            })
            .unwrap()
    };
    assignment_tests::attach_login(shell, true);
    if !guard_ask {
        let report =
            assignment_tests::single_report(shell)["result"]["structuredContent"]["guard"].clone();
        let mut locked = shell.writer.lock().unwrap();
        Writer::new(&mut locked, Publisher::Shell(shell))
            .update(|s| {
                let login = s.objects.iter().find(|o| o["name"] == "login").unwrap()["id"]
                    .as_str()
                    .unwrap()
                    .to_owned();
                let stored = json!({"report":report, "invocation":"allow",
                    "keptAt":timestamp(Utc::now()), "ended":null});
                s.guard_reports
                    .insert(login, serde_json::from_value(stored).unwrap());
                Ok(())
            })
            .unwrap();
    }
    worker
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Case {
    Sent,
    Guard,
    CancelBefore,
    CancelAfter,
    Publication,
    Readback,
}

enum Signal {
    Progress,
    Resume,
}

struct Adapter {
    shell: Weak<Shell>,
    case: Case,
    reached: tokio::sync::Notify,
    resume: Mutex<Option<mpsc::Receiver<Signal>>>,
    calls: AtomicUsize,
    asks: AtomicUsize,
}

impl Adapter {
    fn pause(&self) {
        // A timeout on this detached worker must disconnect the test's sender.
        let resume = self.resume.lock().unwrap().take().unwrap();
        self.reached.notify_one();
        // Each completed exchange renews the wait. Only cancellation releases the worker.
        while let Signal::Progress = resume
            .recv_timeout(Wall::from_secs(30))
            .expect("client cancellation stalled while the executor was paused")
        {}
    }
}
impl Executor for Adapter {
    fn tools_changed(&self, _: &[Value]) -> Result<()> {
        if self.case == Case::CancelBefore {
            self.pause();
        }
        Ok(())
    }
    fn guard_asks_started(&self, asks: &[Value]) -> Result<()> {
        self.asks.fetch_add(asks.len(), Ordering::SeqCst);
        Ok(())
    }
    fn dispatch(&self, intent: &Value) -> Result<Execution> {
        let shell = self.shell.upgrade().unwrap();
        let key = (
            intent["invocation"].as_str().unwrap().to_owned(),
            intent["attempt"].as_u64().unwrap(),
        );
        assert!(shell.writer.lock().unwrap().reservations.issued(&key));
        if let Some(answer) = crate::tests::scripted_discovery(intent) {
            return Ok(answer);
        }
        if shell
            .state()?
            .guard_asks
            .values()
            .any(|ask| ask.invocation == key.0)
        {
            return Ok(Execution::Complete(assignment_tests::single_report(&shell)));
        }
        self.calls.fetch_add(1, Ordering::SeqCst);
        if self.case == Case::CancelAfter {
            self.pause();
        }
        Ok(Execution::Complete(
            json!({"kind":"result","result":{"content":[],"isError":false,
            "structuredContent":{"text":"done","clientTools":{"status":"not_reported","observations":[]}}}}),
        ))
    }
}

// Bound each wait for progress. Setup and earlier replies can take most of a
// deadline under load, even when the next signal is already waiting.
async fn wait_for<T>(stage: &str, next: impl Future<Output = T>) -> T {
    crate::wait_support::future(stage, Wall::from_secs(45), next).await
}

async fn request(
    path: &Path,
    ids: &Value,
    endpoint: &str,
    body: Value,
    proof: Option<Proof<'_>>,
    status: u16,
) -> Value {
    let mut conn = wait_for(endpoint, signed_request(path, ids, endpoint, body, proof)).await;
    let (headers, answer) = wait_for(endpoint, read(&mut conn)).await;
    assert!(
        headers.starts_with(&format!("HTTP/1.1 {status} ")),
        "{endpoint} {} {}",
        headers.lines().next().unwrap(),
        answer["diagnostic"]
    );
    answer
}

async fn run(case: Case) {
    let (_dir, shell, ids, _) = wait_for("socket fixture", serving_fixture()).await;
    let target = prepare(&shell, case == Case::Guard);
    let socket = service::bind(&shell).unwrap().unwrap();
    let path = socket.path().to_owned();
    let stop = CancellationToken::new();
    let (send, resume) = mpsc::channel();
    let adapter = Arc::new(Adapter {
        shell: Arc::downgrade(&shell),
        case,
        reached: Default::default(),
        resume: Mutex::new(Some(resume)),
        calls: Default::default(),
        asks: Default::default(),
    });
    let exec = Arc::new(crate::server::ServingExecutor::new(adapter.clone()));
    let owner = Arc::downgrade(&exec);
    let server = tokio::spawn(service::serve(socket, shell.clone(), exec, stop.clone()));
    let fault = matches!(case, Case::Publication | Case::Readback);
    if fault {
        *shell.dispatch_fault.lock().unwrap() = Some(if case == Case::Readback {
            "client-readback"
        } else {
            "client-publication"
        });
    }
    let turn = || {
        request(
            &path,
            &ids,
            "/operations/turn.v1",
            json!({"message":"work"}),
            None,
            if fault { 503 } else { 202 },
        )
    };
    let task = turn().await;
    if fault {
        assert_eq!(task["diagnostic"]["ruleId"], "REC-007");
        assert!(shell.dispatch_fault.lock().unwrap().is_none());
    } else if matches!(case, Case::CancelBefore | Case::CancelAfter) {
        wait_for("executor handoff", adapter.reached.notified()).await;
        send.send(Signal::Progress).unwrap();
        let id = &task["taskId"];
        let key = (id.as_str().unwrap().to_owned(), 1);
        assert!(shell.writer.lock().unwrap().reservations.issued(&key));
        let challenge = request(
            &path,
            &ids,
            "/client/challenge",
            json!({"exchange":"task","taskId":id,"action":"cancel"}),
            None,
            200,
        )
        .await;
        send.send(Signal::Progress).unwrap();
        let answer =
            signed_act::answer(&challenge, ids["key"].as_str().unwrap(), "first", "approve");
        request(&path, &ids, "/client/answer", answer, None, 200).await;
        send.send(Signal::Progress).unwrap();
        let early = case == Case::CancelBefore;
        let end = request(
            &path,
            &ids,
            "/client/task",
            json!({"taskId":id,"action":"cancel"}),
            signed_act::proof(&challenge),
            if early { 503 } else { 502 },
        )
        .await;
        assert_eq!(
            end["diagnostic"]["ruleId"],
            if early { "REC-007" } else { "OPS-027" }
        );
        assert!(shell.writer.lock().unwrap().reservations.is_empty());
        send.send(Signal::Resume).unwrap();
    } else {
        let result = request(
            &path,
            &ids,
            "/client/task",
            json!({"taskId":task["taskId"],"action":"wait"}),
            None,
            200,
        )
        .await;
        assert_eq!(result["result"]["outcome"], "succeeded");
        assert_eq!(result["result"]["outputs"]["text"], "done");
    }
    stop.cancel();
    wait_for("HTTP server shutdown", server)
        .await
        .unwrap()
        .unwrap();
    // Polling a still-live worker is not progress.
    wait_for("delivery worker exit", async {
        while owner.upgrade().is_some() {
            tokio::time::sleep(Wall::from_millis(2)).await;
        }
    })
    .await;
    let spent = !fault && case != Case::CancelBefore;
    assert_eq!(adapter.calls.load(Ordering::SeqCst), usize::from(spent));
    assert_eq!(
        adapter.asks.load(Ordering::SeqCst),
        usize::from(case == Case::Guard)
    );
    let writer = shell.writer.lock().unwrap();
    writer.reservations.audit();
    assert!(writer.reservations.is_empty());
    let s = writer.store.read().unwrap().state;
    let counters = serde_json::to_value(&s.assignment_usage).unwrap();
    let grant = counters
        .as_object()
        .unwrap()
        .values()
        .find(|v| v["name"] == "first-job")
        .unwrap();
    assert_eq!(grant["used"], usize::from(spent));
    let report = serde_json::to_value(s.guard_reports.values().next().unwrap()).unwrap();
    assert_eq!(
        report["ended"],
        if spent {
            json!("single-use")
        } else {
            Value::Null
        }
    );
    let count = |event: &str, field: &str| {
        s.records
            .iter()
            .filter(|r| r["type"] == event && r["data"][field].is_object())
            .count()
    };
    assert_eq!(count("invocation-dispatched", "debit"), 1);
    assert_eq!(count("request-ended", "debitReversed"), usize::from(!spent));
    assert!(
        !s.invocations
            .iter()
            .any(|v| v["state"] == "in-progress" && v["target"] == target)
    );
}

#[tokio::test]
async fn assignment_sent_once() {
    run(Case::Sent).await;
}
#[tokio::test]
async fn assignment_guard_single_use() {
    run(Case::Guard).await;
}
#[tokio::test]
async fn assignment_cancel_before_handoff() {
    run(Case::CancelBefore).await;
}
#[tokio::test]
async fn assignment_cancel_after_handoff() {
    run(Case::CancelAfter).await;
}
#[tokio::test]
async fn assignment_renamed_before_sync_failure() {
    run(Case::Readback).await;
}
#[tokio::test]
async fn assignment_publication_failure() {
    run(Case::Publication).await;
}

mod founded;
