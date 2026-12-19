//! Rules over the supplied facts. Only data types cross the boundary.
//! A terminal observation cuts off the process timeline, while cleanup,
//! retirement and restart obligations each have their own lifetime.
use super::{
    Answer, Cause, End, Event, Intent, LaunchBlock, Loss, Observation, Operation, Phase, StopReply,
    Supervisor,
};

// LIF-036, INST-008. For a guest with one ready provider, each retained
// ID independently requires a call to its original provider or a record
// of why the call could not be made.
pub fn last_stops<'a>(
    retained: &[(&'a str, &str)],
    ready_provider: &str,
) -> (Vec<&'a str>, Vec<&'a str>) {
    let mut calls = Vec::new();
    let mut blocked = Vec::new();
    for &(id, original_provider) in retained {
        if original_provider == ready_provider {
            calls.push(id);
        } else {
            blocked.push(id);
        }
    }
    (calls, blocked)
}

fn reported_end(e: &End, ran: bool) -> bool {
    // INST-014 and instance.v1. The requester belongs exclusively to a
    // root stop. A reported signal is a positive integer.
    for (value, minimum) in [(&e.signal, 1.0), (&e.exit_code, f64::NEG_INFINITY)] {
        if let Some(value) = value {
            let n = value.as_f64().unwrap();
            if n < minimum || n != n.floor() {
                return false;
            }
        }
    }
    match (e.end_cause, e.requested_by.as_deref()) {
        (Cause::Stopped, Some(name)) => !name.is_empty(),
        (Cause::Stopped, None) | (_, Some(_)) => false,
        (Cause::StartFailed, None) => !ran,
        _ => true,
    }
}

// INST-017. The first usable opaque ID stays with the Instance. Unicode
// control codes (C0, DEL and C1) cannot be part of that fact.
fn usable_id(text: &str) -> bool {
    text.chars().next().is_some() && text.chars().all(|c| matches!(c as u32, 32..=126 | 160..))
}

fn cleanup_confirmed(e: &Event) -> bool {
    matches!(
        e,
        Event::Teardown { absent: true }
            | Event::RoleStopReply {
                reply: StopReply::Succeeded
            }
    )
}

// INST-002. Look at the most recent retirement request, independent of
// role cleanup. A first end anywhere suffices for a pending retirement.
fn retirement(history: &[Event], ended: bool) -> Option<&'static str> {
    use StopReply::*;
    for e in history.iter().rev() {
        match e {
            Event::Reconciled => return Some("succeeded"),
            Event::StopReserved | Event::StopReply { .. } if ended => return Some("succeeded"),
            Event::StopReserved => return None,
            Event::StopReply { reply, .. } => {
                return Some(match reply {
                    Succeeded => "succeeded",
                    Failed => "failed",
                    Unavailable => "unavailable",
                    Owed | Unknown | Lost => "unknown",
                });
            }
            _ => {}
        }
    }
    None
}

