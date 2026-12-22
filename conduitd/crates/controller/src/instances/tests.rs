use super::*;
use crate::Evidence;

fn fixture() -> (Transition, Context, Evidence) {
    let c = crate::login_resource_tests::context();
    let mut t = Transition::empty(State::default());
    t.state.objects = vec![
        json!({"kind":"Machine","id":"m","name":"local","first_start":true,"state":"ready"}),
        json!({"kind":"Resource","id":"o","revision":"rev","name":"demo","state":"ready","machine":"m","owner":"pool"}),
    ];
    t.state.invocations.push(json!({"id":"setup","object":"o","attempt":1,"sender":"worker","caller":"root","placement":{"placement":"check","permitted":true,"target":"m"},"setup":{"item":{"selection":"example.org/sample#demo","item":{"command":["demo"]}}}}));
    let e = Evidence {
        time: "2026-12-01T00:00:00Z".into(),
        ids: (0..128).map(|i| format!("event-{i}")).collect(),
        state_bytes: None,
        suffixes: vec![],
        revisions: vec![],
    };
    (t, c, e)
}

#[test]
fn feed_instance_history_keeps_each_decision_in_one_batch() {
    let (mut t, c, e) = fixture();
    let a = &mut Allocation {
        evidence: &e,
        cursor: 0,
    };
    let first = reserve(&mut t, a, &c, 0, "m").unwrap();
    boot(&mut t, a, &c).unwrap();
    boot(&mut t, a, &c).unwrap();
    t.state.invocations[0]["placement"]["placement"] = json!("next");
    let next = reserve(&mut t, a, &c, 0, "m").unwrap();
    observe(
        &mut t,
        a,
        &c,
        &next,
        Observation::Running { provider_id: None },
    )
    .unwrap();
    stopping(&mut t, a, &c, &next).unwrap();
    stop_reply(&mut t, a, &c, &next, StopReply::Owed).unwrap();
    observe(&mut t, a, &c, &next, Observation::end(Cause::Exited)).unwrap();
    // The last stop pays the debt without a second terminal transition.
    stopping(&mut t, a, &c, &next).unwrap();
    stop_reply(&mut t, a, &c, &next, StopReply::Succeeded).unwrap();
    let mut ids = (1..).map(|i| format!("fact-{i}"));
    feed::finalize(&mut t.state, t.feed, 1, || ids.next().unwrap()).unwrap();
    let states: Vec<_> = t
        .state
        .journal
        .iter()
        .filter(|e| e.kind == "instance-state")
        .map(|e| {
            assert!(e.scope.is_empty());
            (
                e.change["instance"].as_str().unwrap(),
                e.change["state"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        states,
        [
            (first.instance.as_str(), "starting"),
            (first.instance.as_str(), "ended"),
            (next.instance.as_str(), "starting"),
            (next.instance.as_str(), "running"),
            (next.instance.as_str(), "stopping"),
            (next.instance.as_str(), "ended"),
        ]
    );
}

#[test]
fn feed_instance_removal_and_late_teardown_keep_the_launch_fleet() {
    let (mut t, c, e) = fixture();
    let a = &mut Allocation {
        evidence: &e,
        cursor: 0,
    };
    t.state.objects[1]["kind"] = json!("Agent");
    t.state.objects[1]["owner"] = json!({"id":"red"});
    t.state.objects.push(json!({"kind":"Fleet","id":"red"}));
    let key = reserve(&mut t, a, &c, 0, "m").unwrap();
    observe(&mut t, a, &c, &key, Observation::end(Cause::Exited)).unwrap();
    t.state.objects[1]["state"] = json!("retired");
    crate::retirement::confirm(&mut t, a, &c, 0, &json!("o")).unwrap();
    assert!(access::object_by_id(&t.state, &json!("o")).is_none());
    assert!(teardown(&mut t, a, &c, &key, true).unwrap());

    let mut ids = (1..).map(|i| format!("fact-{i}"));
    feed::finalize(&mut t.state, t.feed, 1, || ids.next().unwrap()).unwrap();
    assert!(t.state.journal.iter().all(|entry| entry.scope == "red"));
    assert_eq!(t.state.journal.len(), 6);
    assert_eq!(t.state.journal[4].change["record"], t.records[2]["id"]);
    assert_eq!(t.state.journal[5].change["record"], t.records[3]["id"]);
}

#[test]
fn one_live_across_reopen_clock_rollback_and_late_end() {
    let (mut t, c, mut e) = fixture();
    let mut a = Allocation {
        evidence: &e,
        cursor: 0,
    };
    let key = reserve(&mut t, &mut a, &c, 0, "m").unwrap();
    assert!(reserve(&mut t, &mut a, &c, 0, "m").is_err());
    observe(
        &mut t,
        &mut a,
        &c,
        &key,
        Observation::Running {
            provider_id: Some("unit".into()),
        },
    )
    .unwrap();
    let seen = t.state.instances.rows[&key.instance].observed_at.clone();
    observe(&mut t, &mut a, &c, &key, Observation::Unknown).unwrap();
    assert_eq!(seen, t.state.instances.rows[&key.instance].observed_at);
    assert!(reserve(&mut t, &mut a, &c, 0, "m").is_err());
    observe(
        &mut t,
        &mut a,
        &c,
        &key,
        Observation::Gone {
            evidence: Loss::ProgramGone,
        },
    )
    .unwrap();
    assert!(
        project(&t.state, &t.state.instances.rows[&key.instance])
            .get("endCause")
            .is_none()
    );
    t.state.records.clear();
    t.state = serde_json::from_slice(&serde_json::to_vec(&t.state).unwrap()).unwrap();
    validate(&t.state).unwrap();
    let cursor = a.cursor;
    e.time = "2025-10-01T00:00:00Z".into();
    let mut a = Allocation {
        evidence: &e,
        cursor,
    };
    t.state.invocations[0]["placement"]["placement"] = json!("next");
    let newer = reserve(&mut t, &mut a, &c, 0, "m").unwrap();
    assert!(newer.instance > key.instance);
    assert_eq!(
        probe_refusal(&t.state, &key),
        Some(LaunchBlock::Reservation)
    );
    assert_eq!(probe_refusal(&t.state, &newer), None);
    assert!(
        observe(&mut t, &mut a, &c, &key, Observation::end(Cause::Retired)).unwrap()
            == ObservationResult::Final
    );
    assert_eq!(latest(&t.state, &json!("o")).unwrap().key, newer);
    for field in ["object", "machine", "provider", "placement", "instance"] {
        let mut wrong = serde_json::to_value(&newer).unwrap();
        wrong[field] = json!("wrong");
        assert!(
            observe(
                &mut t,
                &mut a,
                &c,
                &serde_json::from_value(wrong).unwrap(),
                Observation::end(Cause::Exited)
            )
            .unwrap()
                == ObservationResult::Stale
        );
    }
    assert_eq!(
        latest(&t.state, &json!("o")).unwrap().phase,
        Phase::Starting
    );
    t.state.allocated_ids.remove(&newer.instance);
    assert!(validate(&t.state).is_err());
}

#[test]
fn each_cause_is_final_and_explained_once() {
    for cause in [
        Cause::Stopped,
        Cause::Retired,
        Cause::Exited,
        Cause::OutOfMemory,
        Cause::StartFailed,
        Cause::MachineStopped,
        Cause::ControllerRestarted,
        Cause::LeaseEnded,
        Cause::ConduitClosed,
        Cause::Expired,
        Cause::ProxyExited,
    ] {
        let (mut t, c, e) = fixture();
        let mut a = Allocation {
            evidence: &e,
            cursor: 0,
        };
        let key = reserve(&mut t, &mut a, &c, 0, "m").unwrap();
        let mut end = End::new(cause);
        if cause == Cause::Exited {
            end.exit_code = Some(0.into());
        }
        if cause == Cause::Stopped {
            end.requested_by = Some("root".into());
        }
        let first = json!(end);
        observe(&mut t, &mut a, &c, &key, Observation::Ended { end }).unwrap();
        let mut later = End::new(if cause == Cause::Exited {
            Cause::Expired
        } else {
            Cause::Exited
        });
        later.exit_code = Some(137.into());
        later.signal = Some(9.into());
        assert_eq!(
            observe_at(
                &mut t,
                &mut a,
                &c,
                &key,
                Observation::Ended { end: later },
                Some("2026-12-17T00:00:00Z")
            )
            .unwrap(),
            ObservationResult::Final
        );
        assert!(
            observe(&mut t, &mut a, &c, &key, Observation::Unknown).unwrap()
                == ObservationResult::Final
        );
        let view = project(&t.state, latest(&t.state, &json!("o")).unwrap());
        let ends: Vec<_> = t
            .records
            .iter()
            .filter(|r| r["data"].get("endCause").is_some())
            .collect();
        assert_eq!(ends.len(), 1);
        assert_eq!(view["observedAt"], e.time);
        for field in ["endCause", "requestedBy", "exitCode", "signal"] {
            assert_eq!(view.get(field), first.get(field));
        }
        for field in [
            "endCause",
            "endMessage",
            "observedAt",
            "requestedBy",
            "exitCode",
            "signal",
        ] {
            assert_eq!(ends[0]["data"].get(field), view.get(field));
        }
        assert_eq!(view["endCause"], json!(cause));
        assert_eq!(view.get("exitCode").is_some(), cause == Cause::Exited);
        assert_eq!(view["endMessage"].as_str().unwrap().matches('.').count(), 1);
    }
}

#[test]
fn duplicate_identity_and_exhausted_time_are_rejected() {
    let (mut t, c, e) = fixture();
    let mut a = Allocation {
        evidence: &e,
        cursor: 0,
    };
    let mut other = t.clone();
    let first = reserve(&mut t, &mut a, &c, 0, "m").unwrap();
    other.state.allocated_ids.insert(first.instance);
    assert!(reserve(&mut other, &mut a, &c, 0, "m").is_err());
    assert!(other.state.instances.rows.is_empty());
    other.state.instances.high_water = Some("ffffffff-ffff-7fff-bfff-ffffffffffff".into());
    assert!(allocate(&mut other.state, &e.time, "unused").is_err());
    assert!(validate(&other.state).is_err());
}

#[test]
fn resources_once_agents_wait_and_loss_has_no_cause() {
    for kind in ["Resource", "Agent"] {
        let (mut t, c, e) = fixture();
        t.state.objects[1]["kind"] = json!(kind);
        let mut a = Allocation {
            evidence: &e,
            cursor: 0,
        };
        let key = reserve(&mut t, &mut a, &c, 0, "m").unwrap();
        let mut lost = t.clone();
        assert!(
            observe(
                &mut lost,
                &mut a,
                &c,
                &key,
                Observation::Gone {
                    evidence: Loss::MachineLost
                }
            )
            .unwrap()
                == ObservationResult::Applied
        );
        boot(&mut lost, &mut a, &c).unwrap();
        assert!(pending(&lost.state).is_empty());
        assert_eq!(lost.state.objects[1]["state"], "ready");
        assert_eq!(lost.state.instances.rows[&key.instance].phase, Phase::Lost);
        stopping(&mut t, &mut a, &c, &key).unwrap();
        assert_eq!(probe_refusal(&t.state, &key), None);
        assert!(reserve(&mut t, &mut a, &c, 0, "m").is_err());
        boot(&mut t, &mut a, &c).unwrap();
        let n = t.records.len();
        boot(&mut t, &mut a, &c).unwrap();
        assert_eq!(t.records.len(), n);
        assert_eq!(queued(&t.state, &json!("o")), kind == "Resource");
        let row = take(&mut t, &json!("o"));
        assert_eq!(row.is_some(), kind == "Resource");
        if row.is_some() {
            let row = latest(&t.state, &json!("o")).unwrap();
            assert_eq!(row.caller, "root");
            assert_eq!(row.sender, "worker");
            assert_eq!(row.setup, "setup");
        }
        boot(&mut t, &mut a, &c).unwrap();
        assert!(take(&mut t, &json!("o")).is_none());
        assert!(
            observe(&mut t, &mut a, &c, &key, Observation::end(Cause::Exited)).unwrap()
                == ObservationResult::Final
        );
    }
}

#[test]
fn crv_crash_between_boot_and_restart_keeps_the_owed_attempt() {
    let (mut t, c, e) = fixture();
    let mut a = Allocation {
        evidence: &e,
        cursor: 0,
    };
    let k = reserve(&mut t, &mut a, &c, 0, "m").unwrap();
    observe(
        &mut t,
        &mut a,
        &c,
        &k,
        Observation::Running { provider_id: None },
    )
    .unwrap();
    boot(&mut t, &mut a, &c).unwrap();
    assert_eq!(
        t.state.instances.rows[&k.instance]
            .end
            .as_ref()
            .unwrap()
            .end_cause,
        Cause::ControllerRestarted
    );
    assert_eq!(pending(&t.state), ["o"], "the first boot owes one attempt");
    t.state = serde_json::from_value(json!(t.state)).unwrap();
    validate(&t.state).unwrap();
    boot(&mut t, &mut a, &c).unwrap();
    assert_eq!(
        pending(&t.state),
        ["o"],
        "INST-007: the attempt owed by the first boot was dropped by the second boot"
    );

    let mut retired_state = t.clone();
    retired(&mut retired_state, &json!("o"));
    assert!(pending(&retired_state.state).is_empty());
    t.state.invocations[0]["placement"]["placement"] = json!("new-grant");
    reserve(&mut t, &mut a, &c, 0, "m").unwrap();
    assert!(pending(&t.state).is_empty());
    validate(&t.state).unwrap();
}

fn rejected_role_end(end: End) {
    let (mut t, c, mut e) = fixture();
    let mut a = Allocation {
        evidence: &e,
        cursor: 0,
    };
    let key = reserve(&mut t, &mut a, &c, 0, "m").unwrap();
    observe(
        &mut t,
        &mut a,
        &c,
        &key,
        Observation::Running { provider_id: None },
    )
    .unwrap();
    let used = a.cursor;
    e.ids.drain(..used);
    let report = crate::step(
        &t.state,
        crate::Input::InstanceObserved {
            runtime_identity: None,
            key: key.clone(),
            observation: Observation::Ended { end },
            evidence: e,
        },
        &c,
    )
    .unwrap();
    assert_eq!(report.reply["accepted"], false);
    assert!(
        report
            .decisions
            .iter()
            .any(|d| d.action == "ignore-conflicting-instance-end"
                && d.promises.contains(&"INST-014".to_owned()))
    );
    assert_eq!(
        report.state.instances.rows[&key.instance].phase,
        Phase::Running
    );
    assert!(report.records.is_empty());
}

#[test]
fn role_end_requires_a_positive_signal_when_present() {
    for signal in [0, -1] {
        let mut end = End::new(Cause::Exited);
        end.signal = Some(signal.into());
        rejected_role_end(end);
    }
}

#[test]
fn only_a_stop_can_name_a_requester() {
    let mut end = End::new(Cause::Exited);
    end.requested_by = Some("root".into());
    rejected_role_end(end);
    // Only the controller can report a root stop.
    assert!(!End::new(Cause::Stopped).valid(true));
}

#[test]
fn only_the_current_start_may_claim_a_home_and_resource_erasure_needs_proof() {
    for kind in ["Agent", "Resource"] {
        let (mut t, c, e) = fixture();
        t.state.objects[1]["kind"] = json!(kind);
        let mut a = Allocation {
            evidence: &e,
            cursor: 0,
        };
        let key = reserve(&mut t, &mut a, &c, 0, "m").unwrap();
        let mut other = key.clone();
        other.instance.push('x');
        assert!(retain_home(&mut t.state, &other).is_err());
        assert!(!holds_home(&t.state, &json!("o")));
        retain_home(&mut t.state, &key).unwrap();
        assert!(holds_home(&t.state, &json!("o")));
        let refusal = crate::retirement::preflight(&t.state, &t.state.objects[1], false);
        assert_eq!(refusal, None);
        t.state.objects[1]["state"] = json!("retired");
        assert_eq!(
            crate::retirement::preflight(&t.state, &t.state.objects[1], true),
            (kind == "Resource").then_some(("refused", "LIF-035"))
        );
        observe(
            &mut t,
            &mut a,
            &c,
            &key,
            Observation::end(Cause::StartFailed),
        )
        .unwrap();
        assert!(retain_home(&mut t.state, &key).is_err());
        assert!(holds_home(&t.state, &json!("o")));
        t.state
            .invocations
            .push(json!({"state":"in-progress","sender":"o","target":"other"}));
        assert_eq!(
            crate::retirement::preflight(&t.state, &t.state.objects[1], false),
            Some(("unavailable", "CNF-012"))
        );
        t.state.invocations.pop();
        t.state
            .invocations
            .push(json!({"state":"in-progress","target":"o"}));
        assert_eq!(
            crate::retirement::preflight(&t.state, &t.state.objects[1], false),
            Some(("unavailable", "CNF-012"))
        );
    }
}

#[test]
fn disconnect_masks_only_live_evidence_without_altering_lifecycle() {
    let (mut t, c, e) = fixture();
    let mut a = Allocation {
        evidence: &e,
        cursor: 0,
    };
    t.state.objects[0]["first_start"] = json!(false);
    crate::machines::admit_fixture(&mut t.state, "m", "test-runtime");
    // Isolate the outage from CON-036. This start has a current grant,
    // caller, sender and provider before the Machine disconnects.
    let op = c.qualified("set-up.v1");
    t.state.objects.extend([
        json!({"kind":"Resource","id":"provider","revision":"pin","state":"ready"}),
        json!({"kind":"Agent","id":"worker","state":"ready"}),
        json!({"kind":"Conduit","id":"grant","revision":"r","state":"ready",
               "open":true,"consumer":"worker","target":"m","protocol":"mcp","operations":[op]}),
    ]);
    t.state.invocations[0]["state"] = json!("in-progress");
    t.state.invocations[0]["placement"] = json!({"placement":"check","permitted":true,
        "invocation":"setup","object":"o","target":"m","operation":op,
        "caller":"root","consumer":"worker","conduit":"grant","conduitRevision":"r"});
    let key = reserve(&mut t, &mut a, &c, 0, "provider").unwrap();
    assert_eq!(may_spawn(&t.state, &key, "setup"), Ok(()));
    t.state.objects[0]["status"] = json!({"disconnected":true});
    assert_eq!(
        may_spawn(&t.state, &key, "setup"),
        Err(LaunchBlock::Machine)
    );
    observe(
        &mut t,
        &mut a,
        &c,
        &key,
        Observation::Running {
            provider_id: Some("unit".into()),
        },
    )
    .unwrap();
    let view = |s: &State| project(s, &s.instances.rows[&key.instance]);
    assert_eq!(t.records.last().unwrap()["data"]["state"], "running");
    assert_eq!(view(&t.state)["state"], "unknown");
    t.state.objects[0]["status"]["disconnected"] = json!(false);
    let before = view(&t.state);
    let object = t.state.objects[1].clone();
    assert_eq!(before["state"], "running");
    t.state.objects[0]["status"] = json!({"disconnected":true});
    let masked = view(&t.state);
    assert_eq!(masked["state"], "unknown");
    assert_eq!(masked["observedAt"], before["observedAt"]);
    assert_eq!(t.state.objects[1], object);
    assert_eq!(
        may_spawn(&t.state, &key, "setup"),
        Err(LaunchBlock::Reservation)
    );
    t.state.objects[0]["status"]["disconnected"] = json!(false);
    assert_eq!(view(&t.state), before);
    let mut stale = key.clone();
    stale.epoch += 1;
    assert!(
        observe(
            &mut t,
            &mut a,
            &c,
            &stale,
            Observation::end(Cause::MachineStopped)
        )
        .unwrap()
            == ObservationResult::Stale
    );
    assert!(!teardown(&mut t, &mut a, &c, &stale, true).unwrap());
    assert!(teardown(&mut t, &mut a, &c, &key, true).unwrap());
    assert_eq!(view(&t.state), masked);
    observe(
        &mut t,
        &mut a,
        &c,
        &key,
        Observation::end(Cause::MachineStopped),
    )
    .unwrap();
    t.state.objects[0]["status"]["disconnected"] = json!(true);
    assert_eq!(view(&t.state)["state"], "ended");
    assert_eq!(view(&t.state)["endCause"], "machine-stopped");
}

#[test]
fn boot_ends_old_epochs_but_role_reports_cannot() {
    let (mut t, c, e) = fixture();
    let mut a = Allocation {
        evidence: &e,
        cursor: 0,
    };
    let key = reserve(&mut t, &mut a, &c, 0, "m").unwrap();
    for cause in [
        Cause::Retired,
        Cause::Stopped,
        Cause::StartFailed,
        Cause::ControllerRestarted,
        Cause::ConduitClosed,
    ] {
        let error = crate::step(
            &t.state,
            crate::Input::InstanceObserved {
                runtime_identity: None,
                key: key.clone(),
                observation: Observation::end(cause),
                evidence: e.clone(),
            },
            &c,
        )
        .unwrap_err();
        assert!(error.contains("INST-014"), "{error}");
    }
    t.state
        .objects
        .push(json!({"kind":"Pool","name":"core","status":{"epoch":2}}));
    assert_eq!(may_spawn(&t.state, &key, "setup"), Err(LaunchBlock::Epoch));
    assert_eq!(
        observe(&mut t, &mut a, &c, &key, Observation::Unknown).unwrap(),
        ObservationResult::Stale
    );
    assert!(!t.decisions.is_empty());
    boot(&mut t, &mut a, &c).unwrap();
    assert_eq!(
        t.records.last().unwrap()["data"]["endCause"],
        "controller-restarted"
    );
    assert_eq!(t.records.last().unwrap()["data"]["source"], "controller");
}

#[test]
fn binding_a_login_home_protects_the_unlaunched_resource() {
    let (mut t, c, e) = fixture();
    t.state
        .objects
        .push(json!({"id":"login","kind":"Resource","state":"ready","machine":"m"}));
    t.state.objects[1]["kind"] = json!("Agent");
    t.state.objects[1]["login_name"] = json!("model-login");
    let login = t.state.objects[2].clone();
    crate::login_resource::bind(
        &mut t.state.objects[1],
        &json!({"id":"grant","local_name":"model-login","revision":"rev"}),
        &login,
    );
    let mut a = Allocation {
        evidence: &e,
        cursor: 0,
    };
    let key = reserve(&mut t, &mut a, &c, 0, "m").unwrap();
    assert!(!holds_home(&t.state, &json!("login")));
    retain_home(&mut t.state, &key).unwrap();
    assert!(holds_home(&t.state, &json!("login")));
    assert_eq!(
        crate::retirement::preflight(&t.state, &t.state.objects[2], true),
        Some(("refused", "LIF-035"))
    );
}

#[test]
fn repeated_observations_refresh_time_and_keep_provider_identity() {
    let (mut t, c, mut e) = fixture();
    let mut a = Allocation {
        evidence: &e,
        cursor: 0,
    };
    let key = reserve(&mut t, &mut a, &c, 0, "m").unwrap();
    let running = |id: &str| Observation::Running {
        provider_id: Some(id.into()),
    };
    observe(&mut t, &mut a, &c, &key, running("held")).unwrap();
    let n = t.records.len();
    let cursor = a.cursor;
    e.time = "2026-12-02T00:00:00Z".into();
    let mut a = Allocation {
        evidence: &e,
        cursor,
    };
    for id in ["held", "different"] {
        observe(&mut t, &mut a, &c, &key, running(id)).unwrap();
    }
    assert_eq!(t.records.len(), n);
    let row = latest(&t.state, &json!("o")).unwrap();
    assert_eq!(row.observed_at.as_ref(), Some(&e.time));
    assert_eq!(row.provider_id.as_deref(), Some("held"));
    assert!(!t.decisions.is_empty());
}

#[test]
fn selectors_count_only_visible_live_objects() {
    let (mut t, c, e) = fixture();
    let mut a = Allocation {
        evidence: &e,
        cursor: 0,
    };
    let key = reserve(&mut t, &mut a, &c, 0, "m").unwrap();
    let label = json!("demo@local");
    let mut other = latest(&t.state, &json!("o")).unwrap().clone();
    other.key.object = "removed".into();
    other.key.instance = "other".into();
    t.state.instances.rows.insert("other".into(), other);
    let history = &t.state.instances;
    let present = |id: &str| Ok(access::object_by_id(&t.state, &json!(id)).is_some());
    assert_eq!(resolve(history, &label, present).unwrap().unwrap().key, key);
    assert_eq!(
        resolve(history, &json!("other"), present).unwrap(),
        Err(Missing::Id)
    );
    assert_eq!(
        resolve(history, &label, |_| Ok(false)).unwrap(),
        Err(Missing::Label)
    );
    assert_eq!(
        resolve(history, &label, |_| Ok(true)).unwrap(),
        Err(Missing::Ambiguous)
    );
}

#[test]
fn current_key_cannot_be_substituted_even_in_this_epoch() {
    let (mut t, c, e) = fixture();
    let a = &mut Allocation {
        evidence: &e,
        cursor: 0,
    };
    let mut key = reserve(&mut t, a, &c, 0, "m").unwrap();
    key.placement.push('x');
    assert_eq!(
        observe(&mut t, a, &c, &key, Observation::Unknown).unwrap(),
        ObservationResult::Stale
    );
    assert_eq!(
        latest(&t.state, &json!(key.object)).unwrap().phase,
        Phase::Starting
    );
}

#[test]
fn replay_rejects_an_invented_restart() {
    let (mut t, c, e) = fixture();
    let mut a = Allocation {
        evidence: &e,
        cursor: 0,
    };
    let k = reserve(&mut t, &mut a, &c, 0, "m").unwrap();
    observe(&mut t, &mut a, &c, &k, Observation::end(Cause::LeaseEnded)).unwrap();
    let mut stored = json!(t.state.instances);
    stored["rows"][&k.instance]["restart"] = json!(true);
    t.state.instances = serde_json::from_value(stored).unwrap();
    assert!(validate(&t.state).unwrap_err().contains("event history"));
}

#[test]
fn retired_resource_ends_without_a_restart() {
    let (mut t, c, e) = fixture();
    let mut a = Allocation {
        evidence: &e,
        cursor: 0,
    };
    let k = reserve(&mut t, &mut a, &c, 0, "m").unwrap();
    t.state.objects[1]["state"] = json!("retired");
    boot(&mut t, &mut a, &c).unwrap();
    assert_eq!(t.state.instances.rows[&k.instance].phase, Phase::Ended);
    assert!(pending(&t.state).is_empty());
}

#[test]
fn a_late_absence_can_release_only_the_correlated_barrier() {
    let (mut t, c, e) = fixture();
    let a = &mut Allocation {
        evidence: &e,
        cursor: 0,
    };
    let k = reserve(&mut t, a, &c, 0, "m").unwrap();
    assert!(teardown(&mut t, a, &c, &k, false).unwrap());
    boot(&mut t, a, &c).unwrap();
    let mut wrong = k.clone();
    wrong.placement.push('x');
    assert!(!teardown(&mut t, a, &c, &wrong, true).unwrap());
    assert!(
        stop_ended(&t.state, &wrong)
            .unwrap_err()
            .contains("INST-008")
    );
    assert_eq!(stop_ended(&t.state, &k), Ok(Some(false)));
    assert!(t.state.instances.rows[&k.instance].blocks_start());
    observe(&mut t, a, &c, &k, Observation::end(Cause::Exited)).unwrap();
    assert!(t.state.instances.rows[&k.instance].blocks_start());
    assert!(teardown(&mut t, a, &c, &k, true).unwrap());
    let row = &t.state.instances.rows[&k.instance];
    assert_eq!(
        row.end.as_ref().unwrap().end_cause,
        Cause::ControllerRestarted
    );
    assert!(!row.blocks_start());
    assert_eq!(stop_ended(&t.state, &k), Ok(Some(true)));
    assert_eq!(
        t.records
            .iter()
            .filter(|r| r["data"]["endCause"].is_string())
            .count(),
        1
    );
}

#[test]
fn workload_claim_is_bound_to_the_running_reservation() {
    let (mut t, c, e) = fixture();
    let mut alloc = Allocation {
        evidence: &e,
        cursor: 0,
    };
    let key = reserve(&mut t, &mut alloc, &c, 0, "m").unwrap();
    let blocked = Err(LaunchBlock::Reservation);
    assert_eq!(workload(&t.state, &key), blocked);
    assert_eq!(probe_refusal(&t.state, &key), None);
    observe(
        &mut t,
        &mut alloc,
        &c,
        &key,
        Observation::Running { provider_id: None },
    )
    .unwrap();
    assert_eq!(workload(&t.state, &key), Ok(()));
    assert_eq!(probe_refusal(&t.state, &key), None);
    let mut other = key.clone();
    other.placement.push_str("-other");
    assert_eq!(workload(&t.state, &other), blocked);
    other.epoch += 1;
    assert_eq!(workload(&t.state, &other), Err(LaunchBlock::Epoch));
    observe(&mut t, &mut alloc, &c, &key, Observation::Unknown).unwrap();
    assert_eq!(workload(&t.state, &key), blocked);
    assert_eq!(probe_refusal(&t.state, &key), None);
    observe(
        &mut t,
        &mut alloc,
        &c,
        &key,
        Observation::end(Cause::Exited),
    )
    .unwrap();
    assert_eq!(workload(&t.state, &key), blocked);
    assert_eq!(
        probe_refusal(&t.state, &key),
        Some(LaunchBlock::Reservation)
    );
    assert_eq!(probe_refusal(&t.state, &other), None);
    other.instance.push_str("-unknown");
    assert_eq!(probe_refusal(&t.state, &other), None);
}

fn unregister(t: &mut Transition, a: &mut Allocation<'_>, c: &Context) {
    t.state.objects[1]["state"] = json!("retired");
    let object = t.state.objects[1].clone();
    t.state.invocations.push(json!({"id":"remove","attempt":1,"object":"o","state":"in-progress",
        "sender":"root","caller":"root","target":"management","operation":c.qualified("unregister.v1"),
        "contract":{"spec":{"effect":"remove"}}}));
    crate::retirement::execute(t, a, c, 1, &object).unwrap();
}

#[test]
fn unregister_stops_each_retained_id_once_and_keeps_the_first_end() {
    for lost in [false, true] {
        let (mut t, c, mut e) = fixture();
        let mut a = Allocation {
            evidence: &e,
            cursor: 0,
        };
        let first = reserve(&mut t, &mut a, &c, 0, "m").unwrap();
        observe(&mut t, &mut a, &c, &first, Observation::end(Cause::Exited)).unwrap();
        t.state
            .objects
            .push(json!({"kind":"Pool","name":"core","status":{"epoch":2}}));
        t.state.invocations[0]["placement"]["placement"] = json!("another");
        let second = reserve(&mut t, &mut a, &c, 0, "m").unwrap();
        if lost {
            observe(
                &mut t,
                &mut a,
                &c,
                &second,
                Observation::Gone {
                    evidence: Loss::MachineLost,
                },
            )
            .unwrap();
            t.state.objects[0]["state"] = json!("retired");
        }
        unregister(&mut t, &mut a, &c);
        e.ids.drain(..a.cursor);
        for key in [&second, &first] {
            assert_eq!(t.external_intents.len(), 1);
            let intent = t.external_intents.pop().unwrap();
            assert_eq!(intent["operation"], c.qualified("stop-instance.v1"));
            assert_eq!(intent["instanceKey"], json!(key));
            assert_eq!(intent["epoch"], 2);
            assert_eq!(intent["lastStop"], true);
            assert!(t.state.objects.iter().any(|v| v["id"] == "o"));
            let reply = |k: &Key| crate::lifecycle::Report::StopInstance {
                instance: k.instance.clone(),
                object: k.object.clone(),
                machine: k.machine.clone(),
                outcome: if lost && k == &first {
                    "unknown"
                } else {
                    "succeeded"
                }
                .into(),
            };
            if key == &first {
                crate::lifecycle::report(&mut t, &e, "remove", reply(&second), &c).unwrap();
                assert_eq!(t.reply["ignored"], true);
                assert_eq!(t.state.invocations[1]["state"], "in-progress");
            }
            let used = t.records.len();
            crate::lifecycle::report(&mut t, &e, "remove", reply(key), &c).unwrap();
            e.ids.drain(..t.records.len() - used);
        }
        assert_eq!(t.state.invocations[1]["state"], "succeeded");
        assert!(t.external_intents.is_empty());
        assert!(!t.state.objects.iter().any(|v| v["id"] == "o"));
        assert_eq!(
            t.state.instances.rows[&first.instance]
                .end
                .as_ref()
                .unwrap()
                .end_cause,
            Cause::Exited
        );
        assert_eq!(t.state.instances.rows[&first.instance].owed, lost);
        assert_eq!(stop_ended(&t.state, &first), Ok(Some(!lost)));
        let reports: Vec<_> = t
            .records
            .iter()
            .map(|r| &r["data"])
            .filter(|r| r["action"] == "retirement-part-reported")
            .map(|r| r["instance"].clone())
            .collect();
        assert_eq!(reports, [json!(second.instance), json!(first.instance)]);
        let ended = t
            .records
            .iter()
            .find(|r| r["data"]["action"] == "retirement-ended")
            .unwrap();
        let parts = ended["data"]["parts"].as_array().unwrap();
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0]["instance"], second.instance);
        assert_eq!(parts[1]["instance"], first.instance);
        if lost {
            assert_eq!(
                t.state.instances.rows[&second.instance].loss,
                Some(Loss::MachineLost)
            );
        }
        validate(&t.state).unwrap();
    }
}

#[test]
fn unregister_stops_older_instance_when_newer_stop_is_blocked() {
    use crate::lifecycle::Report;

    let (mut t, c, mut e) = fixture();
    let mut a = Allocation {
        evidence: &e,
        cursor: 0,
    };
    t.state.objects[0]["first_start"] = json!(false);
    crate::machines::admit_fixture(&mut t.state, "m", "test-runtime");
    t.state.objects.extend([
        json!({"kind":"Resource","id":"provider","state":"ready","revision":"rev"}),
        json!({"kind":"Resource","id":"missing-provider","state":"ready","revision":"rev"}),
    ]);
    let older = reserve(&mut t, &mut a, &c, 0, "provider").unwrap();
    observe(&mut t, &mut a, &c, &older, Observation::end(Cause::Exited)).unwrap();
    t.state.invocations[0]["placement"]["placement"] = json!("another");
    let newer = reserve(&mut t, &mut a, &c, 0, "missing-provider").unwrap();
    observe(&mut t, &mut a, &c, &newer, Observation::end(Cause::Exited)).unwrap();

    // Only the older Instance's original provider is available at removal.
    t.state.objects.retain(|o| o["id"] != newer.provider);
    let (calls, blocked) = model::last_stops(
        &[
            (&newer.instance, &newer.provider),
            (&older.instance, &older.provider),
        ],
        "provider",
    );
    unregister(&mut t, &mut a, &c);
    let parts = t.state.invocations[1]["retirement"]["parts"]
        .as_array()
        .unwrap();
    assert_eq!(
        parts
            .iter()
            .map(|p| p["instance"].as_str().unwrap())
            .collect::<Vec<_>>(),
        blocked
    );
    assert_eq!(parts[0]["name"], "stop");
    let diagnostic = &parts[0]["diagnostics"][0];
    assert_eq!(diagnostic["ruleId"], "MCH-011");
    assert!(
        diagnostic["message"]["text"]
            .as_str()
            .unwrap()
            .contains("binding")
    );
    assert_eq!(
        t.external_intents
            .iter()
            .map(|intent| intent["inputs"]["instance"].as_str().unwrap())
            .collect::<Vec<_>>(),
        calls,
        "LIF-036 requires the older Instance's last stop even after a blocked stop"
    );
    let intent = t.external_intents.pop().unwrap();
    let operation = c.qualified("stop-instance.v1");
    assert_eq!(intent["operation"], operation);
    assert_eq!(intent["lastStop"], true);
    assert_eq!(intent["instanceKey"], json!(older));
    assert_eq!(intent["provider"], older.provider);
    assert!(t.state.objects.iter().any(|o| o["id"] == "o"));

    let mut report = |t: &mut Transition, reply| {
        e.ids.retain(|id| !t.state.allocated_ids.contains(id));
        crate::lifecycle::report(t, &e, "remove", reply, &c).unwrap();
    };
    report(
        &mut t,
        Report::ProviderCallReady {
            operation: operation.clone(),
            placement: Value::Null,
        },
    );
    assert_eq!(t.reply["accepted"], true);
    report(
        &mut t,
        Report::ProviderReply {
            record: json!({"type":"provider-call","subject":older.object,"data":{
                "operation":operation,"instance":older.instance,"machine":older.machine,
                "provider":older.provider,"attempt":older.placement,"outcome":"succeeded"}}),
            observation: Some(json!({"instance":older.instance,"state":"stopped"})),
            bridge: None,
        },
    );
    assert_eq!(t.state.invocations[1]["state"], "succeeded");
    assert!(!t.state.objects.iter().any(|o| o["id"] == "o"));
    assert!(t.external_intents.is_empty());
    validate(&t.state).unwrap();
}

#[test]
fn unregister_without_an_instance_makes_no_provider_call() {
    let (mut t, c, e) = fixture();
    unregister(
        &mut t,
        &mut Allocation {
            evidence: &e,
            cursor: 0,
        },
        &c,
    );
    assert!(t.external_intents.is_empty());
    assert_eq!(t.state.invocations[1]["state"], "succeeded");
}

#[test]
fn a_stop_distinguishes_missing_history_from_an_unissued_id() {
    let (mut t, c, e) = fixture();
    let key = reserve(
        &mut t,
        &mut Allocation {
            evidence: &e,
            cursor: 0,
        },
        &c,
        0,
        "m",
    )
    .unwrap();
    assert_eq!(stop_ended(&t.state, &key), Ok(Some(false)));
    t.state = serde_json::from_value(json!(t.state)).unwrap();
    t.state.instances.rows.clear();
    assert_eq!(stop_ended(&t.state, &key), Ok(None));
    let unknown = Key {
        instance: "unissued".into(),
        ..key
    };
    assert!(
        stop_ended(&t.state, &unknown)
            .unwrap_err()
            .contains("INST-012")
    );
}

#[test]
fn an_interface_with_clients_requires_signed_retirement() {
    let (t, _, _) = fixture();
    let interface = json!({"kind":"Interface","id":"client-host","_clients":[{"id":"client"}]});
    assert_eq!(
        crate::retirement::preflight(&t.state, &interface, false),
        Some(("unavailable", "CNF-012"))
    );
}

#[cfg(feature = "test-hooks")]
#[test]
fn fixture_confirmation_is_for_one_interface_and_one_transition_only() {
    let (mut t, c, _) = fixture();
    let mut interface =
        json!({"kind":"Interface","id":"other","state":"retired","_clients":[{"id":"client"}]});
    t.state.test_confirmed_interface_retirement = Some("client-host".into());
    let refusal = Some(("unavailable", "CNF-012"));
    assert_eq!(
        crate::retirement::preflight(&t.state, &interface, false),
        refusal
    );
    interface["id"] = json!("client-host");
    assert_eq!(
        crate::retirement::preflight(&t.state, &interface, true),
        refusal
    );
    assert_eq!(
        crate::retirement::preflight(&t.state, &interface, false),
        None
    );
    let mut stored = serde_json::to_value(&t.state).unwrap();
    assert!(stored.get("test_confirmed_interface_retirement").is_none());
    stored["test_confirmed_interface_retirement"] = json!("client-host");
    assert!(serde_json::from_value::<State>(stored).is_err());
    let next = crate::step_owned(
        t.state,
        crate::Input::ExportRecords { unreadable: vec![] },
        &c,
    )
    .unwrap();
    assert_eq!(
        crate::retirement::preflight(&next.state, &interface, false),
        refusal
    );
}

#[test]
fn uncertain_home_keeps_a_retired_resource() {
    let (mut t, c, _) = fixture();
    t.state
        .resource_data
        .insert("o".into(), crate::ResourceData::Unknown);
    assert_eq!(
        crate::retirement::preflight(&t.state, &t.state.objects[1], true),
        Some(("conflict", "LIF-017"))
    );
    t.state.objects[1]["state"] = json!("retired");
    let route = json!({"operation":c.qualified("unregister.v1"),"arguments":{"object":{"kind":"Resource","name":"demo"},"revision":t.state.objects[1]["revision"]}});
    assert_eq!(
        crate::lifecycle::preflight(&t.state, &route, &c).unwrap(),
        Some(("unavailable", "LIF-035"))
    );
}

#[test]
fn verify_sig_diagnostic() {
    let (t, c, _) = fixture();
    let interface = json!({"kind":"Interface","id":"client-host","_clients":[{"id":"client"}]});
    let (reason, rule) = crate::retirement::preflight(&t.state, &interface, false).unwrap();
    assert_eq!((reason, rule), ("unavailable", "CNF-012"));
    let route = json!({"operation":c.qualified("retire.v1"),"tool":"management.retire.v1"});
    let diagnostic = crate::explain::diagnostic(&t.state, &route, &c, reason, rule).unwrap();
    assert_eq!(diagnostic["ruleId"], rule);
    assert!(
        diagnostic["message"]["text"]
            .as_str()
            .unwrap()
            .contains("signature")
    );
}

#[test]
fn verify_sig_work() {
    let (mut t, _, _) = fixture();
    t.state
        .invocations
        .push(json!({"state":"in-progress","target":"o","sender":"worker"}));
    assert_eq!(
        crate::retirement::preflight(&t.state, &t.state.objects[1], false),
        Some(("unavailable", "CNF-012"))
    );
}
