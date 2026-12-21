//! Differential test. The oracle searches the history for witnesses, separately
//! for each question. In particular it never clears debt just because it found
//! a terminal event.
use super::decision::{Intent, Settlement, Supervisor};
use super::{Cause, End, Event, LaunchBlock, Loss, Observation, Operation, Phase, StopReply};

#[derive(Debug, PartialEq)]
struct Answer {
    phase: Phase,
    visible: Phase,
    live: bool,
    needs_stop: bool,
    observed: Option<String>,
    provider: Option<String>,
    ran: bool,
    end: Option<End>,
    loss: Option<Loss>,
    retirement: Option<&'static str>,
    debt: bool,
    blocked: bool,
    teardown: Option<bool>,
    restart: bool,
    disconnected: bool,
    dispatch: Result<(), LaunchBlock>,
}

mod reference;
pub(super) use reference::last_stops;
use reference::reference;

fn actual(h: &[Event], role: Supervisor, request: Intent) -> Answer {
    let s = super::decision::decide(h, role);
    Answer {
        phase: s.phase,
        visible: s.visible(request.unreachable),
        live: s.live(),
        needs_stop: s.needs_stop(),
        observed: s.observed_at.clone(),
        provider: s.provider_id.clone(),
        ran: s.ran,
        end: s.end.clone(),
        loss: s.loss,
        retirement: s.retirement.map(Settlement::outcome),
        debt: s.owed,
        blocked: s.blocks_start(),
        teardown: s.teardown,
        restart: s.restart,
        disconnected: s.disconnected,
        dispatch: s.dispatch(request),
    }
}

// Deterministic xorshift64. Each step draws a new event and a new intent.
// Compare every prefix so a later boot cannot conceal an earlier divergence.
fn draw(seed: &mut u64) -> usize {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    *seed as usize
}

fn check_prefix(case: usize, h: &[Event], role: Supervisor, request: Intent) {
    let differs =
        |events: &[Event]| actual(events, role, request) != reference(events, role, request);
    if !differs(h) {
        return;
    }
    // Keep the required reservation and remove events while the mismatch survives.
    let mut reduced = h.to_vec();
    let mut i = 1;
    while i < reduced.len() {
        let event = reduced.remove(i);
        if differs(&reduced) {
            i = 1;
        } else {
            reduced.insert(i, event);
            i += 1;
        }
    }
    assert_eq!(
        actual(&reduced, role, request),
        reference(&reduced, role, request),
        "case {case} {role:?} {request:?} reduced from {h:?} to {reduced:?}"
    );
}

// Reserve and claim the stop before racing the program exit with the receipt.
// Generate both orders, with either immediate or delayed confirmation.
fn guest_stop_race(exit_first: bool, uncertain: bool, code: Option<i32>) -> Vec<Event> {
    let mut events = vec![
        Event::Observed {
            observation: Observation::Running { provider_id: None },
            at: "running".into(),
        },
        Event::StopReserved,
        Event::Claim {
            operation: Operation::Stop,
        },
    ];
    let end = End {
        end_cause: Cause::Exited,
        exit_code: code.map(Into::into),
        signal: None,
        requested_by: None,
    };
    let exit = Event::Observed {
        observation: Observation::Ended { end },
        at: "exit".into(),
    };
    let owed = Event::StopReply {
        reply: StopReply::Owed,
        at: "owed".into(),
    };
    events.extend(if exit_first {
        [exit, owed]
    } else {
        [owed, exit]
    });
    if uncertain {
        events.push(Event::Teardown { absent: false });
    }
    events.push(Event::Teardown { absent: true });
    events
}

// Each adjacent pair of boots represents a stop after the first commit
// but before the controller got to this Resource in its startup sweep.
fn interrupted_boot(boots: usize, resolution: Event) -> Vec<Event> {
    let mut events = vec![Event::Observed {
        observation: Observation::Running { provider_id: None },
        at: "running".into(),
    }];
    events.extend((0..boots).map(|n| Event::Boot {
        at: format!("boot-{n}"),
    }));
    events.push(resolution);
    events.push(Event::Boot { at: "later".into() });
    events
}

