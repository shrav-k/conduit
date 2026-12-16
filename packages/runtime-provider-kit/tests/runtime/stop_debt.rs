//! The stop-debt class: one owner per proof, uncertainty per tuple, one reconciliation.
use super::{SECOND_ID, second_run_args, support::*};
use runtime_provider_kit::*;
use serde_json::json;
use std::sync::atomic::Ordering::SeqCst;
use std::time::Duration;

async fn end_then_contest(h: &Harness, id: &str, survivor: bool) {
    let mut target = args();
    target["object"] = json!(id);
    target["instance"] = json!(id);
    outcome(&h.call("stop-instance.v1", target).await, "succeeded");
    if survivor {
        h.backend.seed(id);
    }
    let mut debt = record(id);
    debt.owed_stop = true;
    h.store.save(&debt).await.unwrap();
}

#[tokio::test]
async fn a_contested_end_is_reconciled_at_the_transport_exit() {
    let h = Harness::new().await;
    end_then_contest(&h, ID, true).await;
    let backend = h.backend.clone();
    let store = h.store.clone();
    let (result, _dir) = h.transport_exit().await;
    assert!(result.is_ok());
    assert!(backend.inventory().await.unwrap().is_empty());
    let row = store.load().await.unwrap().remove(0);
    assert_eq!((row.state, row.owed_stop), (RunState::Stopped, false));
}

#[tokio::test]
async fn an_unresolved_contest_keeps_its_debt_and_fails_both_exits() {
    for transport in [false, true] {
        let h = Harness::new().await;
        end_then_contest(&h, ID, true).await;
        h.backend.fail_presence.store(true, SeqCst);
        let store = h.store.clone();
        let (result, owed) = if transport {
            let (result, _dir) = h.transport_exit().await;
            (result, store.load().await.unwrap()[0].owed_stop)
        } else {
            let result = h.server.shutdown().await;
            let owed = store.load().await.unwrap()[0].owed_stop;
            h.backend.fail_presence.store(false, SeqCst);
            h.close().await;
            (result, owed)
        };
        assert!(result.is_err(), "transport {transport}");
        assert!(owed, "transport {transport}");
    }
}

#[tokio::test]
async fn an_unresolved_contest_is_not_reported_stopped_for_its_own_tuple() {
    let h = Harness::new().await;
    end_then_contest(&h, ID, false).await;
    h.backend.fail_presence.store(true, SeqCst);
    let answer = h.call("stop-instance.v1", args()).await;
    outcome(&answer, "unknown");
    assert_eq!(answer.structured_content.unwrap()["state"], "owed");
    assert!(h.store.load().await.unwrap()[0].owed_stop);
    h.backend.fail_presence.store(false, SeqCst);
    outcome(&h.call("stop-instance.v1", args()).await, "succeeded");
    assert!(!h.store.load().await.unwrap()[0].owed_stop);
    // Only the first stop reached the backend; the contest was settled by a listing.
    assert_eq!(h.backend.stops.load(SeqCst), 1);
    h.close().await;
}

#[tokio::test]
async fn a_backend_proof_at_a_failed_start_needs_no_second_stop() {
    let h = Harness::new().await;
    h.backend.fail_start.store(true, SeqCst);
    *h.backend.start_cleanup.lock().unwrap() = Cleanup::Absent;
    h.backend.unavailable.store(true, SeqCst);
    outcome(&h.call("start-instance.v1", run_args()).await, "failed");
    let row = h.store.load().await.unwrap().remove(0);
    assert_eq!((row.state, row.owed_stop), (RunState::Stopped, false));
    assert_eq!(h.backend.stops.load(SeqCst), 0);
    h.backend.fail_start.store(false, SeqCst);
    let mut other = run_args();
    other["object"] = json!("different");
    other["instance"] = json!("different");
    outcome(&h.call("start-instance.v1", other).await, "succeeded");
    h.backend.unavailable.store(false, SeqCst);
    h.close().await;
}

#[tokio::test]
async fn without_a_backend_proof_a_failed_start_still_owes_its_stop() {
    let h = Harness::new().await;
    h.backend.fail_start.store(true, SeqCst);
    h.backend.unavailable.store(true, SeqCst);
    outcome(&h.call("start-instance.v1", run_args()).await, "unknown");
    let row = h.store.load().await.unwrap().remove(0);
    assert!(row.owed_stop);
    assert_eq!(h.backend.stops.load(SeqCst), 1);
    h.backend.unavailable.store(false, SeqCst);
    h.close().await;
}

