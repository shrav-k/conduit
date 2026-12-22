use super::*;
use rmcp::model::CallToolResult;
use serde_json::Value;

async fn fixture() -> Harness {
    let directory = tempfile::tempdir().unwrap();
    let backend = Arc::new(FakeBackend::with_erasure(directory.path().to_owned()));
    let store = Arc::new(FileStore::new(directory.path().join("ledger.json")));
    let mut row = record(ID);
    row.state = RunState::Stopped;
    store.save(&row).await.unwrap();
    std::fs::write(directory.path().join("generation"), ID).unwrap();
    Harness::with_backend(directory, store, backend, options()).await
}

async fn invoke(h: &Harness, invocation: &str, revision: &str) -> CallToolResult {
    let input = json!({"resourceId":ID,"revision":revision,"machine":"test-machine","runtimeIdentity":"test-runtime","instance":ID,"storage":ID});
    let mut msg = serde_json::to_value(call("erase-resource.v1", input)).unwrap();
    let meta = &mut msg["_meta"];
    meta[names::key("invocation")] = json!(invocation);
    meta[names::key("caller")] = json!("root");
    meta["io.modelcontextprotocol/clientCapabilities"]["extensions"][names::extension()]["resourceErasure"] =
        json!("v1");
    h.client
        .call_tool(serde_json::from_value(msg).unwrap())
        .await
        .unwrap()
}

fn rows(h: &Harness, prefix: &str) -> Vec<Value> {
    std::fs::read_dir(h.directory.path())
        .unwrap()
        .filter_map(|p| {
            let p = p.unwrap();
            p.file_name()
                .to_string_lossy()
                .starts_with(prefix)
                .then(|| serde_json::from_slice(&std::fs::read(p.path()).unwrap()).unwrap())
        })
        .collect()
}

