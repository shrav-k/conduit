use super::*;

#[test]
fn guard_reports_read_from_an_earlier_controllers_store() {
    let temp = temporary();
    let shell = established(temp.path());
    let disk = crate::store_checks::committed_document(temp.path());
    assert!(disk.get("guard_reports").is_none());
    let root = actor(&shell, "root");
    shell
        .submit(
            json!({"kind":"invoke","request":{
                "identity":{"kind":"object","id":root},"tool":"management.inspect.v1",
                "arguments":{"object":{"kind":"Interface","name":"root"}}
            }}),
            &MissingExecutor,
        )
        .unwrap();
    let mut disk = crate::store_checks::committed_document(temp.path());
    assert!(disk.get("guard_reports").is_none());
    assert_memory_equals_disk(&shell);
    drop(shell);
    let report = json!({
        "allow":true,"reason":"within-levers","lever":null,"window":null,
        "paidUsage":{"possible":null,"inUse":null,"resetsAt":null},"cannotTell":null,
        "lifts":null,"observedAt":"2026-11-21T12:00:00Z",
        "source":{"client":null,"method":"example-read"},"validForSeconds":3600,"singleUse":false
    });
    let id = "00000000-0000-4000-a317-000000000001";
    let entry = json!({"report":report,"invocation":"00000000-0000-4000-a317-000000000002",
        "keptAt":"2026-11-21T13:01:00Z","ended":null});
    // A generic permission follows LGN-010. The included-usage profile
    // requires another online check, even for an unspent permission.
    // Use the earlier shape, without sequence or per-window evidence.
    let measured = "00000000-0000-4000-a317-000000000003";
    let mut included = entry.clone();
    included["invocation"] = json!("00000000-0000-4000-a317-000000000004");
    included["margins"] = json!({"rows":[],"gaps":0,"crossing":null,
        "opening":null,"used":false,"answered":true});
    disk["guard_reports"] = json!({id:entry,measured:included});
    let mut stored = crate::store_checks::committed(temp.path());
    stored.state = serde_json::from_value(disk).expect("read the new report state");
    let store = crate::store_checks::open_store(temp.path()).unwrap();
    store.write(&stored).unwrap();
    drop(store);
    let mut expected = serde_json::to_value(&stored.state.guard_reports).unwrap();
    assert_eq!(expected[id], entry);
    expected[measured]["ended"] = json!("valid-for-ended");
    for _ in 0..2 {
        let shell = open(temp.path());
        assert_eq!(
            serde_json::to_value(&shell.state().unwrap().guard_reports).unwrap(),
            expected
        );
        let disk = crate::store_checks::committed_document(temp.path());
        assert_eq!(disk["guard_reports"], expected);
        assert_memory_equals_disk(&shell);
    }
}
