#[path = "runtime/erasure.rs"]
mod erasure;
#[path = "runtime/reasons.rs"]
mod reasons;
#[path = "runtime/run_v2.rs"]
mod start_instance;
#[path = "runtime/stop_debt.rs"]
mod stop_debt;
mod support;
#[allow(clippy::duplicate_mod)] // The standalone support module also loads this helper.
mod wait_support;
use rmcp::{ServiceExt, service::ServiceError};
use runtime_provider_kit::*;
use serde_json::json;
use std::{
    sync::{Arc, atomic::Ordering},
    time::Duration,
};
use support::*;

const SECOND_ID: &str = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";

// The inspect and stop input for an Instance ID that no history claims.
fn fresh_args() -> serde_json::Value {
    let mut value = args();
    value["instance"] = json!("fresh");
    value
}

fn second_run_args() -> serde_json::Value {
    let mut value = run_args();
    value["object"] = json!(SECOND_ID);
    value["instance"] = json!(SECOND_ID);
    value
}

fn owed_stop_refusal(result: &rmcp::model::CallToolResult, objects: &[&str]) {
    outcome(result, "failed");
    let wire = serde_json::to_value(result).unwrap();
    let message = wire["content"][0]["text"].as_str().unwrap();
    for object in objects {
        assert!(message.contains(object));
    }
    assert!(message.contains(&machine().hostname));
    assert!(message.contains("start may be tried again once those stops are carried out"));
    assert!(result.structured_content.is_none());
}

fn owed_stop_unknown(result: &rmcp::model::CallToolResult, stops: &[(&str, &str)]) {
    outcome(result, "unknown");
    let wire = serde_json::to_value(result).unwrap();
    let message = wire["content"][0]["text"].as_str().unwrap();
    assert!(message.starts_with("run may still be running"));
    for (object, hostname) in stops {
        assert!(message.contains(&format!("object {object} on machine {hostname}")));
    }
    assert!(message.contains("start may be tried again once those stops are carried out"));
    assert!(result.structured_content.is_none());
}

async fn machine_owed_stop_blocks_new_run(unsaved: bool) {
    let h = Harness::new().await;
    h.backend.seed(ID);
    h.store.save(&record(ID)).await.unwrap();
    h.store.fail_save.store(unsaved, Ordering::SeqCst);
    h.backend.unavailable.store(true, Ordering::SeqCst);
    outcome(&h.call("stop-instance.v1", args()).await, "unknown");
    owed_stop_unknown(
        &h.call("start-instance.v1", run_args()).await,
        &[(ID, "test-machine")],
    );
    let refused = h.call("start-instance.v1", second_run_args()).await;
    owed_stop_refusal(&refused, &[ID]);
    assert!(h.backend.starts.load(Ordering::SeqCst) == 0);
    assert!(!h.backend.staged_valid.load(Ordering::SeqCst));
    assert!(h.gate.handles.lock().unwrap().is_empty());
    let records = h.store.load().await.unwrap();
    assert!(records.len() == 1 && records[0].object == ID);
    assert!(records[0].owed_stop != unsaved);
    // Keep writes failing through the refusal, then let the next call drain and start.
    h.store.fail_save.store(false, Ordering::SeqCst);
    h.backend.unavailable.store(false, Ordering::SeqCst);
    outcome(
        &h.call("start-instance.v1", second_run_args()).await,
        "succeeded",
    );
    assert!(h.backend.starts.load(Ordering::SeqCst) == 1);
    assert!(h.backend.staged_valid.load(Ordering::SeqCst));
    assert!(!h.backend.runs.lock().unwrap().contains_key(ID));
    assert!(h.store.load().await.unwrap().iter().all(|r| !r.owed_stop));
    h.close().await;
}

#[tokio::test]
async fn durable_machine_owed_stop_blocks_new_run_until_drained() {
    machine_owed_stop_blocks_new_run(false).await;
}

#[tokio::test]
async fn memory_only_machine_owed_stop_blocks_new_run_until_drained() {
    machine_owed_stop_blocks_new_run(true).await;
}

// B has already loaded its ledger when A publishes a new stop intent. Exercise both
// an in-progress stop and a completed failure, with durable and memory-only intent.
async fn stop_published_during_state_lookup_blocks_start(unsaved: bool, in_progress: bool) {
    let h = Harness::new().await;
    h.backend.pause_next_state.store(true, Ordering::SeqCst);
    let peer = h.client.peer().clone();
    let run = tokio::spawn(async move {
        peer.call_tool(call("start-instance.v1", second_run_args()))
            .await
            .unwrap()
    });
    h.backend.state_entered.notified().await;
    h.store.fail_save.store(unsaved, Ordering::SeqCst);
    h.backend.unavailable.store(true, Ordering::SeqCst);
    h.backend.pause_next_stop.store(true, Ordering::SeqCst);
    let peer = h.client.peer().clone();
    let stop = tokio::spawn(async move {
        peer.call_tool(call("stop-instance.v1", args()))
            .await
            .unwrap()
    });
    h.backend.stop_entered.notified().await;
    let records = h.store.load().await.unwrap();
    assert!(records.iter().any(|r| r.object == ID && r.owed_stop) != unsaved);
    let stop = if in_progress {
        Some(stop)
    } else {
        h.backend.resume_stop.notify_one();
        outcome(&stop.await.unwrap(), "unknown");
        None
    };
    h.backend.resume_state.notify_one();
    let refused = wait_support::future(
        "refused run reply after state lookup",
        wait_support::HANG,
        run,
    )
    .await
    .unwrap();
    owed_stop_refusal(&refused, &[ID]);
    assert!(h.backend.starts.load(Ordering::SeqCst) == 0);
    assert!(!h.backend.staged_valid.load(Ordering::SeqCst));
    assert!(h.gate.opens.load(Ordering::SeqCst) == 0);
    let records = h.store.load().await.unwrap();
    assert!(records.iter().all(|r| r.object != SECOND_ID));
    assert!(records.iter().any(|r| r.object == ID && r.owed_stop) != unsaved);
    if let Some(stop) = stop {
        h.backend.resume_stop.notify_one();
        outcome(&stop.await.unwrap(), "unknown");
    }
    h.store.fail_save.store(false, Ordering::SeqCst);
    h.backend.unavailable.store(false, Ordering::SeqCst);
    outcome(
        &h.call("start-instance.v1", second_run_args()).await,
        "succeeded",
    );
    assert!(h.backend.starts.load(Ordering::SeqCst) == 1);
    h.close().await;
}

#[tokio::test]
async fn new_durable_stop_during_state_lookup_blocks_start() {
    for in_progress in [true, false] {
        stop_published_during_state_lookup_blocks_start(false, in_progress).await;
    }
}

#[tokio::test]
async fn new_memory_only_stop_during_state_lookup_blocks_start() {
    for in_progress in [true, false] {
        stop_published_during_state_lookup_blocks_start(true, in_progress).await;
    }
}

async fn stop_published_during_staging_blocks_start(unsaved: bool) {
    let h = Harness::new().await;
    h.backend.seed(ID);
    h.store.save(&record(ID)).await.unwrap();
    h.backend.pause_next_stage.store(true, Ordering::SeqCst);
    let peer = h.client.peer().clone();
    let run = tokio::spawn(async move {
        peer.call_tool(call("start-instance.v1", second_run_args()))
            .await
            .unwrap()
    });
    wait_support::future(
        "stage entered notification",
        wait_support::HANG,
        h.backend.stage_entered.notified(),
    )
    .await;
    assert!(h.backend.staged_drops.load(Ordering::SeqCst) == 0);
    h.store.fail_save.store(unsaved, Ordering::SeqCst);
    h.backend.unavailable.store(true, Ordering::SeqCst);
    // Completing the stop before releasing staging proves that staging holds no admission.
    let stopped = tokio::time::timeout(Duration::from_secs(3), h.call("stop-instance.v1", args()))
        .await
        .expect("staging delayed another object's stop");
    outcome(&stopped, "unknown");
    assert!(!run.is_finished());
    assert!(h.backend.stops.load(Ordering::SeqCst) == 1);
    let records = h.store.load().await.unwrap();
    assert!(records.iter().any(|r| r.object == ID && r.owed_stop) != unsaved);
    // Permit B's stopped record to be saved; A's memory-only obligation stays in memory.
    h.store.fail_save.store(false, Ordering::SeqCst);
    h.backend.resume_stage.notify_one();
    let refused = wait_support::future("refused run reply after staging", wait_support::HANG, run)
        .await
        .unwrap();
    owed_stop_refusal(&refused, &[ID]);
    assert!(h.gate.opens.load(Ordering::SeqCst) == 0);
    assert!(h.gate.handles.lock().unwrap().is_empty());
    assert!(h.backend.starts.load(Ordering::SeqCst) == 0);
    assert!(h.backend.launches.load(Ordering::SeqCst) == 0);
    assert!(!h.backend.runs.lock().unwrap().contains_key(SECOND_ID));
    assert!(h.backend.staged_drops.load(Ordering::SeqCst) == 1);
    assert!(h.backend.stops.load(Ordering::SeqCst) == 1);
    let records = h.store.load().await.unwrap();
    assert!(
        records
            .iter()
            .any(|r| { r.object == SECOND_ID && r.state == RunState::Stopped && !r.owed_stop })
    );
    assert!(records.iter().any(|r| r.object == ID && r.owed_stop) != unsaved);
    // Staging was abandoned without launching B. A retry must not stop B.
    let mut second = args();
    second["object"] = json!(SECOND_ID);
    second["instance"] = json!(SECOND_ID);
    outcome(&h.call("stop-instance.v1", second).await, "succeeded");
    assert!(
        h.store
            .load()
            .await
            .unwrap()
            .iter()
            .any(|r| r.object == SECOND_ID && r.state == RunState::Stopped && !r.owed_stop)
    );
    h.backend.unavailable.store(false, Ordering::SeqCst);
    h.close().await;
}

#[tokio::test]
async fn durable_stop_during_staging_refuses_start_and_discards_staged_material() {
    stop_published_during_staging_blocks_start(false).await;
}

#[tokio::test]
async fn memory_only_stop_during_staging_refuses_start_and_discards_staged_material() {
    stop_published_during_staging_blocks_start(true).await;
}

#[tokio::test]
async fn starts_on_same_machine_share_admission() {
    let h = Harness::new().await;
    h.backend.pause_next_start.store(true, Ordering::SeqCst);
    let peer = h.client.peer().clone();
    let run = tokio::spawn(async move {
        peer.call_tool(call("start-instance.v1", second_run_args()))
            .await
            .unwrap()
    });
    wait_support::future(
        "entered notification",
        wait_support::HANG,
        h.backend.entered.notified(),
    )
    .await;
    outcome(
        &tokio::time::timeout(
            Duration::from_secs(3),
            h.call("start-instance.v1", run_args()),
        )
        .await
        .expect("start delayed another object's start"),
        "succeeded",
    );
    assert!(!run.is_finished());
    assert!(h.backend.starts.load(Ordering::SeqCst) == 2);
    h.backend.resume_start.notify_one();
    outcome(
        &wait_support::future("released run reply", wait_support::HANG, run)
            .await
            .unwrap(),
        "succeeded",
    );
    h.close().await;
}

#[tokio::test]
async fn same_machine_stop_waits_for_in_progress_start_then_proceeds() {
    let h = Harness::new().await;
    h.backend.seed(ID);
    h.store.save(&record(ID)).await.unwrap();
    h.backend.pause_next_start.store(true, Ordering::SeqCst);
    let peer = h.client.peer().clone();
    let run = tokio::spawn(async move {
        peer.call_tool(call("start-instance.v1", second_run_args()))
            .await
            .unwrap()
    });
    wait_support::future(
        "entered notification",
        wait_support::HANG,
        h.backend.entered.notified(),
    )
    .await;
    let loads = h.store.loads.load(Ordering::SeqCst);
    let peer = h.client.peer().clone();
    let stop = tokio::spawn(async move {
        peer.call_tool(call("stop-instance.v1", args()))
            .await
            .unwrap()
    });
    // The stop has read both its drain and object records. With this synchronous fake
    // store it then runs to the admission await before yielding to this test.
    // Kept at 3 s: the stop must read before the ordinary interval drain can supply these loads.
    eventually(
        "ledger reload while start holds admission",
        Duration::from_secs(3),
        || h.store.loads.load(Ordering::SeqCst) >= loads + 2,
    )
    .await;
    assert!(!stop.is_finished());
    assert!(h.backend.stops.load(Ordering::SeqCst) == 0);
    assert!(h.backend.launches.load(Ordering::SeqCst) == 0);
    assert!(h.store.load().await.unwrap().iter().all(|r| !r.owed_stop));
    h.backend.resume_start.notify_one();
    outcome(
        &wait_support::future("run reply after start release", wait_support::HANG, run)
            .await
            .unwrap(),
        "succeeded",
    );
    outcome(
        &wait_support::future("stop reply after start release", wait_support::HANG, stop)
            .await
            .unwrap(),
        "succeeded",
    );
    assert!(h.backend.starts.load(Ordering::SeqCst) == 1);
    assert!(h.backend.launches.load(Ordering::SeqCst) == 1);
    assert!(h.backend.stops.load(Ordering::SeqCst) == 1);
    assert!(!h.backend.runs.lock().unwrap().contains_key(ID));
    assert!(h.backend.runs.lock().unwrap().contains_key(SECOND_ID));
    assert!(
        h.store
            .load()
            .await
            .unwrap()
            .iter()
            .any(|r| { r.object == ID && r.state == RunState::Stopped && !r.owed_stop })
    );
    h.close().await;
}

#[tokio::test]
async fn machine_owed_stop_preserves_already_running_repeat() {
    let h = Harness::new().await;
    let first = h.call("start-instance.v1", second_run_args()).await;
    outcome(&first, "succeeded");
    h.backend.unavailable.store(true, Ordering::SeqCst);
    outcome(&h.call("stop-instance.v1", args()).await, "unknown");
    let repeated = h.call("start-instance.v1", second_run_args()).await;
    outcome(&repeated, "succeeded");
    let mut expected = first.structured_content.unwrap();
    assert!(expected["existing"] == false);
    expected["existing"] = json!(true);
    assert!(Some(expected) == repeated.structured_content);
    assert!(h.backend.starts.load(Ordering::SeqCst) == 1);
    assert!(
        h.store
            .load()
            .await
            .unwrap()
            .iter()
            .any(|r| r.object == ID && r.owed_stop)
    );
    h.backend.unavailable.store(false, Ordering::SeqCst);
    h.close().await;
}