const IDS: &[Option<&str>] = &[
    Some(""),
    Some("bad\0id"),
    Some("x\n"),
    Some("\u{7f}"),
    Some("a\u{85}"),
    None,
    Some("空 / unit #1"),
    Some(" "),
    Some("unit"),
    Some("other"),
];

fn id_reports() -> Vec<Event> {
    IDS.iter()
        .enumerate()
        .map(|(i, id)| Event::Observed {
            observation: Observation::Running {
                provider_id: id.map(String::from),
            },
            at: i.to_string(),
        })
        .collect()
}

#[test]
fn invalid_provider_ids_leave_room_for_the_first_usable_id() {
    let role = Supervisor {
        local: false,
        built_in: true,
        resource: true,
    };
    let mut h = vec![Event::Start {
        automatic: false,
        retired: false,
    }];
    let mut request = intent(&mut 234);
    request.operation = Operation::Stop;
    request.unreachable = false;
    for event in id_reports() {
        h.push(event);
        check_prefix(10_000, &h, role, request);
    }
    assert_eq!(
        actual(&h, role, request).provider.as_deref(),
        Some("空 / unit #1")
    );
}

#[test]
fn generated_instance_histories_match_reference() {
    let mut seed = 0x85ed_1571_a116_bc13;
    let ops = [Operation::Start, Operation::Inspect, Operation::Stop];
    let mut seen = [0; 25];
    for case in 0..10_000 {
        let race = case % 32 < 4;
        let crash = matches!(case % 32, 4..=7);
        let local = !race && draw(&mut seed).is_multiple_of(3);
        let role = Supervisor {
            local,
            built_in: crash || local || draw(&mut seed) & 1 == 0,
            resource: crash || draw(&mut seed) & 1 == 0,
        };
        let mut h = vec![Event::Start {
            automatic: !crash && draw(&mut seed) & 3 == 0,
            retired: !crash && draw(&mut seed) & 7 == 0,
        }];
        check_prefix(case, &h, role, intent(&mut seed));
        let prefix = if race {
            let code = [None, Some(0), Some(137)][draw(&mut seed) % 3];
            guest_stop_race(case & 1 != 0, case & 2 == 0, code)
        } else if crash {
            let resolution = if case & 1 == 0 {
                Event::Consumed
            } else {
                Event::Retired
            };
            interrupted_boot(2 + draw(&mut seed) % 4, resolution)
        } else if case % 32 == 8 {
            id_reports()
        } else {
            vec![]
        };
        for event in prefix {
            h.push(event);
            check_prefix(case, &h, role, intent(&mut seed));
        }
        for n in 0..1 + draw(&mut seed) % 35 {
            let x = draw(&mut seed);
            let at = format!("t{n}");
            let observation = |observation| Event::Observed {
                observation,
                at: at.clone(),
            };
            let choice = draw(&mut seed) % seen.len();
            seen[choice] += 1;
            let e = match choice {
                0 => Event::Claim {
                    operation: ops[x % 3],
                },
                1 => Event::Receipt {
                    operation: ops[x % 3],
                    outcome: ["succeeded", "failed", "unknown"][(x / 3) % 3].into(),
                },
                2 => observation(Observation::Starting),
                3 | 4 => observation(Observation::Running {
                    provider_id: IDS[x % IDS.len()].map(String::from),
                }),
                5 => observation(Observation::Unknown),
                6 => observation(Observation::Gone {
                    evidence: [Loss::ProgramGone, Loss::MachineLost, Loss::RuntimeChanged][x % 3],
                }),
                7 | 8 => {
                    let end_cause = [
                        Cause::Exited,
                        Cause::Expired,
                        Cause::OutOfMemory,
                        Cause::StartFailed,
                        Cause::LeaseEnded,
                        Cause::MachineStopped,
                        Cause::ProxyExited,
                        Cause::ConduitClosed,
                        Cause::Retired,
                        Cause::Stopped,
                        // Exercise the fold even for a cause the role cannot submit.
                        Cause::ControllerRestarted,
                    ][x % 11];
                    let requested_by = match draw(&mut seed) % 8 {
                        0 => Some(String::new()),
                        1 => Some("root".into()),
                        2 => None,
                        _ => (end_cause == Cause::Stopped).then(|| "root".into()),
                    };
                    let numbers = [
                        None,
                        Some(0.into()),
                        Some(9.into()),
                        Some((-1).into()),
                        Some(u64::MAX.into()),
                        serde_json::Number::from_f64(0.5),
                    ];
                    let end = End {
                        end_cause,
                        requested_by,
                        exit_code: numbers[(x / 11) % numbers.len()].clone(),
                        signal: numbers[draw(&mut seed) % numbers.len()].clone(),
                    };
                    observation(Observation::Ended { end })
                }
                9 | 10 => Event::StopReserved,
                11..=13 => Event::StopReply {
                    reply: [
                        StopReply::Succeeded,
                        StopReply::Failed,
                        StopReply::Unknown,
                        StopReply::Lost,
                        if local {
                            StopReply::Lost
                        } else {
                            StopReply::Owed
                        },
                        StopReply::Unavailable,
                    ][x % 6],
                    at,
                },
                14 => Event::Disconnected,
                15 => Event::Reconnected,
                16 => Event::Boot { at },
                17 => Event::Consumed,
                18 | 19 => Event::Teardown { absent: x & 1 == 0 },
                20 => Event::Retired,
                21 => Event::Reconciled,
                22 => Event::RestartSucceeded,
                _ if !local => Event::RoleStopReply {
                    reply: [
                        StopReply::Owed,
                        StopReply::Succeeded,
                        StopReply::Unknown,
                        StopReply::Failed,
                    ][x % 4],
                },
                _ => Event::Reconnected,
            };
            h.push(e);
            check_prefix(case, &h, role, intent(&mut seed));
        }
    }
    assert!(seen.iter().all(|n| *n > 0));
}