pub(super) fn reference(history: &[Event], role: Supervisor, request: Intent) -> Answer {
    use StopReply::*;
    let Event::Start { automatic, retired } = history[0] else {
        unreachable!()
    };
    let mut phase = Phase::Starting;
    let mut observed = None;
    let mut providers = Vec::new();
    let mut ran = false;
    let mut end = None;
    let mut loss = None;
    let mut cutoff = history.len();
    let first_cleanup = history.iter().position(cleanup_confirmed);
    // INST-013 to INST-016. Record observations only through the first
    // loss or end. Uncertainty carries no observation timestamp.
    for (i, event) in history.iter().enumerate() {
        match event {
            Event::Boot { at } if role.built_in => {
                observed = Some(at.clone());
                end = Some(End {
                    end_cause: Cause::ControllerRestarted,
                    requested_by: None,
                    signal: None,
                    exit_code: None,
                });
            }
            Event::StopReply {
                reply: Succeeded,
                at,
            } => {
                observed = Some(at.clone());
                end = Some(End {
                    end_cause: Cause::Retired,
                    requested_by: None,
                    signal: None,
                    exit_code: None,
                });
            }
            Event::Observed { at, observation } => {
                match observation {
                    Observation::Gone { evidence } => loss = Some(*evidence),
                    Observation::Ended { end: report } if reported_end(report, ran) => {
                        end = Some(report.clone())
                    }
                    Observation::Unknown => {
                        phase = Phase::Unknown;
                        continue;
                    }
                    Observation::Starting if !ran && phase != Phase::Stopping => {
                        phase = Phase::Starting
                    }
                    Observation::Running { provider_id } if phase != Phase::Stopping => {
                        providers.extend(provider_id.iter());
                        ran = true;
                        phase = Phase::Running;
                    }
                    _ => continue,
                }
                observed = Some(at.clone());
            }
            Event::StopReserved | Event::StopReply { reply: Owed, .. } => phase = Phase::Stopping,
            Event::StopReply {
                reply: Unknown | Lost | Unavailable,
                ..
            } => phase = Phase::Unknown,
            Event::Teardown { absent: false } if first_cleanup.is_none_or(|n| i < n) => {
                phase = Phase::Unknown
            }
            e if cleanup_confirmed(e) => phase = Phase::Unknown,
            _ => {}
        }
        if end.is_some() || loss.is_some() {
            phase = if loss.is_some() {
                Phase::Lost
            } else {
                Phase::Ended
            };
            cutoff = i;
            break;
        }
    }
    let live = cutoff == history.len();
    let provider = providers.into_iter().find(|id| usable_id(id)).cloned();

    // INST-007. The boot that ended a Resource grants one attempt. Only
    // its consumption, replacement or retirement can withdraw it.
    let restart = matches!(history.get(cutoff), Some(Event::Boot { .. }))
        && role.resource
        && !retired
        && !history.contains(&Event::Retired)
        && (!automatic || history[..cutoff].contains(&Event::RestartSucceeded))
        && !history[cutoff + 1..].contains(&Event::Consumed);

    // INST-005, INST-010. Each obligation needs a subsequent whole-unit
    // confirmation, even beyond the terminal prefix. A program exit alone
    // has no bearing on the other processes in the unit.
    let last_proof = history.iter().rposition(|e| match e {
        Event::StopReply {
            reply: Succeeded, ..
        } => true,
        Event::Observed {
            observation: Observation::Ended { end },
            ..
        } => matches!(end.end_cause, Cause::Stopped | Cause::Retired) && reported_end(end, ran),
        _ => cleanup_confirmed(e),
    });
    let barrier = history[..cutoff]
        .iter()
        .position(|e| matches!(e, Event::Teardown { absent: false }));
    let teardown = match (first_cleanup, barrier) {
        (Some(_), _) => Some(true),
        (None, Some(start)) => Some(last_proof.is_some_and(|proof| proof > start)),
        _ => None,
    };
    let unpaid = &history[last_proof.map_or(0, |n| n + 1)..];
    let debt = unpaid.iter().any(|e| {
        matches!(
            e,
            Event::RoleStopReply { reply: Owed }
                | Event::StopReply {
                    reply: Owed | Unknown | Lost,
                    ..
                }
        )
    }) || (!role.local
        && (teardown == Some(false)
            || unpaid
                .iter()
                .any(|e| matches!(e, Event::RoleStopReply { reply: Unknown }))));
    let disconnected = history
        .iter()
        .rev()
        .find_map(|event| match event {
            Event::Disconnected => Some(true),
            Event::Reconnected => Some(false),
            _ => None,
        })
        .unwrap_or(false);

    // LIF-036 applies to each retained ID. It adds no state or contact
    // prerequisite to a last stop. For ordinary work use the state table
    // in INST-001, INST-002 and MCH-012, then apply MCH-011.
    let needs_stop = match phase {
        Phase::Ended => false,
        Phase::Lost => matches!(loss, Some(Loss::MachineLost)),
        _ => true,
    };
    let permitted = match request.operation {
        Operation::Stop if request.unregister => true,
        Operation::Stop => needs_stop,
        Operation::Start => phase == Phase::Starting && !debt && teardown.is_none(),
        Operation::Workload => phase == Phase::Running && !debt && teardown.is_none(),
        Operation::Inspect => matches!(phase, Phase::Starting | Phase::Running | Phase::Unknown),
    };
    let outage_blocks = request.unreachable
        && match request.operation {
            Operation::Stop => {
                !request.unregister && !request.declared_lost && loss != Some(Loss::MachineLost)
            }
            _ => true,
        };
    let dispatch = match request.operation {
        _ if !request.current_epoch => Err(LaunchBlock::Epoch),
        _ if !request.current_key || !permitted => Err(LaunchBlock::Reservation),
        Operation::Start if !request.grant => Err(LaunchBlock::Placement),
        _ if outage_blocks || !request.binding => Err(LaunchBlock::Machine),
        _ => Ok(()),
    };
    Answer {
        phase,
        live,
        needs_stop,
        observed,
        provider,
        ran,
        visible: if live && request.unreachable {
            Phase::Unknown
        } else {
            phase
        },
        retirement: retirement(history, end.is_some()),
        end,
        loss,
        debt,
        blocked: live || debt || teardown == Some(false),
        teardown,
        restart,
        disconnected,
        dispatch,
    }
}