#[tokio::test]
async fn owed_stop_on_another_machine_does_not_block_new_run() {
    let h = Harness::new().await;
    h.backend.unavailable.store(true, Ordering::SeqCst);
    let mut elsewhere = args();
    elsewhere["facts"]["hostname"] = json!("other-machine");
    elsewhere["machine"] = json!("other-machine");
    outcome(&h.call("stop-instance.v1", elsewhere).await, "unknown");
    outcome(
        &h.call("start-instance.v1", second_run_args()).await,
        "succeeded",
    );
    assert!(h.backend.starts.load(Ordering::SeqCst) == 1);
    assert!(
        h.store
            .load()
            .await
            .unwrap()
            .iter()
            .any(|r| { r.object == ID && r.context.machine_id == "other-machine" && r.owed_stop })
    );
    h.backend.unavailable.store(false, Ordering::SeqCst);
    h.close().await;
}

#[tokio::test]
async fn machine_owed_stop_refusal_names_every_owed_object() {
    let h = Harness::new().await;
    let third_id = "cccccccc-cccc-4ccc-8ccc-cccccccccccc";
    h.backend.unavailable.store(true, Ordering::SeqCst);
    outcome(&h.call("stop-instance.v1", args()).await, "unknown");
    let mut third = args();
    third["object"] = json!(third_id);
    third["instance"] = json!(third_id);
    outcome(&h.call("stop-instance.v1", third).await, "unknown");
    owed_stop_refusal(
        &h.call("start-instance.v1", second_run_args()).await,
        &[ID, third_id],
    );
    assert!(h.backend.starts.load(Ordering::SeqCst) == 0);
    assert!(!h.backend.staged_valid.load(Ordering::SeqCst));
    assert!(h.gate.handles.lock().unwrap().is_empty());
    h.backend.unavailable.store(false, Ordering::SeqCst);
    h.close().await;
}

#[tokio::test]
async fn discovery_extension_and_exact_tools() {
    let h = Harness::new().await;
    let discover = h.client.discover(serde_json::from_value(json!({"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":{}})).unwrap()).await.unwrap();
    let wire = serde_json::to_value(discover).unwrap();
    assert!(wire["capabilities"]["extensions"][names::extension()]["revision"] == "v0");
    let tools = h.client.list_all_tools().await.unwrap();
    let mut names: Vec<_> = tools.iter().map(|t| t.name.as_ref()).collect();
    names.sort();
    assert!(
        names
            == [
                "inspect-instance.v1",
                "list-machines.v1",
                "start-instance.v1",
                "stop-instance.v1"
            ]
    );
    for tool in tools {
        let wire = serde_json::to_value(&tool).unwrap();
        assert!(wire["inputSchema"] == schemas::schema(&tool.name, "inputSchema").unwrap());
        assert_eq!(wire["annotations"]["destructiveHint"], false);
        assert!(wire["outputSchema"] == schemas::schema(&tool.name, "outputSchema").unwrap());
    }
    h.close().await;
}
#[tokio::test]
async fn missing_or_other_extension_revision_never_calls_backend() {
    let h = Harness::new().await;
    let before = h.backend.calls.load(Ordering::SeqCst);
    for revision in [None, Some("v1")] {
        let mut request = serde_json::to_value(call("start-instance.v1", run_args())).unwrap();
        request["_meta"]["io.modelcontextprotocol/clientCapabilities"] = match revision {
            None => json!({}),
            Some(revision) => json!({"extensions":{names::extension():{"revision":revision}}}),
        };
        let error = h
            .client
            .call_tool(serde_json::from_value(request).unwrap())
            .await
            .expect_err("expected capability error");
        if let ServiceError::McpError(error) = error {
            assert!(error.code.0 == -32021);
            assert!(
                error.data.unwrap()["requiredCapabilities"]["extensions"][names::extension()]["revision"]
                    == "v0"
            );
        } else {
            panic!("expected MCP error");
        }
    }
    assert!(h.backend.calls.load(Ordering::SeqCst) == before);
    h.close().await;
}
#[tokio::test]
async fn instance_calls_require_the_admitted_runtime_and_carry_it_through_recovery() {
    let h = Harness::new().await;
    for (name, mut input) in [
        ("start-instance.v1", run_args()),
        ("inspect-instance.v1", args()),
        ("stop-instance.v1", args()),
    ] {
        let before = h.backend.calls.load(Ordering::SeqCst);
        input.as_object_mut().unwrap().remove("runtimeIdentity");
        outcome(&h.call(name, input.clone()).await, "failed");
        for bad in [json!(""), json!(null), json!(1)] {
            input["runtimeIdentity"] = bad;
            outcome(&h.call(name, input.clone()).await, "failed");
        }
        assert_eq!(h.backend.calls.load(Ordering::SeqCst), before);
        input["runtimeIdentity"] = json!("admitted-runtime");
        let stopping = name == "stop-instance.v1";
        h.backend.unavailable.store(stopping, Ordering::SeqCst);
        outcome(
            &h.call(name, input).await,
            if stopping { "unknown" } else { "succeeded" },
        );
        assert!(h.backend.calls.load(Ordering::SeqCst) > before);
        let rows = h.store.load().await.unwrap();
        assert_eq!(rows[0].context.runtime_identity, "admitted-runtime");
        assert_eq!(rows[0].owed_stop, stopping);
    }
    h.backend.unavailable.store(false, Ordering::SeqCst);
    h.server.shutdown().await.unwrap();
    assert!(!h.store.load().await.unwrap()[0].owed_stop);
    assert!(
        h.backend
            .contexts
            .lock()
            .unwrap()
            .iter()
            .all(|c| c.runtime_identity == "admitted-runtime")
    );
    h.close().await;
}
#[tokio::test]
async fn conflicting_runtime_table_preserves_the_claim_gate_and_recovery_target() {
    use Ordering::SeqCst;
    // pc4_repeat_start_cannot_claim_incumbent_with_another_runtime,
    // pc4_empty_inspect_on_another_runtime_cannot_end_the_original and
    // pc4_stop_must_keep_the_original_recovery_identity_on_refusal.
    for history in [
        "incumbent",
        "unreadable",
        "empty",
        "unavailable",
        "owed",
        "ended",
    ] {
        for (operation, mut input) in [
            ("start-instance.v1", run_args()),
            ("start-instance.v1", fresh()),
            ("inspect-instance.v1", args()),
            ("inspect-instance.v1", fresh_args()),
            ("stop-instance.v1", args()),
            ("stop-instance.v1", fresh_args()),
        ] {
            let h = Harness::new().await;
            if matches!(history, "incumbent" | "unreadable") {
                outcome(&h.call("start-instance.v1", run_args()).await, "succeeded");
                h.store.fail_load.store(history == "unreadable", SeqCst);
            } else {
                let mut row = record(ID);
                row.owed_stop = history == "owed";
                row.state = match history {
                    "owed" => RunState::Unknown,
                    "ended" => RunState::Stopped,
                    _ => RunState::Running,
                };
                h.store.save(&row).await.unwrap();
                h.backend
                    .unavailable
                    .store(history == "unavailable", SeqCst);
            }
            let before = h.store.bytes();
            let calls = h.backend.calls.load(SeqCst);
            input["runtimeIdentity"] = json!("another-runtime");
            let result = h.call(operation, input).await;
            outcome(&result, "failed");
            assert!(result.structured_content.is_none());
            let wire = serde_json::to_value(result).unwrap();
            assert_eq!(wire["_meta"][names::key("cause")], "runtime");
            assert!(
                wire["content"][0]["text"]
                    .as_str()
                    .unwrap()
                    .contains("MCH-026")
            );
            assert_eq!(h.backend.calls.load(SeqCst), calls, "{history} {operation}");
            assert!(h.store.bytes() == before, "{history} {operation}");
            h.store.fail_load.store(false, SeqCst);
            h.backend.unavailable.store(false, SeqCst);
            if matches!(history, "incumbent" | "unreadable") {
                assert!(!h.gate.handles.lock().unwrap()[0].close.is_cancelled());
                let original = h.call("start-instance.v1", run_args()).await;
                assert_eq!(original.structured_content.unwrap()["existing"], true);
            }
            h.server.shutdown().await.unwrap();
            let rows = h.store.load().await.unwrap();
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].context.runtime_identity, "test-runtime");
            assert_eq!(
                (rows[0].state, rows[0].owed_stop),
                (RunState::Stopped, false)
            );
            assert!(
                h.backend
                    .contexts
                    .lock()
                    .unwrap()
                    .iter()
                    .all(|c| c.runtime_identity == "test-runtime")
            );
            h.close().await;
        }
    }
}

// A start whose incumbent runs on another Machine is not a runtime conflict: each Machine has
// its own admitted runtime (MCH-026), and the correlation decides (INST-008).
#[tokio::test]
async fn an_incumbent_on_another_machine_leaves_a_start_uncertain_not_conflicting() {
    let h = Harness::new().await;
    outcome(&h.call("start-instance.v1", run_args()).await, "succeeded");
    let mut other = fresh();
    other["machine"] = json!("other-machine");
    other["runtimeIdentity"] = json!("other-runtime");
    let result = h.call("start-instance.v1", other).await;
    outcome(&result, "unknown");
    let wire = serde_json::to_value(&result).unwrap();
    assert!(wire["_meta"].get(names::key("cause")).is_none());
    let text = wire["content"][0]["text"].as_str().unwrap();
    assert!(
        text.contains("INST-008") && !text.contains("MCH-026"),
        "{text}"
    );
    assert_eq!(h.backend.starts.load(Ordering::SeqCst), 1);
    h.close().await;
}

// An outside writer's contradictory row makes the ledger unusable, not this server's own runs:
// shutdown stops what it holds with its own claimed context and still reports the failure.
#[tokio::test]
async fn a_contradictory_ledger_snapshot_still_lets_shutdown_stop_its_own_run() {
    let h = Harness::new().await;
    outcome(&h.call("start-instance.v1", run_args()).await, "succeeded");
    let mut outside = record(SECOND_ID);
    outside.context.runtime_identity = "another-runtime".into();
    outside.state = RunState::Stopped;
    h.store.save(&outside).await.unwrap();
    assert!(h.server.shutdown().await.is_err());
    assert_eq!(h.backend.stops.load(Ordering::SeqCst), 1);
    assert!(
        h.backend
            .contexts
            .lock()
            .unwrap()
            .iter()
            .all(|c| c.runtime_identity == "test-runtime")
    );
    let rows = h.store.load().await.unwrap();
    let own = rows.iter().find(|r| r.context.instance == ID).unwrap();
    assert_eq!((own.state, own.owed_stop), (RunState::Stopped, false));
    h.close().await;
}

#[tokio::test]
async fn contradictory_snapshot_cannot_prevent_lifetime_or_failed_start_cleanup() {
    for failed in [false, true] {
        let h = Harness::with_options(Options {
            max_lifetime: Duration::from_millis(750),
            ..options()
        })
        .await;
        h.backend.pause_next_start.store(true, Ordering::SeqCst);
        h.backend.fail_start.store(failed, Ordering::SeqCst);
        let (reply, ()) = tokio::join!(h.call("start-instance.v1", run_args()), async {
            h.backend.entered.notified().await;
            let mut outside = record(SECOND_ID);
            outside.context.runtime_identity = "another-runtime".into();
            outside.state = RunState::Stopped;
            h.store.save(&outside).await.unwrap();
            h.backend.resume_start.notify_one();
        });
        if !failed {
            outcome(&reply, "succeeded");
        }
        eventually(
            "cleanup despite contradictory ledger",
            wait_support::HANG,
            || h.backend.stops.load(Ordering::SeqCst) > 0,
        )
        .await;
        assert!(h.backend.runs.lock().unwrap().is_empty());
        assert!(
            h.backend
                .contexts
                .lock()
                .unwrap()
                .iter()
                .all(|c| c.runtime_identity == "test-runtime")
        );
        h.close().await;
    }
}

