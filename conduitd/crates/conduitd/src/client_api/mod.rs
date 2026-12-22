//! Controller side of the client protocol. The writer is borrowed exclusively
//! while a transition resolves and commits. No borrowed state crosses a prompt.
mod act;
mod audit;
mod dispatch;
mod draws;
pub(crate) mod feed;
#[cfg(feature = "store-checks")]
#[path = "../../tests/fixtures/installation/mod.rs"]
pub mod fixture;
mod http;
mod invitation;
mod join;
mod lifecycle;
mod listener;
mod operation;
mod peer;
#[cfg(any(test, feature = "portable"))]
pub mod portable;
mod private;
mod reads;
mod recovery;
mod request;
pub(crate) mod service;
mod task;
#[cfg(test)]
mod tests;
mod turn;

use crate::{
    Intent, Publisher, Result,
    console::{self, der_signature, device_key},
    pipeline,
    store::Store,
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use chrono::{DateTime, Duration, SecondsFormat, Utc};
use conduit_controller::{
    State, Transition,
    admission::{HostChallenge, HostResponse},
    authority::*,
    feed::Batch,
};
use draws::Draws;
use p256::ecdsa::signature::Verifier;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

pub(crate) use act::Pending;
pub use act::{Confirmation, Execution, Proof};
pub(crate) use invitation::Handoffs;
pub use join::{Comparison, FirstContact, Possession};
pub use lifecycle::{ApprovalAtUse, Change, Management};
pub(crate) use listener::{AgentGate, AgentListener, platform};
pub use listener::{ClientSocket, Session};
pub use operation::Operation;
pub use peer::Peer;
pub(crate) use private::Guarded;
pub(crate) use reads::Pages;
pub use recovery::{Compared, ConsoleDevice, ConsoleSignatures, Display, PrivateCodes};
pub(crate) use request::client_material;
pub use request::{Connection, Principal, Request};
pub(crate) use turn::Turns;

type Time = DateTime<Utc>;

fn timestamp(t: Time) -> String {
    t.to_rfc3339_opts(SecondsFormat::AutoSi, true)
}

fn random() -> Result<String> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).map_err(|_| "IFC-066: cannot obtain fresh randomness")?;
    Ok(B64.encode(bytes))
}

fn fresh(state: &mut State) -> Result<String> {
    Draws::Live.fresh(state)
}

fn digest(bytes: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn canonical<T: Serialize>(value: &T) -> Result<Vec<u8>> {
    serde_json_canonicalizer::to_vec(value)
        .map_err(|_| "IFC-069: cannot encode signing terms".into())
}

fn verify(point: &str, bytes: &[u8], signature: &str) -> Result<()> {
    device_key(point)?
        .verify(bytes, &der_signature(signature)?)
        .map_err(|_| "IFC-071: signature does not match this key and purpose".into())
}

// A Writer can only be constructed inside the daemon with the Store borrowed
// under its writer lock. A non-landed or ambiguous commit publishes no reply.
trait ServiceLock {
    fn held(&self) -> &crate::Writer;
    fn held_mut(&mut self) -> &mut crate::Writer;
    fn release(&mut self);
    fn reacquire(&mut self) -> Result<()>;
}

enum Lock<'a> {
    Borrowed(&'a mut crate::Writer),
    Serving {
        guard: &'a mut dyn ServiceLock,
        executor: &'a dyn crate::Executor,
    },
}

pub struct Writer<'a> {
    locked: Lock<'a>,
    publisher: Publisher<'a>,
    notifications: Vec<Value>,
    asks: Vec<Value>,
}

impl std::ops::Deref for Writer<'_> {
    type Target = crate::Writer;
    fn deref(&self) -> &Self::Target {
        match &self.locked {
            Lock::Borrowed(writer) => writer,
            Lock::Serving { guard, .. } => guard.held(),
        }
    }
}
impl std::ops::DerefMut for Writer<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        match &mut self.locked {
            Lock::Borrowed(writer) => writer,
            Lock::Serving { guard, .. } => guard.held_mut(),
        }
    }
}

impl<'a> Writer<'a> {
    fn new(locked: &'a mut crate::Writer, publisher: Publisher<'a>) -> Self {
        Self {
            locked: Lock::Borrowed(locked),
            publisher,
            notifications: vec![],
            asks: vec![],
        }
    }