#[tokio::test]
async fn a_superseded_lifetime_task_still_cleans_its_own_tuple() {
    let h = Harness::new().await;
    outcome(&h.call("start-instance.v1", run_args()).await, "succeeded");
    // The first run exits but its unit stays present, as an exited container does.
    h.backend.present_after_end.lock().unwrap().push(ID.into());
    outcome(&h.call("start-instance.v1", fresh()).await, "succeeded");
    eventually("old tuple cleaned", Duration::from_secs(3), || {
        h.backend.stops.load(SeqCst) == 1
    })
    .await;
    let rows = h.store.load().await.unwrap();
    let old = rows.iter().find(|r| r.context.instance == ID).unwrap();
    assert_eq!((old.state, old.owed_stop), (RunState::Stopped, false));
    let new = rows.iter().find(|r| r.context.instance == "fresh").unwrap();
    assert_eq!(new.state, RunState::Running);
    h.close().await;
}

#[tokio::test]
async fn cancel_after_stage_without_launch_does_not_owe_stop() {
    let h = Harness::new().await;
    h.backend.cancel_after_stage.store(true, SeqCst);
    h.backend.unavailable.store(true, SeqCst);
    let reply = h.call("start-instance.v1", run_args()).await;
    outcome(&reply, "failed");
    let row = h.store.load().await.unwrap().remove(0);
    assert_eq!((row.state, row.owed_stop), (RunState::Stopped, false));
    assert_eq!(h.backend.starts.load(SeqCst), 0);
    assert_eq!(h.backend.staged_drops.load(SeqCst), 1);
    h.backend.cancel_after_stage.store(false, SeqCst);
    outcome(
        &h.call("start-instance.v1", second_run_args()).await,
        "succeeded",
    );
    assert_eq!(h.backend.stops.load(SeqCst), 0);
    h.backend.unavailable.store(false, SeqCst);
    h.close().await;
}

async fn conflicting_debt(shutdown: bool) {
    let h = Harness::new().await;
    end_then_contest(&h, ID, true).await;
    // A provider-wide inventory outage is unrelated to a listing by ID.
    h.backend.fail_inventory.store(true, SeqCst);
    if shutdown {
        h.server.shutdown().await.unwrap();
    } else {
        let answer = h.call("inspect-instance.v1", args()).await;
        assert_eq!(answer.structured_content.unwrap()["state"], "stopped");
    }
    assert!(h.backend.runs.lock().unwrap().is_empty());
    assert_eq!(h.backend.stops.load(SeqCst), 2);
    let row = h.store.load().await.unwrap().remove(0);
    assert_eq!((row.state, row.owed_stop), (RunState::Stopped, false));
    h.close().await;
}

#[tokio::test]
async fn newly_published_debt_with_a_surviving_unit_is_drained_at_shutdown() {
    conflicting_debt(true).await;
}

#[tokio::test]
async fn same_debt_with_a_surviving_unit_is_drained_on_call() {
    conflicting_debt(false).await;
}

#[tokio::test]
async fn contrary_debt_on_different_target_does_not_undo_confirmed_stop() {
    let h = Harness::new().await;
    outcome(&h.call("stop-instance.v1", args()).await, "succeeded");
    end_then_contest(&h, SECOND_ID, true).await;
    h.backend.fail_presence.store(true, SeqCst);
    let answer = h.call("stop-instance.v1", args()).await;
    outcome(&answer, "succeeded");
    assert_eq!(answer.structured_content.unwrap()["state"], "stopped");
    let rows = h.store.load().await.unwrap();
    assert!(
        rows.iter()
            .any(|r| r.object == ID && !r.owed_stop && r.state == RunState::Stopped)
    );
    assert!(rows.iter().any(|r| r.object == SECOND_ID && r.owed_stop));
    h.backend.fail_presence.store(false, SeqCst);
    h.close().await;
}

#[tokio::test]
async fn an_unresolved_contest_still_blocks_other_objects_on_its_machine() {
    let h = Harness::new().await;
    end_then_contest(&h, ID, true).await;
    h.backend.fail_presence.store(true, SeqCst);
    let refused = h.call("start-instance.v1", second_run_args()).await;
    super::owed_stop_refusal(&refused, &[ID]);
    assert!(
        serde_json::to_value(&refused).unwrap()["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("INST-005")
    );
    assert_eq!(h.backend.starts.load(SeqCst), 0);
    let mut other = second_run_args();
    other["machine"] = json!("other-machine");
    outcome(&h.call("start-instance.v1", other).await, "succeeded");
    assert!(
        h.store
            .load()
            .await
            .unwrap()
            .iter()
            .any(|r| r.object == ID && r.owed_stop)
    );
    h.backend.fail_presence.store(false, SeqCst);
    h.close().await;
}

#[tokio::test]
async fn a_failed_final_write_after_adapter_cleanup_retries_only_storage() {
    let h = Harness::new().await;
    h.backend.fail_start.store(true, SeqCst);
    *h.backend.start_cleanup.lock().unwrap() = Cleanup::Absent;
    h.store.fail_stopped_save.store(true, SeqCst);
    outcome(&h.call("start-instance.v1", run_args()).await, "unknown");
    h.store.fail_stopped_save.store(false, SeqCst);
    outcome(&h.call("stop-instance.v1", args()).await, "succeeded");
    assert_eq!(h.backend.stops.load(SeqCst), 0);
    h.close().await;
}