// With no reported facts only a wildcard selector admits a call (INST-003).
#[tokio::test]
async fn a_start_without_facts_needs_a_wildcard_machine_selector() {
    let h = Harness::new().await;
    let mut input = run_args();
    input.as_object_mut().unwrap().remove("facts");
    let refused = h.call("start-instance.v1", input.clone()).await;
    outcome(&refused, "failed");
    let wire = serde_json::to_value(&refused).unwrap();
    assert_eq!(wire["_meta"][names::key("cause")], "command");
    assert!(
        wire["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("INST-003")
    );
    assert_eq!(h.backend.stages.load(Ordering::SeqCst), 0);
    h.backend.any_hostname.store(true, Ordering::SeqCst);
    outcome(&h.call("start-instance.v1", input).await, "succeeded");
    h.close().await;
}

#[tokio::test]
async fn conflicting_stop_cannot_cancel_a_launch() {
    let h = Harness::new().await;
    h.backend.pause_next_start.store(true, Ordering::SeqCst);
    let (started, ()) = tokio::join!(h.call("start-instance.v1", run_args()), async {
        h.backend.entered.notified().await;
        let mut input = args();
        input["runtimeIdentity"] = json!("another-runtime");
        let before = h.store.loads.load(Ordering::SeqCst);
        let stop = wait_support::future(
            "conflicting stop",
            wait_support::HANG,
            h.call("stop-instance.v1", input),
        )
        .await;
        outcome(&stop, "failed");
        assert_eq!(h.store.loads.load(Ordering::SeqCst), before);
        h.backend.resume_start.notify_one();
    });
    outcome(&started, "succeeded");
    assert_eq!(h.backend.stops.load(Ordering::SeqCst), 0);
    h.close().await;
}

#[tokio::test]
async fn conflicting_recovery_sources_cannot_replace_or_clear_an_owed_stop() {
    for conflict in ["inventory", "ledger"] {
        let directory = tempfile::tempdir().unwrap();
        let store = Arc::new(FileStore::new(directory.path().join("ledger.json")));
        let backend = Arc::new(FakeBackend::default());
        let mut original = record(ID);
        original.owed_stop = true;
        store.save(&original).await.unwrap();
        let mut other = original.clone();
        other.context.runtime_identity = "another-runtime".into();
        assert!(!original.same_run(&other));
        if conflict == "inventory" {
            backend
                .runs
                .lock()
                .unwrap()
                .insert(ID.into(), (other, None));
        } else {
            store.save(&other).await.unwrap();
        }
        let before = store.bytes();
        if conflict == "ledger" {
            assert!(
                drain_owed_stops(backend.as_ref(), store.as_ref())
                    .await
                    .is_err()
            );
        }
        assert!(
            Server::new(
                backend.clone(),
                store.clone(),
                Arc::new(FakeGate::default()),
                options()
            )
            .await
            .is_err()
        );
        assert_eq!(backend.stops.load(Ordering::SeqCst), 0);
        assert!(store.bytes() == before);
    }
}

#[tokio::test]
async fn invalid_schemas_fail_without_backend_calls() {
    let h = Harness::new().await;
    let before = h.backend.calls.load(Ordering::SeqCst);
    let mut invalid = Vec::new();
    for pointer in [
        "/object",
        "/identity/workload",
        "/facts/hostname",
        "/item/command",
    ] {
        let mut value = run_args();
        *value.pointer_mut(pointer).unwrap() = json!(17);
        invalid.push(value);
    }
    let mut missing_file = run_args();
    missing_file["identity"]["workload"]
        .as_object_mut()
        .unwrap()
        .remove(schemas::identity_file_names()[0]);
    invalid.push(missing_file);
    for value in invalid {
        outcome(&h.call("start-instance.v1", value).await, "failed");
    }
    for name in ["stop-instance.v1", "inspect-instance.v1"] {
        outcome(&h.call(name, json!({"object":ID})).await, "failed");
    }
    assert!(h.backend.calls.load(Ordering::SeqCst) == before);
    h.close().await;
}
#[tokio::test]
async fn declaration_refuses_unsupported_registry_transport_command_and_machine() {
    let h = Harness::new().await;
    let mut values = Vec::new();
    let mut item = run_args();
    item["facts"]["hostname"] = json!("elsewhere");
    item["machine"] = json!("elsewhere");
    values.push(item);
    for program in ["./server", "relative/server"] {
        let mut value = run_args();
        value["item"]["command"] = json!([program]);
        values.push(value);
    }
    for (registry, transport) in [("npm", "stdio"), ("oci", "streamable-http")] {
        let mut value = run_args();
        value["item"].as_object_mut().unwrap().remove("command");
        value["item"]["package"] = json!({"registryType":registry,"identifier":format!("example@sha256:{}","0".repeat(64)),"fileSha256":"0".repeat(64),"transport":{"type":transport,"url":"https://example.invalid/mcp"}});
        values.push(value);
    }
    for value in values {
        outcome(&h.call("start-instance.v1", value).await, "failed");
    }
    assert!(h.backend.starts.load(Ordering::SeqCst) == 0);
    assert!(!h.backend.staged_valid.load(Ordering::SeqCst));
    h.close().await;
}
#[tokio::test]
async fn run_repeats_inspect_current_url_and_stop_all_have_outcomes() {
    let h = Harness::new().await;
    let first = h.call("start-instance.v1", run_args()).await;
    outcome(&first, "succeeded");
    let repeated = h.call("start-instance.v1", run_args()).await;
    outcome(&repeated, "succeeded");
    let mut expected = first.structured_content.unwrap();
    assert!(expected["existing"] == false);
    expected["existing"] = json!(true);
    assert!(Some(expected) == repeated.structured_content);
    assert!(h.backend.starts.load(Ordering::SeqCst) == 1);
    assert!(h.backend.staged_valid.load(Ordering::SeqCst));
    let inspected = h.call("inspect-instance.v1", args()).await;
    outcome(&inspected, "succeeded");
    assert!(inspected.structured_content.unwrap()["state"] == "running");
    *h.gate.handles.lock().unwrap()[0].url.lock().unwrap() = "https://127.0.0.1:49999/mcp".into();
    let inspected = h.call("inspect-instance.v1", args()).await;
    assert!(inspected.structured_content.unwrap()["url"] == "https://127.0.0.1:49999/mcp");
    outcome(&h.call("stop-instance.v1", args()).await, "succeeded");
    outcome(&h.call("stop-instance.v1", args()).await, "succeeded");
    let state = h.call("inspect-instance.v1", args()).await;
    outcome(&state, "succeeded");
    assert!(state.structured_content.unwrap()["state"] == "stopped");
    assert!(
        h.store
            .load()
            .await
            .unwrap()
            .iter()
            .all(|r| r.state == RunState::Stopped && !r.owed_stop)
    );
    h.close().await;
}
#[tokio::test]
async fn unknown_state_inspection_succeeds_and_run_starts_nothing() {
    let h = Harness::new().await;
    h.backend.unknown.store(true, Ordering::SeqCst);
    let result = h.call("start-instance.v1", run_args()).await;
    outcome(&result, "unknown");
    let wire = serde_json::to_value(result).unwrap();
    assert!(
        wire["content"][0]["text"]
            == "Instance may still be running (INST-008). Inspect the committed ID, or stop it to settle (INST-005), before starting."
    );
    let answer = h.call("inspect-instance.v1", args()).await;
    outcome(&answer, "succeeded");
    assert!(answer.structured_content.unwrap()["state"] == "unknown");
    assert!(h.backend.starts.load(Ordering::SeqCst) == 0);
    h.close().await;
}
#[tokio::test]
async fn channel_end_stops_tree_and_updates_ledger() {
    let h = Harness::new().await;
    outcome(&h.call("start-instance.v1", run_args()).await, "succeeded");
    h.backend.end_channel();
    // Kept at 3 s: channel-end handling must beat the unrelated 30 s lifetime cleanup.
    eventually("channel end removes run", Duration::from_secs(3), || {
        !h.backend.runs.lock().unwrap().contains_key(ID)
    })
    .await;
    let records = h.store.load().await.unwrap();
    assert!(records.len() == 1 && records[0].state == RunState::Stopped && !records[0].owed_stop);
    assert!(h.backend.stops.load(Ordering::SeqCst) > 0);
    h.close().await;
}
#[tokio::test]
async fn gate_end_stops_tree() {
    let h = Harness::new().await;
    outcome(&h.call("start-instance.v1", run_args()).await, "succeeded");
    let handle = h.gate.handles.lock().unwrap()[0].clone();
    handle.close().await;
    // Kept at 3 s: gate-end handling must beat the unrelated 30 s lifetime cleanup.
    eventually("gate end removes run", Duration::from_secs(3), || {
        !h.backend.runs.lock().unwrap().contains_key(ID)
    })
    .await;
    h.close().await;
}
#[tokio::test]
async fn configured_lifetime_is_backstop() {
    let h = Harness::with_options(Options {
        max_lifetime: Duration::from_millis(90),
        ..options()
    })
    .await;
    outcome(&h.call("start-instance.v1", run_args()).await, "succeeded");
    // Kept at 3 s: the configured 90 ms lifetime must not fall back to the ordinary 30 s lifetime.
    eventually("lifetime removes run", Duration::from_secs(3), || {
        !h.backend.runs.lock().unwrap().contains_key(ID)
    })
    .await;
    assert!(h.backend.launches.load(Ordering::SeqCst) == 1);
    h.close().await;
}
#[tokio::test]
async fn lifetime_stop_uses_the_newest_call_context() {
    // A run started under r1, then an inspection under r2: the stop that the configured lifetime
    // triggers carries r2, never the context captured when the run started (order 124, decision 1).
    let h = Harness::with_options(Options {
        max_lifetime: Duration::from_millis(1500),
        ..options()
    })
    .await;
    outcome(&h.call("start-instance.v1", run_args()).await, "succeeded");
    let mut wire = serde_json::to_value(call("inspect-instance.v1", args())).unwrap();
    wire["_meta"][names::key("config")] = json!({"changed":true});
    wire["_meta"][names::key("revision")] = json!("r2");
    outcome(
        &h.client
            .call_tool(serde_json::from_value(wire).unwrap())
            .await
            .unwrap(),
        "succeeded",
    );
    h.backend.contexts.lock().unwrap().clear();
    // Kept at 3 s: the configured 1500 ms lifetime must not fall back to the ordinary 30 s lifetime.
    eventually("new lifetime removes run", Duration::from_secs(3), || {
        !h.backend.runs.lock().unwrap().contains_key(ID)
    })
    .await;
    {
        let contexts = h.backend.contexts.lock().unwrap();
        assert!(!contexts.is_empty());
        assert!(contexts.iter().all(|c| c.revision == "r2"));
    }
    h.close().await;
}
#[tokio::test]
async fn owed_stop_survives_server_restart_and_drains_after_object_removal_without_server() {
    let h = Harness::new().await;
    outcome(&h.call("start-instance.v1", run_args()).await, "succeeded");
    h.backend.unavailable.store(true, Ordering::SeqCst);
    outcome(&h.call("stop-instance.v1", args()).await, "unknown");
    assert!(h.store.load().await.unwrap()[0].owed_stop);
    let backend = h.backend.clone();
    let gate = h.gate.clone();
    let directory = h.finish().await;
    let store = Arc::new(FileStore::new(directory.path().join("ledger.json")));
    let server = Server::new(backend.clone(), store.clone(), gate, options())
        .await
        .unwrap();
    assert!(store.load().await.unwrap()[0].owed_stop);
    assert!(server.shutdown().await.is_err());
    drop(server);
    // No object registry and no running provider server: the durable obligation is enough.
    backend.unavailable.store(false, Ordering::SeqCst);
    assert!(
        drain_owed_stops(backend.as_ref(), store.as_ref())
            .await
            .unwrap()
            == 1
    );
    assert!(!store.load().await.unwrap()[0].owed_stop);
    assert!(backend.runs.lock().unwrap().is_empty());
}
#[tokio::test]
async fn successful_stop_cancels_inflight_start_and_next_explicit_run_may_start() {
    let h = Harness::new().await;
    h.backend.block.store(true, Ordering::SeqCst);
    let peer = h.client.peer().clone();
    let run = tokio::spawn(async move {
        peer.call_tool(call("start-instance.v1", run_args()))
            .await
            .unwrap()
    });
    h.backend.entered.notified().await;
    outcome(&h.call("stop-instance.v1", args()).await, "succeeded");
    outcome(&run.await.unwrap(), "failed");
    assert!(h.backend.launches.load(Ordering::SeqCst) == 0);
    assert!(h.backend.runs.lock().unwrap().is_empty());
    h.backend.block.store(false, Ordering::SeqCst);
    outcome(&h.call("start-instance.v1", fresh()).await, "succeeded");
    assert!(h.backend.launches.load(Ordering::SeqCst) == 1);
    h.close().await;
}

async fn blocked_start_does_not_delay_unrelated_stop(interval: bool) {
    const OTHER: &str = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
    let h = Harness::with_options(Options {
        drain_interval: if interval {
            Duration::from_millis(60)
        } else {
            options().drain_interval
        },
        ..options()
    })
    .await;
    h.backend.block.store(true, Ordering::SeqCst);
    let peer = h.client.peer().clone();
    let run = tokio::spawn(async move {
        peer.call_tool(call("start-instance.v1", run_args()))
            .await
            .unwrap()
    });
    wait_support::future(
        "entered notification",
        wait_support::HANG,
        h.backend.entered.notified(),
    )
    .await;
    h.backend.seed(OTHER);
    let mut other = record(OTHER);
    other.context.machine_id = "other-machine".into();
    other.context.instance = "other-machine".into();
    other.context.machine.hostname = "other-machine".into();
    h.backend.runs.lock().unwrap().get_mut(OTHER).unwrap().0 = other.clone();
    other.owed_stop = interval;
    h.store.save(&other).await.unwrap();

    if interval {
        // Kept at 3 s: the configured interval must stop the other run while start remains blocked.
        eventually(
            "unrelated interval stop removes run",
            Duration::from_secs(3),
            || !h.backend.runs.lock().unwrap().contains_key(OTHER),
        )
        .await;
    } else {
        let mut input = args();
        input["object"] = json!(OTHER);
        input["instance"] = json!("other-machine");
        input["facts"]["hostname"] = json!("other-machine");
        input["machine"] = json!("other-machine");
        let stopped =
            tokio::time::timeout(Duration::from_secs(3), h.call("stop-instance.v1", input))
                .await
                .expect("unrelated stop blocked behind start");
        outcome(&stopped, "succeeded");
    }
    assert!(!h.backend.runs.lock().unwrap().contains_key(OTHER));
    assert!(!run.is_finished());
    assert!(h.backend.launches.load(Ordering::SeqCst) == 0);
    let saved = h.store.load().await.unwrap();
    assert!(
        saved
            .iter()
            .any(|r| r.object == OTHER && r.state == RunState::Stopped && !r.owed_stop)
    );

    outcome(&h.call("stop-instance.v1", args()).await, "succeeded");
    outcome(&run.await.unwrap(), "failed");
    h.close().await;
}

#[tokio::test]
async fn blocked_start_does_not_delay_stop_call_for_another_object() {
    blocked_start_does_not_delay_unrelated_stop(false).await;
}

#[tokio::test]
async fn blocked_start_does_not_delay_interval_stop_for_another_object() {
    blocked_start_does_not_delay_unrelated_stop(true).await;
}

#[tokio::test]
async fn stop_overtakes_run_paused_in_initial_ledger_read() {
    let h = Harness::new().await;
    h.store.pause_next_load.store(true, Ordering::SeqCst);
    let peer = h.client.peer().clone();
    let run = tokio::spawn(async move {
        peer.call_tool(call("start-instance.v1", run_args()))
            .await
            .unwrap()
    });
    // Kept at 3 s: start-instance.v1's initial ledger read must reach the pause before an unrelated interval
    // drain's load can take it.
    tokio::time::timeout(Duration::from_secs(3), h.store.load_entered.notified())
        .await
        .expect(
            "start-instance.v1's initial ledger read reached the pause before the interval drain",
        );
    outcome(&h.call("stop-instance.v1", args()).await, "succeeded");
    h.store.resume_load.notify_one();
    outcome(
        &wait_support::future(
            "cancelled run reply after ledger read",
            wait_support::HANG,
            run,
        )
        .await
        .unwrap(),
        "failed",
    );
    assert!(h.backend.starts.load(Ordering::SeqCst) == 0);
    assert!(h.backend.runs.lock().unwrap().is_empty());
    h.close().await;
}

#[tokio::test]
async fn unreadable_ledger_stop_still_cancels_inflight_start() {
    let h = Harness::new().await;
    h.backend.block.store(true, Ordering::SeqCst);
    let peer = h.client.peer().clone();
    let run = tokio::spawn(async move {
        peer.call_tool(call("start-instance.v1", run_args()))
            .await
            .unwrap()
    });
    wait_support::future(
        "entered notification",
        wait_support::HANG,
        h.backend.entered.notified(),
    )
    .await;
    h.store.fail_load.store(true, Ordering::SeqCst);
    outcome(&h.call("stop-instance.v1", args()).await, "unknown");
    outcome(&run.await.unwrap(), "failed");
    assert!(h.backend.launches.load(Ordering::SeqCst) == 0);
    assert!(h.backend.stops.load(Ordering::SeqCst) > 0);
    h.close().await;
}
#[tokio::test]
async fn startup_sweeps_both_ledger_runs_and_unrecorded_backend_runs() {
    let directory = tempfile::tempdir().unwrap();
    let store = Arc::new(FileStore::new(directory.path().join("ledger.json")));
    let backend = Arc::new(FakeBackend::default());
    let orphan = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
    backend.seed(ID);
    backend.seed(orphan);
    store.save(&record(ID)).await.unwrap();
    let server = Server::new(
        backend.clone(),
        store.clone(),
        Arc::new(FakeGate::default()),
        options(),
    )
    .await
    .unwrap();
    assert!(backend.runs.lock().unwrap().is_empty());
    let records = store.load().await.unwrap();
    assert!(
        records.len() == 2
            && records
                .iter()
                .all(|r| r.state == RunState::Stopped && !r.owed_stop)
    );
    assert!(backend.stops.load(Ordering::SeqCst) == 2);
    server.shutdown().await.unwrap();
}
#[tokio::test]
async fn interval_and_each_call_drain_owed_stops() {
    let h = Harness::with_options(Options {
        drain_interval: Duration::from_millis(60),
        ..options()
    })
    .await;
    outcome(&h.call("start-instance.v1", run_args()).await, "succeeded");
    h.backend.unavailable.store(true, Ordering::SeqCst);
    outcome(&h.call("stop-instance.v1", args()).await, "unknown");
    h.backend.unavailable.store(false, Ordering::SeqCst);
    // Kept at 3 s: the configured interval must not fall back to ordinary 30 s cleanup.
    eventually(
        "interval drain removes runs",
        Duration::from_secs(3),
        || h.backend.runs.lock().unwrap().is_empty(),
    )
    .await;
    // Kept at 3 s: the configured interval must persist cleanup before an ordinary 30 s retry.
    eventually(
        "interval drain clears obligations",
        Duration::from_secs(3),
        || {
            serde_json::from_slice::<Vec<RunRecord>>(&h.store.bytes())
                .unwrap()
                .iter()
                .all(|r| !r.owed_stop)
        },
    )
    .await;
    h.backend.seed(ID);
    let mut owed = record(ID);
    owed.owed_stop = true;
    h.store.save(&owed).await.unwrap();
    let answer = h.call("inspect-instance.v1", args()).await;
    outcome(&answer, "succeeded");
    assert!(answer.structured_content.unwrap()["state"] == "stopped");
    h.close().await;
}
#[tokio::test]
async fn current_config_revision_and_machine_reach_every_runtime_effect() {
    let h = Harness::new().await;
    for (name, args) in [
        ("start-instance.v1", run_args()),
        ("inspect-instance.v1", args()),
        ("stop-instance.v1", args()),
    ] {
        let mut wire = serde_json::to_value(call(name, args)).unwrap();
        wire["_meta"][names::key("config")] = json!({"new":true});
        wire["_meta"][names::key("revision")] = json!("r2");
        outcome(
            &h.client
                .call_tool(serde_json::from_value(wire).unwrap())
                .await
                .unwrap(),
            "succeeded",
        );
    }
    assert!(
        h.backend
            .contexts
            .lock()
            .unwrap()
            .iter()
            .all(|c| c.config == json!({"new":true})
                && c.revision == "r2"
                && c.machine == machine())
    );
    h.close().await;
}
#[tokio::test]
async fn staging_start_and_gate_failures_never_leave_unaccounted_trees() {
    for failure in 0..3 {
        let h = Harness::new().await;
        match failure {
            0 => h.backend.fail_stage.store(true, Ordering::SeqCst),
            1 => h.backend.fail_start.store(true, Ordering::SeqCst),
            _ => h.gate.fail.store(true, Ordering::SeqCst),
        }
        outcome(&h.call("start-instance.v1", run_args()).await, "failed");
        assert!(h.backend.runs.lock().unwrap().is_empty());
        for marker in markers() {
            assert!(
                !String::from_utf8_lossy(&h.store.bytes()).contains(&marker),
                "sensitive ledger"
            );
        }
        h.close().await;
    }
}
#[tokio::test]
async fn provider_transport_loss_stops_all_held_runs() {
    let h = Harness::new().await;
    outcome(&h.call("start-instance.v1", run_args()).await, "succeeded");
    let backend = h.backend.clone();
    h.close().await;
    assert!(backend.runs.lock().unwrap().is_empty());
}

#[tokio::test]
async fn transport_loss_with_unreadable_ledger_closes_gate_and_stops_tree() {
    let h = Harness::new().await;
    outcome(&h.call("start-instance.v1", run_args()).await, "succeeded");
    let backend = h.backend.clone();
    let store = h.store.clone();
    let handle = h.gate.handles.lock().unwrap()[0].clone();
    store.fail_load.store(true, Ordering::SeqCst);
    let directory = h.finish().await;
    // Kept at 3 s: requested cleanup must close the gate before lifetime expiry can.
    tokio::time::timeout(Duration::from_secs(3), handle.ended())
        .await
        .expect("requested cleanup did not end the gate before lifetime expiry");
    assert!(backend.runs.lock().unwrap().is_empty());
    let records: Vec<RunRecord> = serde_json::from_slice(&store.bytes()).unwrap();
    assert!(records.len() == 1);
    assert!(records[0].state == RunState::Stopped && !records[0].owed_stop);
    drop(directory);
}

#[tokio::test]
async fn unreadable_ledger_stop_closes_gate_and_persists_owed_historical_and_call_machines() {
    let h = Harness::new().await;
    outcome(&h.call("start-instance.v1", run_args()).await, "succeeded");
    let handle = h.gate.handles.lock().unwrap()[0].clone();
    h.store.fail_load.store(true, Ordering::SeqCst);
    h.backend.unavailable.store(true, Ordering::SeqCst);
    let mut input = args();
    input["facts"]["hostname"] = json!("new-machine");
    input["machine"] = json!("new-machine");
    input["instance"] = json!("different");
    outcome(&h.call("stop-instance.v1", input).await, "unknown");
    assert!(!handle.close.is_cancelled());
    outcome(&h.call("stop-instance.v1", args()).await, "unknown");
    // Kept at 3 s: requested cleanup must close the gate before lifetime expiry can.
    tokio::time::timeout(Duration::from_secs(3), handle.ended())
        .await
        .expect("requested cleanup did not end the gate before lifetime expiry");
    let records: Vec<RunRecord> = serde_json::from_slice(&h.store.bytes()).unwrap();
    assert!(records.len() == 2 && records.iter().all(|r| r.owed_stop));
    assert!(
        records
            .iter()
            .any(|r| r.context.machine_id == machine().hostname)
    );
    assert!(
        records
            .iter()
            .any(|r| r.context.machine_id == "new-machine")
    );
    let backend = h.backend.clone();
    let store = h.store.clone();
    let directory = h.finish().await;
    store.fail_load.store(false, Ordering::SeqCst);
    backend.unavailable.store(false, Ordering::SeqCst);
    assert!(
        drain_owed_stops(backend.as_ref(), store.as_ref())
            .await
            .unwrap()
            == 2
    );
    assert!(store.load().await.unwrap().iter().all(|r| !r.owed_stop));
    assert!(backend.runs.lock().unwrap().is_empty());
    drop(directory);
}

#[tokio::test]
async fn unreadable_ledger_stop_still_stops_tree_when_writes_succeed() {
    let h = Harness::new().await;
    outcome(&h.call("start-instance.v1", run_args()).await, "succeeded");
    h.store.fail_load.store(true, Ordering::SeqCst);
    outcome(&h.call("stop-instance.v1", args()).await, "unknown");
    assert!(h.backend.runs.lock().unwrap().is_empty());
    let records: Vec<RunRecord> = serde_json::from_slice(&h.store.bytes()).unwrap();
    assert!(records.len() == 1 && records[0].state == RunState::Stopped && !records[0].owed_stop);
    h.close().await;
}

#[tokio::test]
async fn inspect_and_stop_refresh_current_machine_labels_but_preserve_historical_hosts() {
    let h = Harness::new().await;
    let mut historical = record(ID);
    historical.context.machine_id = "historical-machine".into();
    historical.context.instance = "historical-machine".into();
    historical.context.machine.hostname = "historical-machine".into();
    historical
        .context
        .machine
        .labels
        .insert("status".into(), "historical".into());
    h.store.save(&historical).await.unwrap();
    let mut run = run_args();
    run["facts"]["labels"] = json!({"status":"at-run"});
    outcome(&h.call("start-instance.v1", run).await, "succeeded");
    for (name, status) in [
        ("inspect-instance.v1", "at-inspect"),
        ("stop-instance.v1", "at-stop"),
    ] {
        h.backend.contexts.lock().unwrap().clear();
        let mut input = args();
        input["facts"]["labels"] = json!({"status":status});
        outcome(&h.call(name, input).await, "succeeded");
        let contexts = h.backend.contexts.lock().unwrap();
        assert!(
            contexts
                .iter()
                .any(|c| c.machine.hostname == machine().hostname)
        );
        assert!(contexts.iter().all(|c| c.machine_id == "test-machine"));
        for context in contexts.iter() {
            let expected = if context.machine.hostname == machine().hostname {
                status
            } else {
                "historical"
            };
            assert!(context.machine.labels.get("status").map(String::as_str) == Some(expected));
        }
    }
    h.close().await;
}
#[tokio::test]
async fn concurrent_runs_start_once() {
    let h = Harness::new().await;
    let mut tasks = Vec::new();
    for _ in 0..8 {
        let peer = h.client.peer().clone();
        tasks.push(tokio::spawn(async move {
            peer.call_tool(call("start-instance.v1", run_args()))
                .await
                .unwrap()
        }));
    }
    let mut outputs = Vec::new();
    for task in tasks {
        let answer = task.await.unwrap();
        outcome(&answer, "succeeded");
        outputs.push(answer.structured_content);
    }
    assert_eq!(
        outputs
            .iter()
            .filter(|o| o.as_ref().unwrap()["existing"] == false)
            .count(),
        1
    );
    for o in &mut outputs {
        o.as_mut().unwrap()["existing"] = json!(true);
    }
    assert!(outputs.iter().all(|o| o == &outputs[0]));
    assert!(h.backend.launches.load(Ordering::SeqCst) == 1);
    h.close().await;
}
#[tokio::test]
async fn missing_metadata_unknown_tool_and_environment_collisions_fail_safely() {
    let h = Harness::new().await;
    let mut missing = serde_json::to_value(call("start-instance.v1", run_args())).unwrap();
    missing["_meta"]
        .as_object_mut()
        .unwrap()
        .remove(&names::key("config"));
    let reply = h
        .client
        .call_tool(serde_json::from_value(missing).unwrap())
        .await
        .unwrap();
    outcome(&reply, "failed");
    let wire = serde_json::to_value(reply).unwrap();
    assert_eq!(wire["_meta"][names::key("cause")], "metadata");
    assert_eq!(
        wire["content"][0]["text"],
        "Malformed provider metadata (IFC-055). Supply the provider object, current config, revision and qualified operation."
    );
    outcome(&h.call("other.v1", json!({})).await, "failed");
    for key in [
        "PRIVATE",
        names::CONTROLLER_URL_VARIABLE,
        names::IDENTITY_DIR_VARIABLE,
    ] {
        let mut value = run_args();
        value["environment"][key] = json!("overlap");
        if key == "PRIVATE" {
            value["secrets"] = json!({"environment":{"PRIVATE":"withheld"}});
        }
        outcome(&h.call("start-instance.v1", value).await, "failed");
    }
    assert!(h.backend.starts.load(Ordering::SeqCst) == 0);
    h.close().await;
}

#[derive(Clone, Default)]
struct LogCapture(Arc<std::sync::Mutex<Vec<u8>>>);
impl std::io::Write for LogCapture {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
#[tokio::test]
async fn secrets_and_identity_never_enter_records_logs_or_answers_even_at_trace() {
    let directory = tempfile::tempdir().unwrap();
    let store = Arc::new(FileStore::new(directory.path().join("ledger.json")));
    let backend = Arc::new(FakeBackend::default());
    let gate = Arc::new(FakeGate::default());
    let server = Server::new(backend.clone(), store.clone(), gate, options())
        .await
        .unwrap();
    let logs = LogCapture::default();
    let writer = logs.clone();
    let (client, transport) = tokio::io::duplex(65536);
    // Keep all server tasks on a dedicated thread with a trace-level subscriber. The client
    // is intentionally outside this subscriber: its outgoing request owns the test inputs.
    let thread = std::thread::spawn(move || {
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::TRACE)
            .with_ansi(false)
            .without_time()
            .with_writer(move || writer.clone())
            .finish();
        let _subscriber = tracing::subscriber::set_default(subscriber);
        // While one dispatcher is registered, tracing-core takes a new callsite's interest from
        // the default of the thread that reaches it first. Other tests reach the server's
        // callsites on threads with no subscriber, which caches them as never enabled, and this
        // thread then captures nothing. With a second dispatcher registered, every callsite asks
        // all of them, so this capture sees each event whichever thread came first.
        let _every_callsite = tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default());
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(server.serve_transport(transport))
            .unwrap();
    });
    let client = ().serve(client).await.unwrap();
    for (name, args) in [
        ("start-instance.v1", run_args()),
        ("inspect-instance.v1", args()),
        ("stop-instance.v1", args()),
    ] {
        outcome(
            &client.call_tool(call(name, args)).await.unwrap(),
            "succeeded",
        );
    }
    // rmcp may log answers. Exercise rejected runtime reasons at trace level too.
    let input = run_args();
    let mut sensitive_values: Vec<String> =
        [&input["identity"]["gate"], &input["identity"]["workload"]]
            .into_iter()
            .flat_map(|bindings| bindings.as_object().unwrap().values())
            .map(|value| value.as_str().unwrap().to_owned())
            .collect();
    let mut multiline = input.clone();
    let filename = schemas::identity_file_names()[0];
    // No other binding contains this marker or the whole normalized file content.
    let content = format!("{}\nidentity-file-continuation", markers()[0]);
    multiline["identity"]["workload"][filename] = json!(content);
    sensitive_values.push(content.replace('\n', " "));
    for (i, value) in sensitive_values.iter().enumerate() {
        for staging in [true, false] {
            backend.fail_stage.store(staging, Ordering::SeqCst);
            backend.fail_start.store(!staging, Ordering::SeqCst);
            let reason = format!("runtime refused {value}");
            *backend.stage_reason.lock().unwrap() = Some(reason.clone());
            *backend.start_reason.lock().unwrap() = Some(reason);
            let mut input = if i == sensitive_values.len() - 1 {
                multiline.clone()
            } else {
                input.clone()
            };
            input["instance"] = json!(format!("attempt-{i}-{staging}"));
            outcome(
                &client
                    .call_tool(call("start-instance.v1", input))
                    .await
                    .unwrap(),
                "failed",
            );
        }
    }
    client.cancel().await.unwrap();
    thread.join().unwrap();
    let logs = logs.0.lock().unwrap();
    assert!(!logs.is_empty(), "capture must exercise logging");
    // rmcp 3.9.0 logs each request it receives at debug: a capture without that line is partial.
    assert!(
        String::from_utf8_lossy(&logs).contains("received request"),
        "capture must see rmcp's request line"
    );
    for marker in markers() {
        assert!(
            !String::from_utf8_lossy(&logs).contains(&marker),
            "sensitive log line"
        );
        assert!(
            !String::from_utf8_lossy(&store.bytes()).contains(&marker),
            "sensitive durable record"
        );
    }
}
#[tokio::test]
async fn held_unknown_run_keeps_gate_url_and_starts_nothing() {
    let h = Harness::new().await;
    let started = h.call("start-instance.v1", run_args()).await;
    h.backend.unknown.store(true, Ordering::SeqCst);
    outcome(&h.call("start-instance.v1", run_args()).await, "unknown");
    let inspected = h.call("inspect-instance.v1", args()).await;
    outcome(&inspected, "succeeded");
    assert!(inspected.structured_content.as_ref().unwrap()["state"] == "unknown");
    assert!(
        inspected.structured_content.as_ref().unwrap()["url"]
            == started.structured_content.as_ref().unwrap()["url"]
    );
    assert!(h.backend.starts.load(Ordering::SeqCst) == 1);
    // Direct shutdown remains usable without a client call.
    h.server.shutdown().await.unwrap();
    h.close().await;
}