    // Release the service worker's guard for a queue wait or a source call.
    // No store reference survives the handoff. Recheck the recording boundary
    // before allowing a new decision under the reacquired guard.
    fn outside<T>(
        &mut self,
        work: impl FnOnce(&'a crate::Shell, &dyn crate::Executor) -> Result<T>,
    ) -> Result<Option<T>> {
        let (Lock::Serving { guard, executor }, Publisher::Shell(shell)) =
            (&mut self.locked, self.publisher)
        else {
            return Ok(None);
        };
        guard.release();
        let result = work(shell, *executor);
        guard.reacquire()?;
        result.map(Some)
    }
}

enum Update {
    Request,
    FeedResults,
}

/// The supervised host role owns the connection. No client request can
/// install a reader or supply its report. Bind an independent local reading
/// to this challenge, then read again under the dispatch lock.
pub trait GuestReader: Send + Sync {
    fn read(&self, challenge: &HostChallenge) -> Option<HostResponse>;
}

#[cfg(feature = "store-checks")]
impl crate::Shell {
    /// The in-process machine role uses the same exclusive writer as the
    /// client listener. This is not a client operation or a decoded Input.
    fn guest_observation<T>(
        &self,
        observe: impl FnOnce(&mut Writer<'_>) -> Result<T>,
    ) -> Result<T> {
        let mut locked = self
            .writer
            .lock()
            .map_err(|_| "ACC-037: writer unavailable")?;
        if !locked.held_records.is_empty() || self.outcome_unknown.is_cancelled() {
            return Err("REC-007: restore recording before serving guest observations".into());
        }
        observe(&mut Writer::new(&mut locked, Publisher::Shell(self)))
    }

    pub fn attach_guest_reader(&self, reader: Arc<dyn GuestReader>) -> Result<()> {
        self.guest_observation(|w| {
            w.attach_guest_reader(reader);
            Ok(())
        })
    }

    pub fn observe_guest(
        &self,
        guest: &str,
        purpose: Option<conduit_controller::admission::Confirmation<'_>>,
        now: Time,
    ) -> Result<Value> {
        self.guest_observation(|w| w.observe_guest(&self.context, guest, purpose, now))
    }

    pub fn report_guest(
        &self,
        ticket: &conduit_controller::machines::Ticket,
        provider: &str,
        facts: &[conduit_controller::machines::Fact],
        now: Time,
    ) -> Result<Value> {
        self.guest_observation(|w| w.report_guest(&self.context, ticket, provider, facts, now))
    }

    pub fn prove_guest(&self, action: &str, now: Time) -> Result<()> {
        self.guest_observation(|w| w.prove_guest(action, now))
    }
}

#[cfg(feature = "store-checks")]
impl Writer<'_> {
    /// Attach the local host channel independently of the pending action.
    fn attach_guest_reader(&mut self, reader: Arc<dyn GuestReader>) {
        self.store.guest_reader = Some(reader);
    }

    fn observe_guest(
        &mut self,
        context: &conduit_controller::Context,
        guest: &str,
        purpose: Option<conduit_controller::admission::Confirmation<'_>>,
        now: Time,
    ) -> Result<Value> {
        use conduit_controller::machines;
        let ev = dispatch::evidence(now)?;
        self.update_with_store(None, |trial, _, _| {
            let s = &trial.state;
            *trial = match purpose {
                Some(p) => machines::request_guest_confirmation(s, guest, &ev, context, p),
                None => machines::request_machine_observation(s, guest, &ev),
            };
            Ok(trial.reply.take())
        })
    }

    fn report_guest(
        &mut self,
        context: &conduit_controller::Context,
        ticket: &conduit_controller::machines::Ticket,
        provider: &str,
        facts: &[conduit_controller::machines::Fact],
        now: Time,
    ) -> Result<Value> {
        self.update_with_store(None, |trial, _, _| {
            let supply =
                conduit_controller::instances::report_id_supply(&trial.state, &ticket.machine);
            let ev = conduit_controller::Evidence {
                time: timestamp(now),
                ids: (0..supply)
                    .map(|_| uuid::Uuid::new_v4().to_string())
                    .collect(),
                revisions: vec![],
                suffixes: vec![],
                state_bytes: None,
            };
            *trial = conduit_controller::machines::machine_report(
                &trial.state,
                ticket,
                provider,
                facts,
                &ev,
                context,
            );
            Ok(trial.reply.take())
        })
    }

    /// DL5. A report can ask for confirmation, but cannot answer this
    /// challenge. Obtain a separate reading on the admitted host.
    fn prove_guest(&mut self, action: &str, now: Time) -> Result<()> {
        use conduit_controller::admission;
        let reader = self
            .store
            .guest_reader
            .clone()
            .ok_or("MCH-026: no host channel")?;
        let ev = dispatch::evidence(now)?;
        self.update(|state| {
            let (next, challenge) =
                admission::challenge(state, action, &ev).map_err(|r| r.message)?;
            let live = reader
                .read(&challenge)
                .ok_or("MCH-026: missing local reading")?;
            *state = live
                .answer(&next, &challenge, &ev.time)
                .map_err(|r| r.message)?;
            Ok(())
        })
    }
}

impl Writer<'_> {
    fn update<T>(&mut self, change: impl FnOnce(&mut State) -> Result<T>) -> Result<T> {
        self.update_with_times(|state, _| change(state))
    }