fn failure(reply: &CallToolResult, partial: bool) {
    outcome(reply, "failed");
    let wire = serde_json::to_value(reply).unwrap();
    assert_eq!(wire["_meta"][names::key("partialEffect")], partial);
    assert!(
        wire["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("LIF-035")
    );
}

async fn interrupted(h: &Harness) {
    h.backend.interrupted.store(true, Ordering::SeqCst);
    outcome(&invoke(h, "first", "held").await, "unknown");
    h.backend.interrupted.store(false, Ordering::SeqCst);
}

#[tokio::test]
async fn takeover_keeps_possible_effect_on_backend_refusal() {
    let h = fixture().await;
    interrupted(&h).await;
    h.backend.attached.store(true, Ordering::SeqCst);
    failure(&invoke(&h, "new", "held").await, true);
    assert!(rows(&h, "resource-").is_empty());
    assert_eq!(rows(&h, "failed-")[0]["partialEffect"], true);
    h.close().await;
}

#[tokio::test]
async fn takeover_keeps_possible_effect_on_presence_refusal() {
    let h = fixture().await;
    interrupted(&h).await;
    h.backend.fail_presence.store(true, Ordering::SeqCst);
    failure(&invoke(&h, "new", "held").await, true);
    h.backend.fail_presence.store(false, Ordering::SeqCst);
    assert_eq!(h.backend.erasures.load(Ordering::SeqCst), 0);
    outcome(&invoke(&h, "last", "held").await, "succeeded");
    h.close().await;
}

#[tokio::test]
async fn prior_intent_mismatch_is_definite_and_does_not_take_over() {
    let h = fixture().await;
    interrupted(&h).await;
    let before = rows(&h, "resource-");
    failure(&invoke(&h, "new", "changed").await, true);
    assert_eq!(rows(&h, "resource-"), before);
    assert_eq!(rows(&h, "invocation-").len(), 1);
    assert_eq!(h.backend.erasures.load(Ordering::SeqCst), 0);
    outcome(&invoke(&h, "last", "held").await, "succeeded");
    h.close().await;
}

fn prior_receipt(h: &Harness, reply: &CallToolResult) {
    failure(reply, true);
    let wire = serde_json::to_value(reply).unwrap();
    assert_eq!(
        wire["_meta"][names::key("priorErasureReceipt")],
        rows(h, "receipt-")[0]
    );
    assert!(
        wire["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("receipt")
    );
}

#[tokio::test]
async fn prior_receipt_survives_presence_and_binding_refusals() {
    let h = fixture().await;
    outcome(&invoke(&h, "first", "held").await, "succeeded");
    let before = rows(&h, "resource-");
    h.backend.fail_presence.store(true, Ordering::SeqCst);
    prior_receipt(&h, &invoke(&h, "next", "held").await);
    h.backend.fail_presence.store(false, Ordering::SeqCst);
    prior_receipt(&h, &invoke(&h, "next", "changed").await);
    assert_eq!(rows(&h, "resource-"), before);
    assert_eq!(rows(&h, "invocation-").len(), 1);
    assert_eq!(h.backend.erasures.load(Ordering::SeqCst), 1);
    outcome(&invoke(&h, "next", "held").await, "succeeded");
    h.close().await;
}

#[tokio::test]
async fn superseded_precedes_a_presence_refusal() {
    let h = fixture().await;
    interrupted(&h).await;
    outcome(&invoke(&h, "new", "held").await, "succeeded");
    h.backend.fail_presence.store(true, Ordering::SeqCst);
    let stale = invoke(&h, "first", "held").await;
    outcome(&stale, "failed");
    let wire = serde_json::to_value(stale).unwrap();
    assert_eq!(wire["_meta"][names::key("erasureRule")], "OPS-012");
    assert!(wire["_meta"].get(names::key("partialEffect")).is_none());
    assert!(
        wire["_meta"]
            .get(names::key("priorErasureReceipt"))
            .is_none()
    );
    h.backend.fail_presence.store(false, Ordering::SeqCst);
    h.close().await;
}

#[tokio::test]
async fn prior_receipt_with_storage_present_is_definite() {
    let h = fixture().await;
    outcome(&invoke(&h, "first", "held").await, "succeeded");
    let before = rows(&h, "resource-");
    std::fs::write(h.directory.path().join("generation"), ID).unwrap();
    prior_receipt(&h, &invoke(&h, "new", "held").await);
    assert_eq!(rows(&h, "resource-"), before);
    assert_eq!(rows(&h, "invocation-").len(), 1);
    assert_eq!(h.backend.erasures.load(Ordering::SeqCst), 1);
    h.close().await;
}

#[tokio::test]
async fn failed_repeat_replays_without_removing() {
    let h = fixture().await;
    h.backend.attached.store(true, Ordering::SeqCst);
    failure(&invoke(&h, "first", "held").await, false);
    h.backend.attached.store(false, Ordering::SeqCst);
    failure(&invoke(&h, "first", "held").await, false);
    assert_eq!(h.backend.erasures.load(Ordering::SeqCst), 0);
    assert!(rows(&h, "resource-").is_empty());
    outcome(&invoke(&h, "new", "held").await, "succeeded");
    h.close().await;
}

#[tokio::test]
async fn partial_failure_cannot_authorize_a_start() {
    let h = fixture().await;
    std::fs::write(h.directory.path().join("removable-child"), b"data").unwrap();
    failure(&invoke(&h, "first", "held").await, true);
    let before = rows(&h, "failed-");
    outcome(&h.call("start-instance.v1", fresh()).await, "unknown");
    assert_eq!(h.backend.starts.load(Ordering::SeqCst), 0);
    assert_eq!(rows(&h, "failed-"), before);
    outcome(&invoke(&h, "new", "held").await, "succeeded");
    h.close().await;
}

#[tokio::test]
async fn completed_start_keeps_archived_failure_without_refencing() {
    let h = fixture().await;
    h.backend.attached.store(true, Ordering::SeqCst);
    failure(&invoke(&h, "first", "held").await, false);
    let history = rows(&h, "failed-");
    assert_eq!(history.len(), 1);
    h.backend.attached.store(false, Ordering::SeqCst);
    outcome(&invoke(&h, "new", "held").await, "succeeded");
    outcome(&h.call("start-instance.v1", fresh()).await, "succeeded");
    assert!(rows(&h, "resource-").is_empty());
    assert_eq!(rows(&h, "failed-"), history);
    h.close().await;
}

#[tokio::test]
async fn refused_start_keeps_completed_generation() {
    let h = fixture().await;
    outcome(&invoke(&h, "first", "held").await, "succeeded");
    let before = rows(&h, "resource-");
    assert_eq!(before.len(), 1);
    h.store.fail_save.store(true, Ordering::SeqCst);
    outcome(&h.call("start-instance.v1", fresh()).await, "failed");
    assert_eq!(rows(&h, "resource-"), before);
    assert_eq!(h.backend.starts.load(Ordering::SeqCst), 0);
    h.store.fail_save.store(false, Ordering::SeqCst);
    h.close().await;
}

#[tokio::test]
async fn superseded_refusal_carries_the_deciding_rule() {
    let h = fixture().await;
    interrupted(&h).await;
    outcome(&invoke(&h, "new", "held").await, "succeeded");
    let stale = invoke(&h, "first", "held").await;
    outcome(&stale, "failed");
    assert_eq!(
        serde_json::to_value(stale).unwrap()["_meta"][names::key("erasureRule")],
        "OPS-012"
    );
    assert_eq!(h.backend.erasures.load(Ordering::SeqCst), 1);
    h.close().await;
}

#[tokio::test]
async fn receipt_without_invocation_is_a_definite_refusal() {
    let h = fixture().await;
    outcome(&invoke(&h, "first", "held").await, "succeeded");
    let owner = std::fs::read_dir(h.directory.path())
        .unwrap()
        .flatten()
        .find(|p| p.file_name().to_string_lossy().starts_with("invocation-"))
        .unwrap();
    std::fs::remove_file(owner.path()).unwrap();
    prior_receipt(&h, &invoke(&h, "first", "held").await);
    assert_eq!(h.backend.erasures.load(Ordering::SeqCst), 1);
    assert!(rows(&h, "invocation-").is_empty());
    h.close().await;
}

#[tokio::test]
async fn staging_refusal_retains_completed_generation() {
    let h = fixture().await;
    outcome(&invoke(&h, "first", "held").await, "succeeded");
    h.backend.fail_stage.store(true, Ordering::SeqCst);
    outcome(&h.call("start-instance.v1", fresh()).await, "failed");
    assert_eq!(rows(&h, "resource-").len(), 1);
    assert_eq!(h.backend.starts.load(Ordering::SeqCst), 0);
    h.close().await;
}

#[tokio::test]
async fn archived_repeat_cannot_remove_storage_after_a_later_start() {
    let h = fixture().await;
    h.backend.attached.store(true, Ordering::SeqCst);
    failure(&invoke(&h, "first", "held").await, false);
    h.backend.attached.store(false, Ordering::SeqCst);
    outcome(&invoke(&h, "new", "held").await, "succeeded");
    outcome(&h.call("start-instance.v1", fresh()).await, "succeeded");
    outcome(&h.call("stop-instance.v1", fresh_args()).await, "succeeded");
    std::fs::write(h.directory.path().join("generation"), ID).unwrap();
    failure(&invoke(&h, "first", "held").await, false);
    assert_eq!(h.backend.erasures.load(Ordering::SeqCst), 1);
    assert!(rows(&h, "resource-").is_empty());
    h.close().await;
}