#[tokio::test]
async fn store_failures_do_not_launch_or_prevent_tree_stop_and_inspection_stays_succeeded() {
    let h = Harness::new().await;
    h.store.fail_save.store(true, Ordering::SeqCst);
    outcome(&h.call("start-instance.v1", run_args()).await, "failed");
    assert!(h.backend.starts.load(Ordering::SeqCst) == 0);
    h.store.fail_save.store(false, Ordering::SeqCst);
    outcome(&h.call("start-instance.v1", run_args()).await, "succeeded");
    h.store.fail_load.store(true, Ordering::SeqCst);
    let inspected = h.call("inspect-instance.v1", args()).await;
    outcome(&inspected, "succeeded");
    assert!(inspected.structured_content.unwrap()["state"] == "unknown");
    h.store.fail_load.store(false, Ordering::SeqCst);
    h.store.fail_save.store(true, Ordering::SeqCst);
    outcome(&h.call("stop-instance.v1", args()).await, "unknown");
    assert!(h.backend.runs.lock().unwrap().is_empty());
    h.store.fail_save.store(false, Ordering::SeqCst);
    h.close().await;
}
#[tokio::test]
async fn old_lifetime_task_cannot_stop_new_run_or_restore_old_configuration() {
    let h = Harness::new().await;
    outcome(&h.call("start-instance.v1", run_args()).await, "succeeded");
    let before = h.backend.contexts.lock().unwrap().len();
    let mut stop = serde_json::to_value(call("stop-instance.v1", args())).unwrap();
    stop["_meta"][names::key("revision")] = json!("new-revision");
    outcome(
        &h.client
            .call_tool(serde_json::from_value(stop).unwrap())
            .await
            .unwrap(),
        "succeeded",
    );
    // Yield until the cancelled lifetime task has had a chance to acquire the lock.
    for _ in 0..10 {
        tokio::task::yield_now().await;
    }
    assert!(
        h.backend.contexts.lock().unwrap()[before..]
            .iter()
            .all(|c| c.revision == "new-revision")
    );
    outcome(&h.call("start-instance.v1", fresh()).await, "succeeded");
    assert!(h.backend.runs.lock().unwrap().contains_key(ID));
    h.close().await;
}