    fn update_with_feed<T>(
        &mut self,
        change: impl FnOnce(&mut State, &mut Batch) -> Result<T>,
    ) -> Result<T> {
        self.update_with_store(None, |t, _, _| change(&mut t.state, &mut t.feed))
    }

    fn update_with_times<T>(
        &mut self,
        change: impl FnOnce(&mut State, &mut BTreeMap<String, String>) -> Result<T>,
    ) -> Result<T> {
        self.update_with_store(None, |t, times, _| change(&mut t.state, times))
    }

    fn update_with_store<T>(
        &mut self,
        receiver: Option<&mut Vec<Intent>>,
        change: impl FnOnce(&mut Transition, &mut BTreeMap<String, String>, &Store) -> Result<T>,
    ) -> Result<T> {
        self.commit_update(Update::Request, receiver, change)
    }

    fn commit_update<T>(
        &mut self,
        update: Update,
        receiver: Option<&mut Vec<Intent>>,
        change: impl FnOnce(&mut Transition, &mut BTreeMap<String, String>, &Store) -> Result<T>,
    ) -> Result<T> {
        let began = std::time::Instant::now();
        let mut memory = self.store.take()?;
        let founding = matches!(memory.state.trust, Trust::Founding { .. });
        let mut trial = Transition::empty(Arc::unwrap_or_clone(std::mem::take(&mut memory.state)));
        let state = &trial.state;
        let before = State {
            objects: state.objects.clone(),
            ..Default::default()
        };
        let previous_asks = state
            .guard_asks
            .values()
            .map(|ask| ask.invocation.clone())
            .collect();
        let start = state.trust.active().map_or(0, |a| a.notices.len());
        let result = change(&mut trial, &mut memory.output_times, &self.store)?;
        if receiver.is_none() && !trial.external_intents.is_empty() {
            return Err("IFC-064: this request needs a running implementation".into());
        }
        let state = &mut trial.state;
        audit::notices(state, &mut trial.feed, start)?;
        validate_structure(state)?;
        let write = std::time::Instant::now();
        #[cfg(test)]
        if let Publisher::Shell(shell) = self.publisher
            && !trial.external_intents.is_empty()
            && shell.trip("client-readback")
        {
            self.store
                .fault
                .replace(Some(crate::store::WriteFault::DirectorySync));
        }
        let written = self.store.commit_state(&mut trial, &memory.output_times);
        let state = &trial.state;
        // A rename followed by a failed directory sync is visible on
        // readback. Settle its charge without releasing any dispatch.
        if let Err(error) = &written
            && !error.may_have_landed()
        {
            return Err(error.message.clone());
        }
        if founding
            && state.started
            && let Ok(written) = &written
        {
            // Only the signed completion publishes first-start. Staging the
            // comparison and acknowledging delivery are separate transitions.
            let line = json!({"input":"first-start","at":timestamp(Utc::now()),
                "openMicros":self.store.open_micros,"stateBytes":written.state_bytes,"writtenBytes":written.written_bytes,
                "writes":u64::from(written.written_bytes>0),"invocations":state.invocations.len(),
                "stepMicros":crate::micros(write.duration_since(began)),"writeMicros":crate::micros(write.elapsed()),
                "commitMicros":crate::micros(began.elapsed())});
            if let Err(e) = crate::store::append_commit_measures(
                &self.store.directory,
                format!("{line}\n").as_bytes(),
            ) {
                eprintln!("conduit: could not append first-start measures: {e}");
            }
        }
        let publisher = self.publisher;
        let ((notifications, asks), intents) =
            publisher.commit(self, trial, false, |writer, t| {
                written.map_err(|e| e.message)?;
                // Match shell cleanup only after durable removal (LIF-035).
                if t.state.started {
                    writer.store.clean_state_directories(&t.state)?;
                }
                #[cfg(test)]
                if let Publisher::Shell(shell) = publisher
                    && !t.external_intents.is_empty()
                {
                    shell.checkpoint("client-publication")?;
                }
                let notices = match publisher {
                    // A follow only appends read results. It cannot start a
                    // guard ask or change any consumer's tool list (IFC-038).
                    // Keep the same durable write, reservations and publication.
                    Publisher::Shell(_) if matches!(update, Update::FeedResults) => {
                        (vec![], vec![])
                    }
                    Publisher::Shell(shell) => {
                        pipeline::notices(&before, &previous_asks, &t.state, &shell.context)?
                    }
                    #[cfg(test)]
                    Publisher::Offline => (vec![], vec![]),
                };
                writer.publish(&t.request_replies);
                memory.state = Arc::new(std::mem::take(&mut t.state));
                writer.store.remember(memory);
                Ok(notices)
            })?;
        self.notifications.extend(notifications);
        self.asks.extend(asks);
        if let Some(queue) = receiver {
            queue.extend(intents);
        }
        Ok(result)
    }
}