fn intent(seed: &mut u64) -> Intent {
    let y = draw(seed);
    Intent {
        operation: [
            Operation::Start,
            Operation::Inspect,
            Operation::Stop,
            Operation::Workload,
        ][y % 4],
        current_key: y & 12 != 0,
        current_epoch: y & 48 != 0,
        binding: y & 192 != 0,
        unreachable: y & 256 == 0,
        unregister: y & 512 == 0,
        declared_lost: y & 3072 == 0,
        grant: y & 4096 != 0,
    }
}

// Replay the same matrix through the pure decision and the guest protocol.
pub(crate) const PRIOR_ENDS: [Option<Cause>; 3] =
    [None, Some(Cause::Exited), Some(Cause::ControllerRestarted)];
pub(crate) const STOP_REPLIES: [StopReply; 5] = [
    StopReply::Succeeded,
    StopReply::Failed,
    StopReply::Unknown,
    StopReply::Owed,
    StopReply::Lost,
];

pub(crate) fn check_guest_history(row: &super::Row) {
    let mut seed = 1;
    for n in 1..=row.events.len() {
        check_prefix(n, &row.events[..n], row.supervisor(), intent(&mut seed));
    }
}

#[test]
fn end_retirement_and_debt_are_independent() {
    use StopReply::*;
    for prior in PRIOR_ENDS {
        for reply in STOP_REPLIES {
            let role = Supervisor {
                local: false,
                built_in: true,
                resource: true,
            };
            let mut h = vec![
                Event::Start {
                    automatic: false,
                    retired: false,
                },
                Event::Observed {
                    observation: Observation::Running { provider_id: None },
                    at: "0".into(),
                },
                Event::Retired,
                Event::StopReserved,
                Event::Claim {
                    operation: Operation::Stop,
                },
            ];
            match prior {
                Some(Cause::Exited) => h.push(Event::Observed {
                    observation: Observation::Ended {
                        end: End {
                            end_cause: Cause::Exited,
                            exit_code: None,
                            signal: None,
                            requested_by: None,
                        },
                    },
                    at: "1".into(),
                }),
                Some(_) => h.push(Event::Boot { at: "1".into() }),
                _ => {}
            }
            h.push(Event::StopReply {
                reply,
                at: "2".into(),
            });
            let s = super::decision::decide(&h, role);
            let ended = prior.or((reply == Succeeded).then_some(Cause::Retired));
            assert_eq!(s.end.as_ref().map(|e| e.end_cause), ended);
            assert_eq!(
                s.retirement,
                Some(if ended.is_some() {
                    Settlement::Succeeded
                } else if reply == Failed {
                    Settlement::Failed
                } else {
                    Settlement::Unknown
                })
            );
            assert_eq!(s.owed, matches!(reply, Owed | Unknown | Lost));
            assert_eq!(
                s.blocks_start(),
                ended.is_none() || matches!(reply, Owed | Unknown | Lost)
            );
            assert!(!s.restart);

            // Extend the two owed rows without a boot. In the no-prior-end
            // row the program exits after the provider has recorded the stop.
            if reply == Owed && prior != Some(Cause::ControllerRestarted) {
                if prior.is_none() {
                    h.push(Event::Observed {
                        observation: Observation::Ended {
                            end: End {
                                end_cause: Cause::Exited,
                                exit_code: None,
                                signal: None,
                                requested_by: None,
                            },
                        },
                        at: "3".into(),
                    });
                }
                for absent in [None, Some(false), Some(true)] {
                    if let Some(absent) = absent {
                        h.push(Event::Teardown { absent });
                    }
                    let s = super::decision::decide(&h, role);
                    assert_eq!(
                        s.end,
                        Some(End {
                            end_cause: Cause::Exited,
                            exit_code: None,
                            signal: None,
                            requested_by: None
                        }),
                        "{h:?}"
                    );
                    assert_eq!(s.retirement, Some(Settlement::Succeeded), "{h:?}");
                    assert_eq!(s.owed, absent != Some(true), "{h:?}");
                    assert_eq!(s.blocks_start(), s.owed, "{h:?}");
                    assert!(!s.restart);
                }
            }
        }
    }
}