#[test]
fn command_declaration_uses_the_specification_path_rule() {
    let mut declaration = FakeBackend::default().declaration();
    for program in ["server", r"name\with\backslashes", "/absolute/server"] {
        assert!(declaration.supports(&json!({"command":[program]}), &machine()));
    }
    for program in ["./server", "relative/server"] {
        assert!(!declaration.supports(&json!({"command":[program]}), &machine()));
    }
    declaration.command = false;
    assert!(!declaration.supports(&json!({"command":["server"]}), &machine()));
}

#[tokio::test]
async fn call_drain_refreshes_owed_contexts_and_preserves_other_host_machine() {
    let h = Harness::new().await;
    let mut current = record(ID);
    current.owed_stop = true;
    let mut other = current.clone();
    other.context.machine_id = "historical-machine".into();
    other.context.instance = "historical-machine".into();
    other.context.machine.hostname = "historical-machine".into();
    other
        .context
        .machine
        .labels
        .insert("status".into(), "historical".into());
    h.store.save(&current).await.unwrap();
    h.store.save(&other).await.unwrap();
    h.backend.unavailable.store(true, Ordering::SeqCst);
    let mut input = args();
    input["facts"]["labels"] = json!({"status":"fresh"});
    let mut wire = serde_json::to_value(call("inspect-instance.v1", input)).unwrap();
    wire["_meta"][names::key("config")] = json!({"changed":true});
    wire["_meta"][names::key("revision")] = json!("r2");
    h.backend.contexts.lock().unwrap().clear();
    outcome(
        &h.client
            .call_tool(serde_json::from_value(wire).unwrap())
            .await
            .unwrap(),
        "succeeded",
    );
    {
        let contexts = h.backend.contexts.lock().unwrap();
        assert_eq!(contexts.len(), 2);
        assert!(
            contexts
                .iter()
                .all(|c| c.revision == "r2" && c.config == json!({"changed":true}))
        );
        assert!(
            contexts
                .iter()
                .any(|c| c.machine_id == other.context.machine_id && c.machine.labels.is_empty())
        );
        assert!(
            contexts
                .iter()
                .filter(|c| c.machine.hostname == machine().hostname)
                .all(|c| c.machine.labels.get("status").map(String::as_str) == Some("fresh"))
        );
    }
    // Even a stale ledger must not overwrite what the call taught the server at shutdown.
    h.store.save(&current).await.unwrap();
    h.store.fail_load.store(true, Ordering::SeqCst);
    h.backend.contexts.lock().unwrap().clear();
    assert!(h.server.shutdown().await.is_err());
    assert!(
        h.backend
            .contexts
            .lock()
            .unwrap()
            .iter()
            .all(|c| c.revision == "r2")
    );
    h.close().await;
}

async fn unsaved_obligation_drains(interval: bool) {
    let h = Harness::with_options(Options {
        drain_interval: if interval {
            Duration::from_millis(60)
        } else {
            options().drain_interval
        },
        ..options()
    })
    .await;
    // A durable running record predates the lost intent. No gate is needed for this run.
    h.backend.seed(ID);
    h.store.save(&record(ID)).await.unwrap();
    h.store.fail_save.store(true, Ordering::SeqCst);
    h.backend.unavailable.store(true, Ordering::SeqCst);
    outcome(&h.call("stop-instance.v1", args()).await, "unknown");
    assert!(!h.store.load().await.unwrap()[0].owed_stop);
    h.store.fail_save.store(false, Ordering::SeqCst);
    h.backend.unavailable.store(false, Ordering::SeqCst);
    if interval {
        // Kept at 3 s: the configured interval must not fall back to the ordinary 30 s drain.
        eventually("unsaved obligation drain", Duration::from_secs(3), || {
            let records: Vec<RunRecord> = serde_json::from_slice(&h.store.bytes()).unwrap();
            records[0].state == RunState::Stopped && !records[0].owed_stop
        })
        .await;
    } else {
        let result = h.call("inspect-instance.v1", args()).await;
        outcome(&result, "succeeded");
        assert!(result.structured_content.unwrap()["state"] == "stopped");
    }
    assert!(h.backend.runs.lock().unwrap().is_empty());
    let records = h.store.load().await.unwrap();
    assert!(records[0].state == RunState::Stopped && !records[0].owed_stop);
    h.close().await;
}
#[tokio::test]
async fn unsaved_obligation_is_retried_by_call_drain() {
    unsaved_obligation_drains(false).await;
}
#[tokio::test]
async fn unsaved_obligation_is_retried_by_interval_drain() {
    unsaved_obligation_drains(true).await;
}
#[tokio::test]
async fn unsaved_obligation_blocks_start_and_inspection_even_when_observed_stopped() {
    let h = Harness::new().await;
    h.store.fail_save.store(true, Ordering::SeqCst);
    h.backend.unavailable.store(true, Ordering::SeqCst);
    outcome(&h.call("stop-instance.v1", args()).await, "unknown");
    // Backend state says stopped, and no durable obligation exists.
    let inspected = h.call("inspect-instance.v1", args()).await;
    assert!(inspected.structured_content.unwrap()["state"] == "unknown");
    outcome(&h.call("start-instance.v1", run_args()).await, "unknown");
    assert!(h.backend.starts.load(Ordering::SeqCst) == 0);
    // A confirmed stop clears the obligation even while the final write is pending.
    // INST-010 still forbids starting the ended ID once the store recovers.
    h.backend.unavailable.store(false, Ordering::SeqCst);
    let stopped = h.call("stop-instance.v1", args()).await;
    outcome(&stopped, "unknown");
    assert_eq!(stopped.structured_content.unwrap()["state"], "unknown");
    h.store.fail_save.store(false, Ordering::SeqCst);
    outcome(&h.call("start-instance.v1", run_args()).await, "failed");
    outcome(&h.call("start-instance.v1", fresh()).await, "succeeded");
    h.close().await;
}
#[tokio::test]
async fn startup_write_failure_still_stops_every_reported_run_and_refuses_construction() {
    let directory = tempfile::tempdir().unwrap();
    let store = Arc::new(FileStore::new(directory.path().join("ledger.json")));
    let backend = Arc::new(FakeBackend::default());
    for id in [
        ID,
        "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb",
        "cccccccc-cccc-4ccc-8ccc-cccccccccccc",
    ] {
        backend.seed(id);
    }
    store.fail_save.store(true, Ordering::SeqCst);
    let result = Server::new(
        backend.clone(),
        store,
        Arc::new(FakeGate::default()),
        options(),
    )
    .await;
    assert!(result.is_err());
    assert!(backend.stops.load(Ordering::SeqCst) == 3);
    assert!(backend.runs.lock().unwrap().is_empty());
}
#[tokio::test]
async fn startup_stop_failures_with_saved_intents_still_serve() {
    let directory = tempfile::tempdir().unwrap();
    let store = Arc::new(FileStore::new(directory.path().join("ledger.json")));
    let backend = Arc::new(FakeBackend::default());
    backend.seed(ID);
    backend.unavailable.store(true, Ordering::SeqCst);
    let server = Server::new(
        backend.clone(),
        store.clone(),
        Arc::new(FakeGate::default()),
        options(),
    )
    .await
    .unwrap();
    assert!(store.load().await.unwrap()[0].owed_stop);
    assert!(server.shutdown().await.is_err());
}
#[tokio::test]
async fn recovered_context_survives_unreadable_ledger_before_any_call() {
    let directory = tempfile::tempdir().unwrap();
    let store = Arc::new(FileStore::new(directory.path().join("ledger.json")));
    let backend = Arc::new(FakeBackend::default());
    backend.seed(ID);
    backend.unavailable.store(true, Ordering::SeqCst);
    let server = Server::new(
        backend.clone(),
        store.clone(),
        Arc::new(FakeGate::default()),
        options(),
    )
    .await
    .unwrap();
    backend.unavailable.store(false, Ordering::SeqCst);
    store.fail_load.store(true, Ordering::SeqCst);
    let before = backend.stops.load(Ordering::SeqCst);
    assert!(server.shutdown().await.is_err());
    assert!(backend.stops.load(Ordering::SeqCst) == before + 1);
    assert!(backend.runs.lock().unwrap().is_empty());
}

#[tokio::test]
async fn startup_final_state_write_failure_refuses_construction() {
    let directory = tempfile::tempdir().unwrap();
    let store = Arc::new(FileStore::new(directory.path().join("ledger.json")));
    let backend = Arc::new(FakeBackend::default());
    backend.seed(ID);
    store.fail_stopped_save.store(true, Ordering::SeqCst);
    let result = Server::new(
        backend.clone(),
        store.clone(),
        Arc::new(FakeGate::default()),
        options(),
    )
    .await;
    assert!(result.is_err());
    assert!(backend.runs.lock().unwrap().is_empty());
    assert!(store.load().await.unwrap()[0].owed_stop);
}
#[tokio::test]
async fn startup_read_failure_still_stops_inventory_and_refuses_construction() {
    let directory = tempfile::tempdir().unwrap();
    let store = Arc::new(FileStore::new(directory.path().join("ledger.json")));
    let backend = Arc::new(FakeBackend::default());
    backend.seed(ID);
    store.fail_load.store(true, Ordering::SeqCst);
    let result = Server::new(
        backend.clone(),
        store,
        Arc::new(FakeGate::default()),
        options(),
    )
    .await;
    assert!(result.is_err());
    assert!(backend.stops.load(Ordering::SeqCst) == 1);
    assert!(backend.runs.lock().unwrap().is_empty());
}
#[tokio::test]
async fn interval_drain_preserves_fresher_context_than_saved_ledger() {
    let h = Harness::with_options(Options {
        drain_interval: Duration::from_millis(60),
        ..options()
    })
    .await;
    // Only a recognized ID can refresh a cleanup context (INST-008).
    // The inspection must find a live unit for the later stop to be necessary.
    h.backend.seed(ID);
    h.store.save(&record(ID)).await.unwrap();
    let mut input = args();
    input["facts"]["labels"] = json!({"status":"fresh"});
    let mut wire = serde_json::to_value(call("inspect-instance.v1", input)).unwrap();
    wire["_meta"][names::key("config")] = json!({"changed":true});
    wire["_meta"][names::key("revision")] = json!("r2");
    outcome(
        &h.client
            .call_tool(serde_json::from_value(wire).unwrap())
            .await
            .unwrap(),
        "succeeded",
    );
    let mut stale = record(ID);
    stale.owed_stop = true;
    h.backend.contexts.lock().unwrap().clear();
    h.store.save(&stale).await.unwrap();
    // Kept at 3 s: the configured interval must not fall back to the ordinary 30 s drain.
    eventually("interval stop invocation", Duration::from_secs(3), || {
        h.backend.stops.load(Ordering::SeqCst) > 0
    })
    .await;
    assert!(
        h.backend
            .contexts
            .lock()
            .unwrap()
            .iter()
            .all(|c| c.revision == "r2"
                && c.config == json!({"changed":true})
                && c.machine.labels.get("status").map(String::as_str) == Some("fresh"))
    );
    h.close().await;
}

#[tokio::test]
async fn waiting_drain_rechecks_memory_after_confirmed_stop_clears_unsaved_obligation() {
    let h = Harness::new().await;
    h.store.fail_save.store(true, Ordering::SeqCst);
    h.backend.unavailable.store(true, Ordering::SeqCst);
    outcome(&h.call("stop-instance.v1", args()).await, "unknown");
    h.backend.unavailable.store(false, Ordering::SeqCst);
    h.backend.pause_next_stop.store(true, Ordering::SeqCst);
    let before = h.backend.stops.load(Ordering::SeqCst);
    let first = h.client.call_tool(call("inspect-instance.v1", args()));
    let check = async {
        h.backend.stop_entered.notified().await;
        let loads = h.store.loads.load(Ordering::SeqCst);
        let second = h.client.call_tool(call("inspect-instance.v1", args()));
        let release = async {
            // Kept at 3 s: the second inspection must load before an unrelated interval drain can do so.
            eventually(
                "ledger reload during concurrent drain",
                Duration::from_secs(3),
                || h.store.loads.load(Ordering::SeqCst) > loads,
            )
            .await;
            h.backend.resume_stop.notify_one();
        };
        let (second, ()) = tokio::join!(second, release);
        outcome(&second.unwrap(), "succeeded");
    };
    // Kept at 3 s: both inspections must finish without an unrelated interval drain.
    let (first, ()) =
        tokio::time::timeout(Duration::from_secs(3), async { tokio::join!(first, check) })
            .await
            .expect("concurrent inspections waited for unrelated interval cleanup");
    let first = first.unwrap();
    assert!(first.structured_content.unwrap()["state"] == "unknown");
    assert!(h.backend.stops.load(Ordering::SeqCst) == before + 1);
    h.store.fail_save.store(false, Ordering::SeqCst);
    h.close().await;
}
#[tokio::test]
async fn run_whose_own_drain_clears_owed_stop_proceeds() {
    let h = Harness::new().await;
    h.backend.seed(ID);
    let mut owed = record(ID);
    owed.owed_stop = true;
    h.store.save(&owed).await.unwrap();
    let result = h.call("start-instance.v1", fresh()).await;
    outcome(&result, "succeeded");
    assert!(h.backend.stops.load(Ordering::SeqCst) == 1);
    assert!(h.backend.starts.load(Ordering::SeqCst) == 1);
    assert!(*h.backend.call_order.lock().unwrap() == [("stop", ID.into()), ("start", ID.into())]);
    h.close().await;
}