/// Reject a partial or internally inconsistent identity document on reopen,
/// before starting recovery. The legacy shell accepts only Empty until cutover.
pub(crate) fn validate(state: &State) -> Result<()> {
    validate_structure(state)?;
    match &state.trust {
        Trust::Founding { ceremony, .. } => join::check_devices(ceremony)?,
        Trust::Active(a) => {
            let missing = "ACC-037: missing enrollment evidence";
            if let Some(c) = &a.recovery {
                join::check_devices(c)?;
            }
            for (id, client) in &a.clients {
                join::Binding {
                    controller: &a.controller,
                    subject: &client.interface,
                    client: Some(id),
                    program: Some(&client.program),
                    point: &client.public_key,
                    class: Class::Software,
                }
                .check(a.evidence.get(&client.evidence).ok_or(missing)?)?;
            }
            for key in a.keys.values() {
                join::Binding {
                    controller: &a.controller,
                    subject: &key.interface,
                    client: None,
                    program: None,
                    point: &key.public_key,
                    class: key.class,
                }
                .check(a.evidence.get(&key.evidence).ok_or(missing)?)?;
            }
        }
        Trust::Empty => {}
    }
    Ok(())
}

fn validate_structure(state: &State) -> Result<()> {
    let corrupt =
        "ACC-037: incomplete or inconsistent client authority. Restore a consistent store.";
    let a = match &state.trust {
        Trust::Empty => return Ok(()),
        Trust::Founding {
            first_start,
            ceremony,
        } => {
            if state.started
                || !state.objects.is_empty()
                || first_start["kind"] != "first-start"
                || ceremony.admission.is_none()
                || ceremony.enrollment.class != Class::HardwareClaimed
            {
                return Err(corrupt.into());
            }
            return Ok(());
        }
        Trust::Active(a) => a,
    };
    if !state.started
        || a.controller.is_empty()
        || state
            .core_status()
            .is_none_or(|s| s["trustDomain"] != a.controller)
        || !a
            .clients
            .values()
            .any(|c| c.interface == a.root && !c.removed)
        || a.clients.values().any(|c| c.generation > a.fence)
        || a.keys.values().any(|k| instant(&k.enrolled_at).is_err())
        || !live_interface(state, &a.root)
        || !state
            .objects
            .iter()
            .any(|o| o["id"] == a.root && o["name"] == "root")
        || a.codes.generation.is_empty()
        || !state.allocated_ids.contains(&a.codes.generation)
        || !a
            .keys
            .values()
            .any(|k| k.interface == a.root && k.revoked.is_none())
        || a.recovery
            .as_ref()
            .is_some_and(|r| r.controller != a.controller || r.root != a.root)
    {
        return Err(corrupt.into());
    }
    let mut points = BTreeSet::new();
    let mut names = BTreeSet::new();
    let mut ids = BTreeSet::new();
    for (id, point, approval, interface, name, is_key, held) in a
        .clients
        .iter()
        .map(|(id, c)| {
            (
                id,
                &c.public_key,
                &c.admission,
                &c.interface,
                &c.name,
                false,
                !c.removed,
            )
        })
        .chain(a.keys.iter().map(|(id, k)| {
            (
                id,
                &k.public_key,
                &k.enrollment,
                &k.interface,
                &k.name,
                true,
                k.revoked.is_none(),
            )
        }))
    {
        if !state.allocated_ids.contains(id)
            || !ids.insert(id)
            || !points.insert(point)
            || device_key(point).is_err()
            || !a.approvals.contains_key(approval)
            || (held && !names.insert((interface, name, is_key)))
        {
            return Err(corrupt.into());
        }
    }
    for (id, approval) in &a.approvals {
        if !state.allocated_ids.contains(id)
            || !a.keys.contains_key(&approval.signer)
            || instant(&approval.signed_at).is_err()
            || approval.revision.is_empty()
        {
            return Err(corrupt.into());
        }
    }
    Ok(())
}
