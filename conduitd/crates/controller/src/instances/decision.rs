//! Ordered facts for one immutable Instance key. Only this module derives the
//! snapshot. The store checks its materialized copy by replay on every open.
use super::{Cause, End, LaunchBlock, Loss, Observation, Phase};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Operation {
    Start,
    Inspect,
    Stop,
    Workload,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum StopReply {
    Succeeded,
    Failed,
    Unknown,
    Owed,
    Lost,
    Unavailable,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "event",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub(crate) enum Event {
    Start {
        automatic: bool,
        retired: bool,
    },
    Claim {
        operation: Operation,
    },
    Receipt {
        operation: Operation,
        outcome: String,
    },
    Observed {
        observation: Observation,
        at: String,
    },
    StopReserved,
    StopReply {
        reply: StopReply,
        at: String,
    },
    // Independent cleanup supplies whole-unit evidence. Only a retirement
    // reply settles a retirement and only the role knows why its lease ended.
    RoleStopReply {
        reply: StopReply,
    },
    Disconnected,
    Reconnected,
    Boot {
        at: String,
    },
    Consumed,
    RestartSucceeded,
    Teardown {
        absent: bool,
    },
    Retired,
    Reconciled,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Settlement {
    Succeeded,
    Failed,
    Unknown,
    Unavailable,
}

impl Settlement {
    pub(crate) fn outcome(self) -> &'static str {
        match self {
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Unknown => "unknown",
            Self::Unavailable => "unavailable",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Supervisor {
    pub local: bool,
    pub built_in: bool,
    pub resource: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Snapshot {
    pub phase: Phase,
    pub ran: bool,
    pub end: Option<End>,
    pub loss: Option<Loss>,
    pub owed: bool,
    pub teardown: Option<bool>,
    pub retirement: Option<Settlement>,
    pub restart: bool,
    pub disconnected: bool,
    pub observed_at: Option<String>,
    pub provider_id: Option<String>,
}

impl Snapshot {
    pub fn live(&self) -> bool {
        !matches!(self.phase, Phase::Ended | Phase::Lost)
    }

    pub fn blocks_start(&self) -> bool {
        self.live() || self.owed || self.teardown == Some(false)
    }

    pub fn visible(&self, unreachable: bool) -> Phase {
        if self.live() && unreachable {
            Phase::Unknown
        } else {
            self.phase
        }
    }

    pub fn needs_stop(&self) -> bool {
        self.live() || self.loss == Some(Loss::MachineLost)
    }

    pub fn native_stop_ended(&self) -> bool {
        // A terminal row alone cannot settle an earlier uncertain stop.
        (self.phase == Phase::Ended || self.loss == Some(Loss::ProgramGone))
            && !self.owed
            && self.teardown != Some(false)
    }

    fn absence(&mut self) {
        self.owed = false;
        if self.teardown.is_some() {
            self.teardown = Some(true);
        }
    }

    fn finish(&mut self, end: End, at: &str) {
        if self.live() {
            self.phase = Phase::Ended;
            self.observed_at = Some(at.into());
            self.end = Some(end);
        }
    }

    // First correlate the epoch and reservation. For a current request,
    // OPS-023 puts refusal of the original grant ahead of unavailability.
    pub fn dispatch(&self, intent: Intent) -> Result<(), LaunchBlock> {
        use Operation::*;
        if !intent.current_epoch {
            return Err(LaunchBlock::Epoch);
        }
        if !intent.current_key
            || !match intent.operation {
                Start => self.phase == Phase::Starting && self.teardown.is_none() && !self.owed,
                Inspect => self.live() && self.phase != Phase::Stopping,
                Stop => intent.unregister || self.needs_stop(),
                Workload => self.phase == Phase::Running && !self.owed && self.teardown.is_none(),
            }
        {
            return Err(LaunchBlock::Reservation);
        }
        if intent.operation == Start && !intent.grant {
            return Err(LaunchBlock::Placement);
        }
        if !intent.binding {
            return Err(LaunchBlock::Machine);
        }
        if intent.unreachable
            && !(intent.operation == Stop
                && (intent.unregister
                    || intent.declared_lost
                    || self.loss == Some(Loss::MachineLost)))
        {
            return Err(LaunchBlock::Machine);
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Intent {
    pub operation: Operation,
    pub current_epoch: bool,
    pub current_key: bool,
    pub binding: bool,
    pub unreachable: bool,
    pub unregister: bool,
    pub declared_lost: bool,
    pub grant: bool,
}

// Machine connectivity is a mask on the last observation. It cannot end an
// Instance or change the timestamp of the last report. Boot is terminal but
// says nothing about provider receipt or physical cleanup.
pub(super) fn decide(events: &[Event], supervisor: Supervisor) -> Snapshot {
    let mut s = Snapshot {
        phase: Phase::Starting,
        ran: false,
        end: None,
        loss: None,
        owed: false,
        teardown: None,
        retirement: None,
        restart: false,
        disconnected: false,
        observed_at: None,
        provider_id: None,
    };
    let mut retired = false;
    let mut automatic = false;
    let mut stopping = false;
    for event in events {
        match event {
            Event::Start {
                automatic: auto,
                retired: already,
            } => {
                automatic = *auto;
                retired = *already;
            }
            Event::Disconnected => s.disconnected = true,
            Event::Reconnected => s.disconnected = false,
            Event::Claim { .. } => {}
            Event::RestartSucceeded => automatic = false,
            Event::Receipt { .. } => {}
            Event::Retired => {
                retired = true;
                s.restart = false;
            }
            Event::Reconciled => s.retirement = Some(Settlement::Succeeded),
            Event::Consumed => s.restart = false,
            Event::Boot { at } => {
                // INST-007: a crash can separate boot from its one start attempt.
                // Only the boot that ends the Instance can grant that attempt.
                if supervisor.built_in && s.live() {
                    s.restart = supervisor.resource && !retired && !automatic;
                    s.finish(End::new(Cause::ControllerRestarted), at);
                }
            }
            Event::Teardown { absent } => {
                if *absent {
                    s.absence();
                    s.teardown = Some(true);
                } else if s.teardown != Some(true) && s.live() {
                    s.teardown = Some(false);
                    s.owed |= !supervisor.local;
                }
                if s.live() && s.teardown == Some(*absent) {
                    s.phase = Phase::Unknown;
                }
            }
            Event::RoleStopReply { reply } => match reply {
                StopReply::Succeeded => {
                    s.absence();
                    s.teardown = Some(true);
                    if s.live() {
                        s.phase = Phase::Unknown;
                    }
                }
                StopReply::Owed => s.owed = true,
                StopReply::Unknown if !supervisor.local => s.owed = true,
                _ => {}
            },
            Event::StopReserved => {
                stopping = true;
                s.retirement = None;
                if s.live() {
                    s.phase = Phase::Stopping;
                }
            }
            Event::StopReply { reply, at } => {
                stopping = true;
                s.retirement = Some(match reply {
                    StopReply::Succeeded => {
                        s.absence();
                        s.finish(End::new(Cause::Retired), at);
                        Settlement::Succeeded
                    }
                    StopReply::Owed => {
                        s.owed = true;
                        if s.live() {
                            s.phase = Phase::Stopping;
                        }
                        Settlement::Unknown
                    }
                    StopReply::Failed => Settlement::Failed,
                    StopReply::Unknown | StopReply::Lost | StopReply::Unavailable => {
                        if s.live() {
                            s.phase = Phase::Unknown;
                        }
                        if *reply != StopReply::Unavailable {
                            // INST-005: absence of a reply cannot establish non-delivery.
                            s.owed = true;
                        }
                        if *reply == StopReply::Unavailable {
                            Settlement::Unavailable
                        } else {
                            Settlement::Unknown
                        }
                    }
                });
            }
            Event::Observed { observation, at } => {
                // Late evidence can settle a stop without revising the first end.
                match observation {
                    Observation::Ended { end } if end.valid(s.ran) => {
                        // INST-005, INST-010. Only a confirmed stop covers the
                        // whole unit. The program can exit ahead of its children.
                        if matches!(end.end_cause, Cause::Retired | Cause::Stopped) {
                            s.absence();
                        }
                        s.finish(end.clone(), at);
                    }
                    Observation::Gone { evidence } if s.live() => {
                        s.phase = Phase::Lost;
                        s.loss = Some(*evidence);
                        s.observed_at = Some(at.clone());
                    }
                    Observation::Unknown if s.live() => s.phase = Phase::Unknown,
                    Observation::Starting if s.live() && !s.ran && s.phase != Phase::Stopping => {
                        s.phase = Phase::Starting;
                        s.observed_at = Some(at.clone());
                    }
                    Observation::Running { provider_id }
                        if s.live() && s.phase != Phase::Stopping =>
                    {
                        s.ran = true;
                        s.phase = Phase::Running;
                        s.observed_at = Some(at.clone());
                        if let Some(id) = provider_id
                            && s.provider_id.is_none()
                            && valid_id(id)
                        {
                            s.provider_id = Some(id.clone());
                        }
                    }
                    _ => {}
                }
            }
        }
        if stopping && s.end.is_some() {
            s.retirement = Some(Settlement::Succeeded);
        }
    }
    s
}

pub(super) fn valid_id(id: &str) -> bool {
    !id.is_empty() && !id.chars().any(char::is_control)
}