#[tokio::test]
async fn run_whose_own_drain_cannot_clear_owed_stop_names_it_and_starts_nothing() {
    let h = Harness::new().await;
    h.backend.seed(ID);
    let mut owed = record(ID);
    owed.owed_stop = true;
    h.store.save(&owed).await.unwrap();
    h.backend.unavailable.store(true, Ordering::SeqCst);
    owed_stop_unknown(
        &h.call("start-instance.v1", run_args()).await,
        &[(ID, "test-machine")],
    );
    assert!(h.backend.stops.load(Ordering::SeqCst) == 1);
    assert!(h.backend.stages.load(Ordering::SeqCst) == 0);
    assert!(h.backend.starts.load(Ordering::SeqCst) == 0);
    assert!(h.backend.runs.lock().unwrap().contains_key(ID));
    h.backend.unavailable.store(false, Ordering::SeqCst);
    h.close().await;
}

#[tokio::test]
async fn unknown_run_names_own_historical_stops_and_other_stops_on_call_machine() {
    for unsaved in [false, true] {
        let h = Harness::new().await;
        let mut historical = record(ID);
        historical.context.machine_id = "historical-machine".into();
        historical.context.instance = "historical-machine".into();
        historical.context.machine.hostname = "historical-machine".into();
        historical.owed_stop = true;
        h.store.save(&historical).await.unwrap();
        h.store.fail_save.store(unsaved, Ordering::SeqCst);
        h.backend.unavailable.store(true, Ordering::SeqCst);
        outcome(&h.call("stop-instance.v1", args()).await, "unknown");
        let mut other = args();
        other["object"] = json!(SECOND_ID);
        other["instance"] = json!(SECOND_ID);
        outcome(&h.call("stop-instance.v1", other).await, "unknown");
        owed_stop_unknown(
            &h.call("start-instance.v1", run_args()).await,
            &[
                (ID, "test-machine"),
                (ID, "historical-machine"),
                (SECOND_ID, "test-machine"),
            ],
        );
        assert!(h.backend.stages.load(Ordering::SeqCst) == 0);
        assert!(h.backend.starts.load(Ordering::SeqCst) == 0);
        h.store.fail_save.store(false, Ordering::SeqCst);
        h.backend.unavailable.store(false, Ordering::SeqCst);
        h.close().await;
    }
}

#[tokio::test]
async fn unreadable_own_state_names_every_other_owed_stop_on_call_machine() {
    for unsaved in [false, true] {
        for state_error in [false, true] {
            let h = Harness::new().await;
            h.backend.unavailable.store(true, Ordering::SeqCst);
            h.store.fail_save.store(unsaved, Ordering::SeqCst);
            outcome(&h.call("stop-instance.v1", args()).await, "unknown");
            let third_id = "cccccccc-cccc-4ccc-8ccc-cccccccccccc";
            let mut third = args();
            third["object"] = json!(third_id);
            third["instance"] = json!(third_id);
            outcome(&h.call("stop-instance.v1", third).await, "unknown");
            let mut elsewhere = args();
            let elsewhere_id = "dddddddd-dddd-4ddd-8ddd-dddddddddddd";
            elsewhere["object"] = json!(elsewhere_id);
            elsewhere["instance"] = json!(elsewhere_id);
            elsewhere["facts"]["hostname"] = json!("elsewhere");
            elsewhere["machine"] = json!("elsewhere");
            outcome(&h.call("stop-instance.v1", elsewhere).await, "unknown");
            h.backend.fail_state.store(state_error, Ordering::SeqCst);
            h.backend.unknown.store(!state_error, Ordering::SeqCst);
            let result = h.call("start-instance.v1", second_run_args()).await;
            owed_stop_unknown(&result, &[(ID, "test-machine"), (third_id, "test-machine")]);
            let wire = serde_json::to_value(result).unwrap();
            let message = wire["content"][0]["text"].as_str().unwrap();
            assert!(!message.contains(elsewhere_id));
            assert!(!message.contains("elsewhere"));
            assert!(h.backend.stages.load(Ordering::SeqCst) == 0);
            assert!(h.backend.starts.load(Ordering::SeqCst) == 0);
            h.store.fail_save.store(false, Ordering::SeqCst);
            h.backend.unavailable.store(false, Ordering::SeqCst);
            h.close().await;
        }
    }
}

#[tokio::test]
async fn stop_instance_cancels_start_paused_in_staging_or_start() {
    for staging in [true, false] {
        let h = Harness::new().await;
        h.backend.pause_next_stage.store(staging, Ordering::SeqCst);
        h.backend.pause_next_start.store(!staging, Ordering::SeqCst);
        let peer = h.client.peer().clone();
        let run = tokio::spawn(async move {
            peer.call_tool(call("start-instance.v1", run_args()))
                .await
                .unwrap()
        });
        // Kept at 3 s: stop-instance.v1 must cancel the operation before lifetime expiry can.
        tokio::time::timeout(Duration::from_secs(3), async {
            if staging {
                h.backend.stage_entered.notified().await;
            } else {
                h.backend.entered.notified().await;
            }
            outcome(&h.call("stop-instance.v1", args()).await, "succeeded");
            outcome(&run.await.unwrap(), "failed");
        })
        .await
        .expect("stop-instance.v1 did not cancel staging or start before lifetime expiry");
        assert!(h.backend.starts.load(Ordering::SeqCst) == usize::from(!staging));
        assert!(h.backend.launches.load(Ordering::SeqCst) == 0);
        assert!(h.backend.runs.lock().unwrap().is_empty());
        assert!(
            h.store
                .load()
                .await
                .unwrap()
                .iter()
                .all(|r| !r.owed_stop && r.state == RunState::Stopped)
        );
        h.close().await;
    }
}

#[tokio::test]
async fn stop_instance_during_own_drain_cancels_waiting_start() {
    let h = Harness::new().await;
    h.backend.seed(ID);
    let mut owed = record(ID);
    owed.owed_stop = true;
    h.store.save(&owed).await.unwrap();
    h.backend.pause_next_stop.store(true, Ordering::SeqCst);
    let peer = h.client.peer().clone();
    let run = tokio::spawn(async move {
        peer.call_tool(call("start-instance.v1", run_args()))
            .await
            .unwrap()
    });
    // Kept at 3 s: start-instance.v1's own drain must reach the paused stop before an unrelated interval
    // drain can do so.
    tokio::time::timeout(Duration::from_secs(3), h.backend.stop_entered.notified())
        .await
        .expect("start-instance.v1's own drain reached the paused stop before the interval drain");
    let loads = h.store.loads.load(Ordering::SeqCst);
    let peer = h.client.peer().clone();
    let stop = tokio::spawn(async move {
        peer.call_tool(call("stop-instance.v1", args()))
            .await
            .unwrap()
    });
    // A held claim lets stop-instance.v1 advance the epoch before waiting on the drain.
    // Kept at 3 s: stop-instance.v1 must load before an unrelated interval drain can do so.
    eventually(
        "ledger reload during own drain",
        Duration::from_secs(3),
        || h.store.loads.load(Ordering::SeqCst) > loads,
    )
    .await;
    h.backend.resume_stop.notify_one();
    wait_support::future(
        "stop and cancelled run replies",
        wait_support::HANG,
        async {
            outcome(&stop.await.unwrap(), "succeeded");
            outcome(&run.await.unwrap(), "failed");
        },
    )
    .await;
    assert!(h.backend.stages.load(Ordering::SeqCst) == 0);
    assert!(h.backend.starts.load(Ordering::SeqCst) == 0);
    assert!(h.backend.runs.lock().unwrap().is_empty());
    h.close().await;
}

#[tokio::test]
async fn another_calls_drain_before_operation_lock_does_not_cancel_start() {
    let h = Harness::new().await;
    h.backend.seed(ID);
    let mut owed = record(ID);
    owed.owed_stop = true;
    h.store.save(&owed).await.unwrap();
    h.store.pause_next_load.store(true, Ordering::SeqCst);
    let peer = h.client.peer().clone();
    let run = tokio::spawn(async move {
        peer.call_tool(call("start-instance.v1", fresh()))
            .await
            .unwrap()
    });
    // Kept at 3 s: start-instance.v1's initial ledger read must reach the pause before an unrelated interval
    // drain's load can take it.
    tokio::time::timeout(Duration::from_secs(3), h.store.load_entered.notified())
        .await
        .expect(
            "start-instance.v1's initial ledger read reached the pause before the interval drain",
        );
    let mut other = args();
    other["object"] = json!(SECOND_ID);
    other["instance"] = json!(SECOND_ID);
    outcome(&h.call("inspect-instance.v1", other).await, "succeeded");
    h.store.resume_load.notify_one();
    outcome(
        &wait_support::future("run reply after unrelated drain", wait_support::HANG, run)
            .await
            .unwrap(),
        "succeeded",
    );
    assert!(h.backend.stops.load(Ordering::SeqCst) == 1);
    assert!(h.backend.starts.load(Ordering::SeqCst) == 1);
    assert!(*h.backend.call_order.lock().unwrap() == [("stop", ID.into()), ("start", ID.into())]);
    h.close().await;
}

#[tokio::test]
async fn delayed_stop_cannot_cancel_a_successor_or_close_its_gate() {
    let h = Harness::new().await;
    outcome(&h.call("start-instance.v1", run_args()).await, "succeeded");
    outcome(&h.call("stop-instance.v1", args()).await, "succeeded");
    outcome(&h.call("start-instance.v1", run_args()).await, "failed");
    let mut next = run_args();
    next["instance"] = json!("successor");
    h.backend.entered.notified().await;
    h.backend.pause_next_start.store(true, Ordering::SeqCst);
    let start = h.call("start-instance.v1", next.clone());
    let delayed = async {
        h.backend.entered.notified().await;
        let stop = h.call("stop-instance.v1", args());
        let resume = async {
            tokio::time::sleep(Duration::from_millis(30)).await;
            h.backend.resume_start.notify_one();
        };
        let (reply, ()) = tokio::join!(stop, resume);
        outcome(&reply, "succeeded");
    };
    let (started, ()) = tokio::join!(start, delayed);
    outcome(&started, "succeeded");
    let incumbent = started.structured_content.unwrap();
    assert_eq!(incumbent["instance"], "successor");
    outcome(&h.call("stop-instance.v1", args()).await, "succeeded");
    let old = h
        .call("inspect-instance.v1", args())
        .await
        .structured_content
        .unwrap();
    assert!(old["state"] == "stopped" && old.get("url").is_none());
    next["instance"] = json!("another");
    let repeated = h
        .call("start-instance.v1", next)
        .await
        .structured_content
        .unwrap();
    assert!(
        repeated["existing"] == true
            && repeated["instance"] == "successor"
            && repeated["url"] == incumbent["url"]
    );
    assert_eq!(h.backend.launches.load(Ordering::SeqCst), 2);
    h.close().await;
}

#[tokio::test]
async fn address_aliases_extra_recipients_and_wrong_metadata_are_refused_before_effects() {
    let h = Harness::new().await;
    for name in [
        "Conduit_url",
        "CONDUIT_IDENTITY_DIR",
        "conduit_HOME",
        "CONDUIT_ISOLATION",
    ] {
        let mut start = run_args();
        start["environment"][name] = json!("reserved");
        outcome(&h.call("start-instance.v1", start).await, "failed");
    }
    for (recipient, file) in [("workload", "tls.key"), ("gate", "token")] {
        let mut start = run_args();
        start["identity"][recipient][file] = json!("misdirected");
        outcome(&h.call("start-instance.v1", start).await, "failed");
    }
    for field in [
        "filters",
        "serving",
        "conduit",
        "idempotencyKey",
        "operation",
    ] {
        let mut wire = serde_json::to_value(call("start-instance.v1", run_args())).unwrap();
        wire["_meta"][names::key(field)] = json!("wrong");
        let reply = h
            .client
            .call_tool(serde_json::from_value(wire).unwrap())
            .await
            .unwrap();
        outcome(&reply, "failed");
    }
    assert!(!schemas::valid("absent.v1", "inputSchema", &json!({})));
    assert_eq!(h.backend.stages.load(Ordering::SeqCst), 0);
    h.close().await;
}

#[test]
fn recheck_size_then_digest_on_each_unpack() {
    let archive = ArchiveDescriptor {
        digest: "sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad".into(),
        size: 3,
        urls: vec![],
    };
    assert_eq!(archive.verify(b"abc").unwrap(), b"abc");
    let size = archive.verify(b"ab").unwrap_err();
    assert!(size.contains("3 bytes, received 2") && !size.contains("digest"));
    let digest = archive.verify(b"abd").unwrap_err();
    assert!(digest.contains(&archive.digest) && digest.contains("received sha256:a52d"));
}

#[tokio::test]
async fn stop_while_gate_opens_closes_the_late_listener() {
    let h = Harness::new().await;
    h.gate.pause.store(true, Ordering::SeqCst);
    let start = h.call("start-instance.v1", run_args());
    let stop = async {
        h.gate.opening.notified().await;
        h.call("stop-instance.v1", args()).await
    };
    let (started, stopped) =
        wait_support::future("stop during gate open", wait_support::HANG, async {
            tokio::join!(start, stop)
        })
        .await;
    outcome(&started, "failed");
    outcome(&stopped, "succeeded");
    assert!(h.backend.runs.lock().unwrap().is_empty());
    assert!(
        h.store
            .load()
            .await
            .unwrap()
            .iter()
            .all(|r| r.state == RunState::Stopped && !r.owed_stop)
    );
    h.close().await;
}

