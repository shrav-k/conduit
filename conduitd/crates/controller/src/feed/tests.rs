use super::*;
use crate::{Allocation, Evidence, pending};

#[test]
fn feed_answer_keeps_the_reporters_fleet_across_steps_in_one_write() {
    let mut s = State::default();
    s.objects.extend([
        json!({"kind":"Fleet","id":"red"}),
        json!({"kind":"Agent","id":"reporter","owner":"red"}),
    ]);
    let action = json!({"id":"notice"});
    let mut first = Batch::default();
    pending(&s, &mut first, &action, &json!("reporter"), false);
    s.objects.pop();
    let mut second = Batch::default();
    pending(&s, &mut second, &action, &Value::Null, true);
    second.prepend(first);

    let mut ids = ["raise", "answer"].into_iter();
    finalize(&mut s, second, 1, || ids.next().unwrap().into()).unwrap();
    assert_eq!(
        s.journal
            .iter()
            .map(|e| (e.scope.as_str(), e.position, e.id.as_str(), e.kind.as_str()))
            .collect::<Vec<_>>(),
        [
            ("red", 1, "raise", "pending-added"),
            ("red", 2, "answer", "pending-answered")
        ]
    );
}

#[test]
fn feed_scopes_and_protected_pending_facts() {
    let mut s = State::default();
    let mut batch = Batch::default();
    let resource = json!({"kind":"Resource","id":"resource","name":"login","state":"ready"});
    s.objects.extend([
        resource.clone(),
        json!({"kind":"Machine","id":"shared"}),
        json!({"kind":"Fleet","id":"left"}),
        json!({"kind":"Fleet","id":"right"}),
        json!({"kind":"Agent","id":"one","owner":"left","machine":"shared"}),
        json!({"kind":"Agent","id":"two","owner":"right","machine":"shared"}),
    ]);
    let evidence = Evidence {
        time: "2025-01-01T00:00:00Z".into(),
        ids: vec!["a".into(), "b".into(), "c".into()],
        revisions: vec![],
        suffixes: vec![],
        state_bytes: None,
    };
    let mut alloc = Allocation {
        evidence: &evidence,
        cursor: 0,
    };
    let request = json!({"target":"one","id":"invocation","operation":"example.org/worker#run.v1"});
    let action = pending::raise_sign_in(
        &mut s,
        &mut batch,
        &resource,
        "hidden-account",
        "/login",
        pending::SignInRequest::LoginLapse {
            invocation: &request,
            trigger: "hidden-device-code",
        },
        &mut alloc,
    )
    .unwrap()
    .unwrap();
    machine(&s, &mut batch, "shared", "provider", "2024-01-01T00:00:00Z");
    // Neither the pending action nor the Machine proposal can make State
    // differ from its serialized image while waiting for the writer.
    let restored: State = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
    assert_eq!(s, restored);
    assert!(s.journal.is_empty());
    let mut n = 0;
    let mut fresh = || {
        n += 1;
        format!("event-{n}")
    };
    finalize(&mut s, std::mem::take(&mut batch), 1, &mut fresh).unwrap();
    // The reporter can move between the request and its answer.
    s.objects.last_mut().unwrap()["machine"] = json!("other");
    pending::store_answer(
        &mut s,
        &mut batch,
        action,
        json!({"value":"hidden-response"}),
    );
    alloc
        .record_from(
            &mut s,
            &mut batch,
            "late",
            "object-change",
            json!({"subject":"one","question":"hidden-question"}),
        )
        .unwrap();
    let late = s.records.last().unwrap().clone();
    alloc
        .record_from(
            &mut s,
            &mut batch,
            "now",
            "object-change",
            json!({"subject":"two"}),
        )
        .unwrap();
    finalize(&mut s, std::mem::take(&mut batch), 1, &mut fresh).unwrap();
    assert_eq!(
        s.journal
            .iter()
            .map(|e| (e.scope.as_str(), e.position, e.id.as_str(), e.kind.as_str()))
            .collect::<Vec<_>>(),
        [
            ("left", 1, "event-1", "pending-added"),
            ("left", 2, "event-2", "machine-status"),
            ("right", 1, "event-2", "machine-status"),
            ("left", 3, "event-3", "pending-answered"),
            ("left", 4, "event-4", "record"),
            ("right", 2, "event-5", "record")
        ]
    );
    assert!(
        !serde_json::to_string(&s.journal)
            .unwrap()
            .contains("hidden-")
    );
    assert_eq!(s.journal[1].change["time"], "2024-01-01T00:00:00Z");
    purge(&mut s, &[late]);
    assert_eq!(s.journals["left"].floor, 4);
    assert_eq!(s.journals["right"].floor, 0);
    assert!(s.journal.iter().all(|e| e.scope == "right"));
    let copy: State = serde_json::from_value(serde_json::to_value(&s).unwrap()).unwrap();
    assert_eq!(copy.journals, s.journals);
    assert_eq!(copy.journal, s.journal);
    assert_eq!(copy, s);
}