// Reduced from the guest race. A zero exit status still describes only
// the program. The provider can confirm its stop after the end.
#[test]
fn owed_then_zero_exit_needs_a_whole_unit_stop() {
    let role = Supervisor {
        local: false,
        built_in: false,
        resource: true,
    };
    let end = End {
        end_cause: Cause::Exited,
        exit_code: Some(0.into()),
        signal: None,
        requested_by: None,
    };
    let mut h = vec![
        Event::Start {
            automatic: false,
            retired: false,
        },
        Event::StopReply {
            reply: StopReply::Owed,
            at: "owed".into(),
        },
        Event::Observed {
            observation: Observation::Ended { end: end.clone() },
            at: "exit".into(),
        },
    ];
    let s = super::decision::decide(&h, role);
    assert!(s.owed && s.blocks_start());
    assert_eq!(s.end.as_ref(), Some(&end));
    h.push(Event::Observed {
        observation: Observation::Gone {
            evidence: Loss::ProgramGone,
        },
        at: "gone".into(),
    });
    let s = super::decision::decide(&h, role);
    assert!(s.owed && s.blocks_start());
    for confirmation in [
        Event::StopReply {
            reply: StopReply::Succeeded,
            at: "stop".into(),
        },
        Event::Observed {
            observation: Observation::Ended {
                end: End {
                    end_cause: Cause::Retired,
                    exit_code: None,
                    signal: None,
                    requested_by: None,
                },
            },
            at: "stop".into(),
        },
    ] {
        h.push(confirmation);
        let s = super::decision::decide(&h, role);
        assert!(!s.owed && !s.blocks_start());
        assert_eq!(s.end.as_ref(), Some(&end));
        h.pop();
    }
}

// Minimized from case 14. A positive reply settles the stop even when
// program-gone already fixed the terminal phase. No second end is possible.
#[test]
fn confirmed_stop_after_program_gone() {
    let supervisor = Supervisor {
        local: false,
        built_in: false,
        resource: false,
    };
    let state = super::decision::decide(
        &[
            Event::Start {
                automatic: false,
                retired: false,
            },
            Event::Observed {
                observation: Observation::Gone {
                    evidence: Loss::ProgramGone,
                },
                at: "1".into(),
            },
            Event::StopReply {
                reply: StopReply::Succeeded,
                at: "2".into(),
            },
        ],
        supervisor,
    );
    assert_eq!(state.loss, Some(Loss::ProgramGone));
    assert_eq!(state.retirement, Some(Settlement::Succeeded));
    assert!(state.end.is_none());
}