#[tokio::test]
async fn a_hostname_never_substitutes_for_the_machine_id() {
    let h = Harness::new().await;
    outcome(&h.call("start-instance.v1", run_args()).await, "succeeded");
    let mut same = args();
    same["facts"]["hostname"] = json!("renamed");
    let seen = h
        .call("inspect-instance.v1", same)
        .await
        .structured_content
        .unwrap();
    assert_eq!(seen["state"], "running");
    let mut another = args();
    another["object"] = json!(SECOND_ID);
    let unrelated = h
        .call("inspect-instance.v1", another)
        .await
        .structured_content
        .unwrap();
    assert!(unrelated["state"] == "unknown" && unrelated.get("observedAt").is_none());
    let mut wrong = args();
    wrong["machine"] = json!("unrelated");
    let absent = h
        .call("inspect-instance.v1", wrong.clone())
        .await
        .structured_content
        .unwrap();
    assert!(absent["state"] == "unknown" && absent.get("url").is_none());
    // The ID is held on its own Machine: the stop is refused for another subject.
    let refused = h.call("stop-instance.v1", wrong).await;
    outcome(&refused, "failed");
    let wire = serde_json::to_value(&refused).unwrap();
    assert_eq!(wire["_meta"][names::key("cause")], "subject");
    assert_eq!(
        h.call("inspect-instance.v1", args())
            .await
            .structured_content
            .unwrap()["state"],
        "running"
    );
    h.close().await;
}

#[tokio::test]
async fn reopening_intent_before_or_after_the_backend_effect_never_replays_it() {
    for effect in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ledger");
        let mut intent = record(ID);
        intent.state = RunState::Unknown;
        FileStore::new(path.clone()).save(&intent).await.unwrap();
        let backend = Arc::new(FakeBackend::default());
        if effect {
            backend.seed(ID);
        }
        let store = Arc::new(FileStore::new(path));
        let server = Server::new(
            backend.clone(),
            store.clone(),
            Arc::new(FakeGate::default()),
            options(),
        )
        .await
        .unwrap();
        assert_eq!(backend.starts.load(Ordering::SeqCst), 0);
        assert!(backend.runs.lock().unwrap().is_empty());
        let recovered = store.load().await.unwrap();
        assert_eq!(recovered.len(), 1);
        assert!(
            recovered[0].same_run(&intent)
                && recovered[0].state == RunState::Stopped
                && !recovered[0].owed_stop
        );
        server.shutdown().await.unwrap();
    }
}
#[tokio::test]
async fn wrong_machine_inspection_does_not_prevent_reopen() {
    let h = Harness::new().await;
    outcome(&h.call("start-instance.v1", run_args()).await, "succeeded");
    let mut other = args();
    other["machine"] = json!("other-machine");
    let observation = h.call("inspect-instance.v1", other).await;
    assert_eq!(observation.structured_content.unwrap()["state"], "unknown");
    outcome(&h.call("stop-instance.v1", args()).await, "succeeded");
    let store = h.store.clone();
    let backend = h.backend.clone();
    let gate = h.gate.clone();
    let _dir = h.finish().await;
    let count = store.load().await.unwrap().len();
    assert!(
        Server::new(backend, store, gate, options()).await.is_ok(),
        "reopen refused after unrelated inspect, ledger has {count} records"
    );
}

#[tokio::test]
async fn diagnostic_for_malformed_start_identifies_rule_and_repair() {
    let h = Harness::new().await;
    let mut input = run_args();
    input.as_object_mut().unwrap().remove("instance");
    let result = h.call("start-instance.v1", input).await;
    outcome(&result, "failed");
    let wire = serde_json::to_value(result).unwrap();
    let message = wire["content"][0]["text"].as_str().unwrap();
    assert!(
        message.contains("IFC-055") && message.contains("Supply") && message.contains("Instance"),
        "missing deciding rule or repair on rejected start"
    );
}

#[tokio::test]
async fn stage_reason_must_not_echo_resolved_binding() {
    let h = Harness::new().await;
    let marker = "synthetic-binding-414";
    let mut input = run_args();
    input["environment"]["ORDINARY"] = json!(marker);
    h.backend.fail_stage.store(true, Ordering::SeqCst);
    *h.backend.stage_reason.lock().unwrap() = Some(format!("rejected {marker}"));
    let answer = h.call("start-instance.v1", input).await;
    outcome(&answer, "failed");
    assert!(
        !serde_json::to_string(&answer).unwrap().contains(marker),
        "resolved binding echoed"
    );
}

#[tokio::test]
async fn rejected_start_does_not_let_another_object_start_same_id_concurrently() {
    let h = Harness::new().await;
    h.backend.pause_next_state.store(true, Ordering::SeqCst);
    let (one, two) = tokio::join!(h.call("start-instance.v1", run_args()), async {
        h.backend.state_entered.notified().await;
        let mut other = run_args();
        other["object"] = json!(SECOND_ID);
        let reply = h.call("start-instance.v1", other).await;
        h.backend.resume_state.notify_one();
        reply
    });
    outcome(&one, "failed");
    outcome(&two, "succeeded");
    assert_eq!(h.backend.launches.load(Ordering::SeqCst), 1);
    let store = h.store.clone();
    let _dir = h.finish().await;
    let records = store.load().await.unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].object, SECOND_ID);
}

#[tokio::test]
async fn ended_stays_final_if_cleanup_unavailable_on_reopen() {
    let h = Harness::new().await;
    outcome(&h.call("start-instance.v1", run_args()).await, "succeeded");
    outcome(&h.call("stop-instance.v1", args()).await, "succeeded");
    let store = h.store.clone();
    let backend = h.backend.clone();
    let gate = h.gate.clone();
    let _dir = h.finish().await;
    let records = store.load().await.unwrap();
    assert_eq!(records.len(), 1);
    assert!(records[0].state == RunState::Stopped && !records[0].owed_stop);
    assert!(backend.inventory().await.unwrap().is_empty());
    backend.unavailable.store(true, Ordering::SeqCst);
    let server = Server::new(backend, store.clone(), gate, options())
        .await
        .unwrap();
    let after = store.load().await.unwrap();
    assert!(
        after[0].state == RunState::Stopped && !after[0].owed_stop,
        "reopen turned a confirmed end back into stop debt, state {:?} owed {}",
        after[0].state,
        after[0].owed_stop
    );
    server.shutdown().await.unwrap();
    assert!(!store.load().await.unwrap()[0].owed_stop);
}

#[tokio::test]
async fn observations_keep_time_refresh_routes_and_carry_terminal_facts() {
    let h = Harness::new().await;
    outcome(&h.call("start-instance.v1", run_args()).await, "succeeded");
    let inspect = || async {
        h.call("inspect-instance.v1", args())
            .await
            .structured_content
            .unwrap()
    };
    let initial = inspect().await;
    assert!(initial["observedAt"].is_string());
    h.backend.unknown.store(true, Ordering::SeqCst);
    let missed = inspect().await;
    assert_eq!(missed["state"], "unknown");
    assert_eq!(missed["observedAt"], initial["observedAt"]);
    h.backend.unknown.store(false, Ordering::SeqCst);
    *h.gate.handles.lock().unwrap()[0].url.lock().unwrap() = "https://127.0.0.1:54321/mcp".into();
    let changed = inspect().await;
    assert_eq!(changed["state"], "running");
    assert_ne!(initial["url"], changed["url"]);
    assert_eq!(changed["url"], "https://127.0.0.1:54321/mcp");
    assert_eq!(h.backend.launches.load(Ordering::SeqCst), 1);
    *h.backend.observation.lock().unwrap() = Some(Observation {
        state: RunState::Stopped,
        presence: Cleanup::Present,
        provider_id: Some("unit-1".into()),
        terminal: Some(Terminal {
            exit_code: Some(137),
            signal: Some(9),
            out_of_memory: Some(true),
            expired: Some(false),
        }),
    });
    let end = inspect().await;
    assert_eq!(end["providerId"], "unit-1");
    assert_eq!(end["exitCode"], 137);
    assert_eq!(end["signal"], 9);
    assert_eq!(end["outOfMemory"], true);
    assert_eq!(end["expired"], false);
    assert!(end.get("endCause").is_none() && end.get("url").is_none());
    // Terminal facts do not exempt a unit still present in inventory from removal.
    let backend = h.backend.clone();
    h.close().await;
    assert!(backend.runs.lock().unwrap().is_empty());
    assert_eq!(backend.stops.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_survivor_in_inventory_still_needs_cleanup_even_after_a_recorded_end() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(FileStore::new(dir.path().join("ledger")));
    let mut ended = record(ID);
    ended.state = RunState::Stopped;
    store.save(&ended).await.unwrap();
    let backend = Arc::new(FakeBackend::default());
    backend.seed(ID);
    let server = Server::new(
        backend.clone(),
        store.clone(),
        Arc::new(FakeGate::default()),
        options(),
    )
    .await
    .unwrap();
    assert!(backend.inventory().await.unwrap().is_empty());
    assert_eq!(backend.stops.load(Ordering::SeqCst), 1);
    server.shutdown().await.unwrap();
    assert_eq!(backend.stops.load(Ordering::SeqCst), 1);
    let records = store.load().await.unwrap();
    assert_eq!(records[0].state, RunState::Stopped);
    assert!(!records[0].owed_stop);
}

fn confirmed_end() -> RunRecord {
    let mut row = record(ID);
    row.state = RunState::Stopped;
    row
}

#[tokio::test]
async fn a_proved_end_read_after_startup_survives_transport_loss_and_an_unreadable_ledger() {
    let h = Harness::new().await;
    h.store.save(&confirmed_end()).await.unwrap();
    let answer = h.call("inspect-instance.v1", args()).await;
    assert_eq!(answer.structured_content.unwrap()["state"], "stopped");
    let before = h.store.bytes();
    h.store.fail_load.store(true, Ordering::SeqCst);
    h.backend.unavailable.store(true, Ordering::SeqCst);
    let store = h.store.clone();
    let backend = h.backend.clone();
    let _dir = h.finish().await;
    assert_eq!(backend.stops.load(Ordering::SeqCst), 0);
    assert_eq!(store.bytes(), before);
}

#[tokio::test]
async fn a_proved_end_first_seen_at_shutdown_needs_no_stop() {
    let h = Harness::new().await;
    h.store.save(&confirmed_end()).await.unwrap();
    h.backend.unavailable.store(true, Ordering::SeqCst);
    let before = h.store.bytes();
    h.server.shutdown().await.unwrap();
    assert_eq!(h.backend.stops.load(Ordering::SeqCst), 0);
    assert_eq!(h.store.bytes(), before);
    h.close().await;
}

#[tokio::test]
async fn a_proved_end_is_final_for_repeated_stops_and_the_standalone_drainer() {
    let h = Harness::new().await;
    outcome(&h.call("start-instance.v1", run_args()).await, "succeeded");
    outcome(&h.call("stop-instance.v1", args()).await, "succeeded");
    h.backend.unavailable.store(true, Ordering::SeqCst);
    let before = h.store.bytes();
    outcome(&h.call("stop-instance.v1", args()).await, "succeeded");
    let backend = h.backend.clone();
    let store = h.store.clone();
    let _dir = h.finish().await;
    assert_eq!(drain_owed_stops(&*backend, &*store).await.unwrap(), 0);
    assert_eq!(backend.stops.load(Ordering::SeqCst), 1);
    assert_eq!(store.bytes(), before);
}

#[tokio::test]
async fn a_proved_end_retries_only_storage_after_a_failed_intent_or_final_write() {
    for failed_intent in [false, true] {
        let h = Harness::new().await;
        outcome(&h.call("start-instance.v1", run_args()).await, "succeeded");
        h.store.fail_save.store(failed_intent, Ordering::SeqCst);
        h.store.fail_stopped_save.store(true, Ordering::SeqCst);
        outcome(&h.call("stop-instance.v1", args()).await, "unknown");
        assert!(h.backend.runs.lock().unwrap().is_empty());
        h.backend.unavailable.store(true, Ordering::SeqCst);
        h.store.fail_save.store(false, Ordering::SeqCst);
        // There is no longer a stop to perform, even while saving its proof fails.
        outcome(
            &h.call("start-instance.v1", second_run_args()).await,
            "succeeded",
        );
        h.store.fail_stopped_save.store(false, Ordering::SeqCst);
        outcome(&h.call("stop-instance.v1", args()).await, "succeeded");
        let rows = h.store.load().await.unwrap();
        let first = rows.iter().find(|r| r.object == ID).unwrap();
        assert_eq!(first.state, RunState::Stopped);
        assert!(!first.owed_stop);
        assert_eq!(h.backend.stops.load(Ordering::SeqCst), 1);
        h.backend.unavailable.store(false, Ordering::SeqCst);
        h.close().await;
    }
}

#[tokio::test]
async fn a_proved_end_at_channel_close_retries_only_storage_on_shutdown() {
    let h = Harness::new().await;
    outcome(&h.call("start-instance.v1", run_args()).await, "succeeded");
    h.store.fail_stopped_save.store(true, Ordering::SeqCst);
    h.backend.end_channel();
    eventually("lifetime stop", wait_support::HANG, || {
        h.backend.stops.load(Ordering::SeqCst) == 1
    })
    .await;
    h.backend.unavailable.store(true, Ordering::SeqCst);
    h.store.fail_stopped_save.store(false, Ordering::SeqCst);
    h.server.shutdown().await.unwrap();
    assert_eq!(h.backend.stops.load(Ordering::SeqCst), 1);
    let rows = h.store.load().await.unwrap();
    assert_eq!(rows[0].state, RunState::Stopped);
    assert!(!rows[0].owed_stop);
    h.close().await;
}

#[tokio::test]
async fn a_proved_end_before_launch_survives_a_failed_final_write() {
    let h = Harness::new().await;
    h.backend.fail_stage.store(true, Ordering::SeqCst);
    h.store.fail_stopped_save.store(true, Ordering::SeqCst);
    outcome(&h.call("start-instance.v1", run_args()).await, "failed");
    h.backend.unavailable.store(true, Ordering::SeqCst);
    h.store.fail_stopped_save.store(false, Ordering::SeqCst);
    h.server.shutdown().await.unwrap();
    assert_eq!(h.backend.stops.load(Ordering::SeqCst), 0);
    assert_eq!(h.store.load().await.unwrap()[0].state, RunState::Stopped);
    h.close().await;
}

#[tokio::test]
async fn a_proved_end_after_failed_launch_retries_only_the_write_on_interval() {
    for gate in [false, true] {
        let h = Harness::with_options(Options {
            drain_interval: Duration::from_millis(60),
            ..options()
        })
        .await;
        h.backend.fail_start.store(!gate, Ordering::SeqCst);
        h.gate.fail.store(gate, Ordering::SeqCst);
        h.store.fail_stopped_save.store(true, Ordering::SeqCst);
        outcome(&h.call("start-instance.v1", run_args()).await, "unknown");
        assert!(h.backend.runs.lock().unwrap().is_empty());
        h.backend.unavailable.store(true, Ordering::SeqCst);
        h.store.fail_stopped_save.store(false, Ordering::SeqCst);
        eventually("interval persists proof", Duration::from_secs(10), || {
            let rows: Vec<RunRecord> = serde_json::from_slice(&h.store.bytes()).unwrap();
            rows[0].state == RunState::Stopped && !rows[0].owed_stop
        })
        .await;
        assert_eq!(h.backend.stops.load(Ordering::SeqCst), 1);
        h.close().await;
    }
}

#[tokio::test]
async fn a_proved_end_reconciles_a_conflicting_debt_only_against_live_inventory() {
    let h = Harness::new().await;
    outcome(&h.call("stop-instance.v1", args()).await, "succeeded");
    h.backend.unavailable.store(true, Ordering::SeqCst);
    let mut stale = record(ID);
    stale.owed_stop = true;
    h.store.save(&stale).await.unwrap();
    h.backend.fail_presence.store(true, Ordering::SeqCst);
    let uncertain = h.call("inspect-instance.v1", args()).await;
    assert_eq!(uncertain.structured_content.unwrap()["state"], "unknown");
    outcome(&h.call("stop-instance.v1", args()).await, "unknown");
    assert!(h.store.load().await.unwrap()[0].owed_stop);
    h.backend.fail_presence.store(false, Ordering::SeqCst);
    let answer = h.call("inspect-instance.v1", args()).await;
    assert_eq!(answer.structured_content.unwrap()["state"], "stopped");
    assert!(!h.store.load().await.unwrap()[0].owed_stop);
    assert_eq!(h.backend.stops.load(Ordering::SeqCst), 1);
    h.close().await;
}

#[tokio::test]
async fn a_proved_end_from_inspection_survives_failed_cleanup_and_shutdown() {
    let h = Harness::new().await;
    h.store.save(&record(ID)).await.unwrap();
    h.backend.unavailable.store(true, Ordering::SeqCst);
    *h.backend.observation.lock().unwrap() = Some(Observation {
        state: RunState::Stopped,
        presence: Cleanup::Absent,
        provider_id: Some("unit-1".into()),
        terminal: Some(Terminal {
            exit_code: Some(0),
            ..Default::default()
        }),
    });
    for _ in 0..2 {
        let answer = h.call("inspect-instance.v1", args()).await;
        let data = answer.structured_content.unwrap();
        assert_eq!(data["state"], "stopped");
        assert_eq!(data["providerId"], "unit-1");
        assert_eq!(data["exitCode"], 0);
        h.backend.observation.lock().unwrap().take();
        h.backend.fail_state.store(true, Ordering::SeqCst);
    }
    outcome(&h.call("stop-instance.v1", args()).await, "succeeded");
    h.server.shutdown().await.unwrap();
    assert_eq!(h.backend.stops.load(Ordering::SeqCst), 0);
    let rows = h.store.load().await.unwrap();
    assert_eq!(rows[0].state, RunState::Stopped);
    assert!(!rows[0].owed_stop);
    h.close().await;
}

#[tokio::test]
async fn a_proved_end_of_an_incumbent_does_not_end_the_newly_probed_id() {
    let h = Harness::new().await;
    h.store.save(&record(ID)).await.unwrap();
    outcome(&h.call("start-instance.v1", fresh()).await, "succeeded");
    h.backend.unavailable.store(true, Ordering::SeqCst);
    outcome(&h.call("stop-instance.v1", args()).await, "succeeded");
    let rows = h.store.load().await.unwrap();
    assert_eq!(rows.len(), 2);
    assert!(
        rows.iter()
            .any(|r| r.context.instance == ID && r.state == RunState::Stopped && !r.owed_stop)
    );
    assert!(
        rows.iter()
            .any(|r| r.context.instance == "fresh" && r.state == RunState::Running)
    );
    assert_eq!(h.backend.stops.load(Ordering::SeqCst), 0);
    h.backend.unavailable.store(false, Ordering::SeqCst);
    h.close().await;
}

#[tokio::test]
async fn erasure_survives_a_lost_reply_and_never_repeats_an_ambiguous_effect() {
    for partial in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let mut effects = 0;
        for restart in [false, true] {
            let backend = Arc::new(FakeBackend::with_erasure(dir.path().to_owned()));
            let store = Arc::new(FileStore::new(dir.path().join("ledger.json")));
            if !restart {
                let mut row = record(ID);
                row.state = RunState::Stopped;
                assert!(store.save(&row).await.is_ok());
                std::fs::write(dir.path().join("generation"), ID).unwrap();
            }
            let server = Server::new(
                backend.clone(),
                store,
                Arc::new(FakeGate::default()),
                options(),
            )
            .await
            .unwrap();
            let (client, transport) = tokio::io::duplex(65536);
            let handle = tokio::spawn(async move { server.serve_transport(transport).await });
            let client = ().serve(client).await.unwrap();
            backend.unavailable.store(partial, Ordering::SeqCst);
            let input = json!({"resourceId":ID,"revision":"held","machine":"test-machine","runtimeIdentity":"test-runtime","instance":ID,"storage":ID});
            let invoke = async |args: serde_json::Value, invocation: &str| {
                let mut msg = serde_json::to_value(call("erase-resource.v1", args)).unwrap();
                let meta = &mut msg["_meta"];
                meta[names::key("invocation")] = json!(invocation);
                meta[names::key("caller")] = json!("root");
                meta["io.modelcontextprotocol/clientCapabilities"]["extensions"]
                    [names::extension()]["resourceErasure"] = json!("v1");
                client
                    .call_tool(serde_json::from_value(msg).unwrap())
                    .await
                    .unwrap()
            };
            for field in ["storage", "machine", "runtimeIdentity", "instance"] {
                let mut wrong = input.clone();
                wrong[field] = json!("foreign");
                outcome(&invoke(wrong, "one").await, "failed");
            }
            assert_eq!(backend.erasures.load(Ordering::SeqCst), 0);
            let reply = invoke(input.clone(), "one").await;
            outcome(&reply, if partial { "unknown" } else { "succeeded" });
            if !partial {
                let mut receipt = input.clone();
                receipt["invocation"] = json!("one");
                receipt["erased"] = json!(true);
                assert_eq!(reply.structured_content, Some(receipt));
            }
            let proof = invoke(input.clone(), "two").await;
            outcome(&proof, if partial { "unknown" } else { "succeeded" });
            if !partial {
                let proof = proof.structured_content.unwrap();
                assert_eq!(proof["invocation"], "two");
                assert_eq!(proof["verifiedAbsence"], true);
            }
            let mut changed = input;
            changed["revision"] = json!("later");
            outcome(&invoke(changed, "one").await, "unknown");
            if restart {
                backend.unavailable.store(false, Ordering::SeqCst);
                let fenced = || {
                    std::fs::read_dir(dir.path()).unwrap().any(|p| {
                        p.unwrap()
                            .file_name()
                            .to_string_lossy()
                            .starts_with("resource-")
                    })
                };
                assert!(fenced());
                let mut stop = fresh_args();
                stop["instance"] = json!("unrelated-stop");
                let _ = client
                    .call_tool(call("stop-instance.v1", stop))
                    .await
                    .unwrap();
                assert!(fenced());
                let next = client
                    .call_tool(call("start-instance.v1", fresh()))
                    .await
                    .unwrap();
                outcome(&next, if partial { "unknown" } else { "succeeded" });
                assert_eq!(fenced(), partial);
            }
            effects += backend.erasures.load(Ordering::SeqCst);
            client.cancel().await.unwrap();
            assert!(handle.await.unwrap().is_ok());
        }
        assert_eq!(effects, 1);
    }
}

#[tokio::test]
async fn erasure_checks_the_actual_volume_generation_before_intent() {
    let dir = tempfile::tempdir().unwrap();
    let backend = Arc::new(FakeBackend::with_erasure(dir.path().to_owned()));
    let store = Arc::new(FileStore::new(dir.path().join("ledger.json")));
    let mut row = record(ID);
    row.state = RunState::Stopped;
    assert!(store.save(&row).await.is_ok());
    std::fs::write(dir.path().join("generation"), SECOND_ID).unwrap();
    let server = Server::new(
        backend.clone(),
        store,
        Arc::new(FakeGate::default()),
        options(),
    )
    .await
    .unwrap();
    let (client, transport) = tokio::io::duplex(65536);
    let handle = tokio::spawn(async move { server.serve_transport(transport).await });
    let client = ().serve(client).await.unwrap();
    let input = json!({"resourceId":ID,"revision":"held","machine":"test-machine","runtimeIdentity":"test-runtime","instance":ID,"storage":ID});
    let mut msg = serde_json::to_value(call("erase-resource.v1", input)).unwrap();
    let meta = &mut msg["_meta"];
    meta[names::key("invocation")] = json!("one");
    meta[names::key("caller")] = json!("root");
    meta["io.modelcontextprotocol/clientCapabilities"]["extensions"][names::extension()]["resourceErasure"] =
        json!("v1");
    let result = client
        .call_tool(serde_json::from_value(msg.clone()).unwrap())
        .await
        .unwrap();
    assert_eq!(
        backend.erasures.load(Ordering::SeqCst),
        0,
        "replacement volume was erased"
    );
    outcome(&result, "failed");
    assert_eq!(
        serde_json::to_value(result).unwrap()["_meta"][names::key("partialEffect")],
        false
    );
    std::fs::write(dir.path().join("generation"), ID).unwrap();
    let retried = client
        .call_tool(serde_json::from_value(msg.clone()).unwrap())
        .await
        .unwrap();
    outcome(&retried, "succeeded");
    std::fs::write(dir.path().join("generation"), SECOND_ID).unwrap();
    let replaced = client
        .call_tool(serde_json::from_value(msg).unwrap())
        .await
        .unwrap();
    // Receipt replay with a replacement present is a definite refusal before removal.
    outcome(&replaced, "failed");
    let wire = serde_json::to_value(replaced).unwrap();
    assert_eq!(wire["_meta"][names::key("partialEffect")], true);
    assert_eq!(
        wire["_meta"][names::key("priorErasureReceipt")],
        retried.structured_content.unwrap()
    );
    assert!(
        wire["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("LIF-035")
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("generation")).unwrap(),
        SECOND_ID
    );
    assert_eq!(backend.erasures.load(Ordering::SeqCst), 1);
    let tools = client.list_all_tools().await.unwrap();
    let tool = serde_json::to_value(
        tools
            .iter()
            .find(|t| t.name == "erase-resource.v1")
            .unwrap(),
    )
    .unwrap();
    for field in ["inputSchema", "outputSchema"] {
        assert_eq!(tool[field]["additionalProperties"], false);
        assert_eq!(
            tool[field],
            schemas::schema("erase-resource.v1", field).unwrap()
        );
    }
    client.cancel().await.unwrap();
    assert!(handle.await.unwrap().is_ok());
}

#[tokio::test]
async fn erasure_attachment_refusal_releases_fence() {
    interrupted_erasure("attachment", "two").await;
}

#[tokio::test]
async fn erasure_partial_removal_allows_a_fresh_purge() {
    interrupted_erasure("partial", "two").await;
}

#[tokio::test]
async fn erasure_open_intent_continues_on_matching_repeat() {
    interrupted_erasure("intent", "one").await;
}

#[tokio::test]
async fn erasure_open_intent_is_reassigned_before_another_effect() {
    interrupted_erasure("intent", "two").await;
}

#[tokio::test]
async fn erasure_new_invocation_verifies_absence_after_interruption() {
    interrupted_erasure("removed", "two").await;
}

async fn interrupted_erasure(fault: &str, next: &str) {
    let dir = tempfile::tempdir().unwrap();
    let mut effects = 0;
    let input = json!({"resourceId":ID,"revision":"held","machine":"test-machine","runtimeIdentity":"test-runtime","instance":ID,"storage":ID});
    for restart in [false, true] {
        let backend = Arc::new(FakeBackend::with_erasure(dir.path().to_owned()));
        let store = Arc::new(FileStore::new(dir.path().join("ledger.json")));
        if !restart {
            let mut row = record(ID);
            row.state = RunState::Stopped;
            store.save(&row).await.unwrap();
            std::fs::write(dir.path().join("generation"), ID).unwrap();
            if fault == "partial" {
                std::fs::write(dir.path().join("removable-child"), b"before mount").unwrap();
            }
            backend
                .attached
                .store(fault == "attachment", Ordering::SeqCst);
            backend
                .interrupted
                .store(fault == "intent", Ordering::SeqCst);
            backend
                .lost_after_removal
                .store(fault == "removed", Ordering::SeqCst);
        }
        let server = Server::new(
            backend.clone(),
            store,
            Arc::new(FakeGate::default()),
            options(),
        )
        .await
        .unwrap();
        let (client, transport) = tokio::io::duplex(65536);
        let handle = tokio::spawn(async move { server.serve_transport(transport).await });
        let client = ().serve(client).await.unwrap();
        let invoke = async |invocation: &str| {
            let mut msg = serde_json::to_value(call("erase-resource.v1", input.clone())).unwrap();
            let meta = &mut msg["_meta"];
            meta[names::key("invocation")] = json!(invocation);
            meta[names::key("caller")] = json!("root");
            meta["io.modelcontextprotocol/clientCapabilities"]["extensions"][names::extension()]
                ["resourceErasure"] = json!("v1");
            client
                .call_tool(serde_json::from_value(msg).unwrap())
                .await
                .unwrap()
        };
        if !restart {
            let result = invoke("one").await;
            if matches!(fault, "attachment" | "partial") {
                outcome(&result, "failed");
                assert!(dir.path().join("generation").exists());
                assert!(!dir.path().join("removable-child").exists());
                assert_eq!(
                    serde_json::to_value(result).unwrap()["_meta"][names::key("partialEffect")],
                    fault == "partial"
                );
                assert!(!std::fs::read_dir(dir.path()).unwrap().any(|p| {
                    p.unwrap()
                        .file_name()
                        .to_string_lossy()
                        .starts_with("resource-")
                }));
            } else {
                outcome(&result, "unknown");
            }
        } else {
            if fault == "intent" && next == "two" {
                // The replacement invocation can itself lose a response.
                // Check the displaced invocation while the volume still exists.
                backend.interrupted.store(true, Ordering::SeqCst);
                outcome(&invoke(next).await, "unknown");
                backend.interrupted.store(false, Ordering::SeqCst);
                outcome(&invoke("one").await, "failed");
                assert!(dir.path().join("generation").exists());
                assert_eq!(backend.erasures.load(Ordering::SeqCst), 0);
            }
            let result = invoke(next).await;
            outcome(&result, "succeeded");
            let proof = result.structured_content.unwrap();
            assert_eq!(proof["invocation"], next);
            if fault == "removed" {
                assert_eq!(proof["verifiedAbsence"], true);
            }
            assert_eq!(invoke(next).await.structured_content, Some(proof));
            if next != "one" {
                let stale = invoke("one").await;
                outcome(&stale, "failed");
                assert!(
                    serde_json::to_value(stale).unwrap()["content"][0]["text"]
                        .as_str()
                        .unwrap()
                        .contains("OPS-012")
                );
            }
        }
        effects += backend.erasures.load(Ordering::SeqCst);
        client.cancel().await.unwrap();
        assert!(handle.await.unwrap().is_ok());
    }
    assert_eq!(effects, 1);
}
