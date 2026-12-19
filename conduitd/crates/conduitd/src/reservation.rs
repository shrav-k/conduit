//! One decision per attempt. The writer serializes durable decisions, while
//! a move-only permit tracks the delivery path outside the writer lock.
use super::{Attempt, Delivery, Result, Shell, Transition, Writer, dispatch_key};
use conduit_controller::instances::{Key, LaunchBlock};
use std::collections::BTreeMap;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Ask,
    AwaitingReport,
    Discovery,
    Worker,
    Handed,
}

#[derive(Clone, Copy)]
pub(super) enum Unsent {
    Publication,
    Delivery,
    Abandoned,
}

impl Unsent {
    fn message(self) -> &'static str {
        match self {
            Self::Publication => "Publication failed before executor handoff.",
            Self::Delivery => "Delivery ended before executor handoff.",
            Self::Abandoned => "The machine role stopped before the writer claimed the call.",
        }
    }
}

// A shell-local count survives forget() and panics caught on other threads.
// The map and its entries are private. No caller can invent a recorded result.
#[derive(Default)]
pub(super) struct Reservations {
    live: BTreeMap<Attempt, Reservation>,
    outstanding: Arc<AtomicUsize>,
}

#[must_use = "settle the charge and selection together"]
struct Reservation {
    attempt: Attempt,
    phase: Phase,
    permit: Arc<AtomicBool>,
    in_runner: bool,
    outstanding: Arc<AtomicUsize>,
    settled: bool,
}

#[must_use = "deliver the attempt or settle it before discarding its key"]
pub(super) struct Permit {
    key: Attempt,
    active: Arc<AtomicBool>,
    runner: Option<std::sync::Weak<Shell>>,
    outstanding: Arc<AtomicUsize>,
}

impl Permit {
    pub(super) fn key(&self) -> &Attempt {
        &self.key
    }

    pub(super) fn active(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }
}

fn check(count: usize) {
    if cfg!(any(test, debug_assertions, feature = "store-checks"))
        && count != 0
        && !std::thread::panicking()
    {
        panic!("CON-041: {count} dispatch reservations dropped without settlement");
    }
}

impl Drop for Permit {
    fn drop(&mut self) {
        // A pending task holds the shell weakly. If teardown won, the
        // writer owns the fenced, still-unsent decision.
        if self.active() && self.runner.as_ref().is_none_or(|s| s.strong_count() != 0) {
            // Keep the failure visible to the writer even if a task catches it.
            self.outstanding.fetch_add(1, Ordering::Relaxed);
            check(1);
        }
    }
}

impl Reservation {
    fn new(attempt: Attempt, phase: Phase, outstanding: &Arc<AtomicUsize>) -> Self {
        outstanding.fetch_add(1, Ordering::Relaxed);
        Self {
            attempt,
            phase,
            permit: Arc::default(),
            in_runner: false,
            outstanding: outstanding.clone(),
            settled: false,
        }
    }

    fn await_report(&mut self) {
        self.phase = Phase::AwaitingReport;
        self.permit.store(false, Ordering::Release);
        self.in_runner = false;
    }

    fn finish(mut self) {
        self.permit.store(false, Ordering::Release);
        self.settled = true;
        self.outstanding.fetch_sub(1, Ordering::Relaxed);
    }

    fn confirm_sent(self, shell: &Shell, writer: &mut Writer) -> Result<()> {
        if matches!(self.phase, Phase::Worker | Phase::Handed) {
            let result = shell.persist_delivery(writer, &self.attempt, Delivery::Confirmed);
            if result.is_err() {
                // A synchronous callback has already run. The Runner still
                // owns its wire lock and denies the write on this error.
                self.interrupt(shell, writer, Unsent::Abandoned)?;
                return result;
            }
        }
        self.finish();
        Ok(())
    }

    fn interrupt(self, shell: &Shell, writer: &mut Writer, cause: Unsent) -> Result<()> {
        if self.phase == Phase::AwaitingReport {
            // This ask reached the adapter. Shutdown cannot infer no send.
            // Recovery ends any durable outstanding ask under IMP-007.
            self.finish();
            return Ok(());
        }
        if shell.outcome_unknown.is_cancelled() {
            // D-04 leaves the authoritative image to recovery.
            self.finish();
            return Ok(());
        }
        if self.phase == Phase::Handed {
            let result = shell.persist_delivery(writer, &self.attempt, Delivery::Uncertain);
            self.finish();
            result
        } else {
            self.settle_unsent(shell, writer, cause)
        }
    }

    fn settle_unsent(self, shell: &Shell, writer: &mut Writer, cause: Unsent) -> Result<()> {
        let result =
            shell.persist_delivery(writer, &self.attempt, Delivery::Unsent(cause.message()));
        self.finish();
        result
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        if !self.settled {
            check(1);
        }
    }
}

impl Drop for Reservations {
    fn drop(&mut self) {
        check(self.outstanding.load(Ordering::Acquire));
    }
}

impl Reservations {
    #[cfg(test)]
    pub(super) fn is_empty(&self) -> bool {
        self.live.is_empty()
    }

    #[cfg(test)]
    pub(super) fn issued(&self, key: &Attempt) -> bool {
        self.live
            .get(key)
            .is_some_and(|r| r.permit.load(Ordering::Acquire))
    }

    pub(super) fn contains_key(&self, key: &Attempt) -> bool {
        self.live.contains_key(key)
    }

    pub(super) fn issue(&self, key: Attempt) -> Option<Permit> {
        let owner = self.live.get(&key)?;
        assert!(
            !owner.permit.swap(true, Ordering::AcqRel),
            "duplicate dispatch permit"
        );
        Some(Permit {
            key,
            active: owner.permit.clone(),
            runner: None,
            outstanding: self.outstanding.clone(),
        })
    }

    // Scripted store fixtures supply the next completion themselves. Return
    // the transport permit to its owner without claiming a send. The owner
    // remains live until that completion or the normal teardown settlement.
    #[cfg(test)]
    pub(super) fn await_scripted_completion(&self, permit: Permit) {
        let owner = &self.live[permit.key()];
        assert!(Arc::ptr_eq(&owner.permit, &permit.active));
        assert!(owner.permit.swap(false, Ordering::AcqRel));
    }

    // An adapter can defer discovery. The selection remains with the
    // writer until its completion, cancellation or orderly shutdown.
    pub(super) fn deferred_discovery(&self, permit: Permit) {
        if let Some(owner) = self.live.get(permit.key())
            && owner.phase == Phase::Discovery
            && Arc::ptr_eq(&owner.permit, &permit.active)
        {
            owner.permit.store(false, Ordering::Release);
        }
    }

    pub(super) fn bind_runner(
        &mut self,
        shell: &Arc<Shell>,
        key: &Attempt,
        permit: Option<&mut Permit>,
    ) -> Result<()> {
        let owner = self.live.get_mut(key).unwrap();
        let permit = permit
            .filter(|p| p.key() == key && p.active() && Arc::ptr_eq(&owner.permit, &p.active))
            .ok_or("CON-041: the machine writer needs the live dispatch permit")?;
        owner.in_runner = true;
        permit.runner = Some(Arc::downgrade(shell));
        Ok(())
    }

    pub(super) fn audit(&self) {
        check(
            self.live
                .values()
                .filter(|o| !o.in_runner && o.permit.load(Ordering::Acquire))
                .count(),
        );
    }
}

impl Writer {
    // A failed trial never owns a charge. After readback the correction,
    // including its waiters, has already been decided by RecordFault.
    pub(super) fn reserve(&mut self, t: &Transition) -> Vec<Attempt> {
        let mut keys = Vec::new();
        for intent in &t.external_intents {
            let Some(key) = dispatch_key(intent) else {
                continue;
            };
            let Some(v) = t
                .state
                .invocations
                .iter()
                .find(|v| v["id"] == key.0 && v["attempt"] == key.1)
            else {
                continue;
            };
            let phase = if conduit_controller::requests::dispatch_reserved(v) {
                Phase::Worker
            } else if v.get("assignmentRevision").is_some() || v.get("guard_selection").is_some() {
                Phase::Discovery
            } else if t
                .state
                .guard_asks
                .values()
                .any(|ask| ask.invocation == key.0)
            {
                if intent["call"]["method"] == "server/discover" {
                    Phase::Discovery
                } else {
                    Phase::Ask
                }
            } else {
                continue;
            };
            let ledger = &mut self.reservations;
            let owner = ledger
                .live
                .entry(key.clone())
                .or_insert_with(|| Reservation::new(key.clone(), phase, &ledger.outstanding));
            // A discovery completion transfers the same claim to the worker.
            // Retire only the old permit, even though the key is unchanged.
            if owner.phase != phase {
                assert!(
                    owner.phase == Phase::Discovery && matches!(phase, Phase::Worker | Phase::Ask)
                );
                owner.permit.store(false, Ordering::Release);
                owner.permit = Arc::default();
                owner.in_runner = false;
                owner.phase = phase;
            }
            keys.push(key);
        }
        // Only a committed transition can discharge a reservation in place.
        // It already contains the reversal or the terminal outcome.
        let ended = self.reservations.live.extract_if(.., |(id, n), _| {
            !t.state
                .invocations
                .iter()
                .any(|v| v["id"] == *id && v["attempt"] == *n && v["state"] == "in-progress")
        });
        for (_, owner) in ended {
            owner.finish();
        }
        keys
    }
}

impl Shell {
    // The linearization point for an ordinary synchronous adapter. No
    // writer lock is held over a callback, which may re-enter the shell.
    pub(super) fn handoff(&self, permit: &Permit) -> Result<bool> {
        let mut writer = self.writer.lock().map_err(|_| "writer lock poisoned")?;
        let key = permit.key();
        if !permit.active() {
            return Ok(false);
        }
        if writer.reservations.live[key].phase == Phase::Worker {
            self.persist_delivery(&mut writer, key, Delivery::Handed)?;
            writer.reservations.live.get_mut(key).unwrap().phase = Phase::Handed;
        }
        Ok(true)
    }

    pub(super) fn settle_batch(
        &self,
        writer: &mut Writer,
        keys: impl IntoIterator<Item = Attempt>,
        cause: Unsent,
    ) -> Result<()> {
        let mut result = Ok(());
        for key in keys {
            if let Some(owner) = writer.reservations.live.remove(&key) {
                let settled = owner.interrupt(self, writer, cause);
                result = result.and(settled);
            }
        }
        result
    }

    pub(super) fn settle_pending(&self, writer: &mut Writer) -> Result<()> {
        let keys: Vec<_> = writer.reservations.live.keys().cloned().collect();
        self.settle_batch(writer, keys, Unsent::Abandoned)
    }

    // Called under the transport writer. Stop, deadline, K's decision
    // and the dispatch commit all compete for this same shell writer.
    pub(super) fn claim_workload(
        &self,
        key: &Attempt,
        instance: &Key,
        reserved: bool,
        route_current: impl Fn() -> bool,
    ) -> Result<Option<LaunchBlock>> {
        let mut writer = self.writer.lock().map_err(|_| "writer lock poisoned")?;
        let owner = writer.reservations.live.get(key);
        if reserved != owner.is_some()
            || owner.is_some_and(|o| !o.in_runner || !matches!(o.phase, Phase::Worker | Phase::Ask))
        {
            return Ok(Some(LaunchBlock::Reservation));
        }
        if !route_current() {
            return Ok(Some(LaunchBlock::Machine));
        }
        if let Some(block) =
            self.commit_delivery(&mut writer, key, Delivery::Confirmed, Some(instance))?
        {
            return Ok(Some(block));
        }
        if let Some(owner) = writer.reservations.live.get_mut(key) {
            if owner.phase == Phase::Ask {
                owner.await_report();
            } else {
                writer.reservations.live.remove(key).unwrap().finish();
            }
        }
        Ok(None)
    }

    pub(super) fn confirm_sent(&self, key: &Attempt) -> Result<bool> {
        let mut writer = self.writer.lock().map_err(|_| "writer lock poisoned")?;
        if let Some(owner) = writer.reservations.live.get_mut(key) {
            match owner.phase {
                Phase::AwaitingReport => return Ok(false),
                Phase::Ask => {
                    // The report and DL21 deadline compete for the same
                    // reservation. Retire the delivery permit now, then let
                    // the first terminal transition settle the ask.
                    owner.await_report();
                    return Ok(true);
                }
                _ => (),
            }
        }
        if let Some(owner) = writer.reservations.live.remove(key) {
            owner.confirm_sent(self, &mut writer)?;
            return Ok(true);
        }
        Ok(false)
    }

    pub(super) fn abandon(&self, key: &Attempt) -> Result<()> {
        let mut writer = self.writer.lock().map_err(|_| "writer lock poisoned")?;
        self.settle_batch(&mut writer, [key.clone()], Unsent::Abandoned)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn owner(ledger: &Reservations) -> Reservation {
        Reservation::new(("fixture".into(), 1), Phase::Discovery, &ledger.outstanding)
    }

    #[test]
    #[should_panic(expected = "dispatch reservations dropped without settlement")]
    fn unsettled_drop_is_a_test_failure() {
        let ledger = Reservations::default();
        drop(owner(&ledger));
    }

    #[test]
    #[should_panic(expected = "dispatch reservations dropped without settlement")]
    fn caught_holder_struct_drop() {
        struct Holder(#[allow(dead_code)] Reservation);
        let ledger = Reservations::default();
        drop(Holder(owner(&ledger)));
    }

    #[test]
    #[should_panic(expected = "dispatch reservations dropped without settlement")]
    fn caught_discarded_map_removal() {
        let mut ledger = Reservations::default();
        let key = ("fixture".to_owned(), 1);
        ledger.live.insert(key.clone(), owner(&ledger));
        ledger.live.remove(&key);
    }

    #[test]
    #[should_panic(expected = "dispatch reservations dropped without settlement")]
    fn caught_let_underscore() {
        let ledger = Reservations::default();
        let _ = owner(&ledger);
    }

    #[test]
    #[should_panic(expected = "duplicate dispatch permit")]
    fn duplicate_permit_is_detected() {
        let mut ledger = Reservations::default();
        let key = ("fixture".to_owned(), 1);
        ledger.live.insert(key.clone(), owner(&ledger));
        let _first = ledger.issue(key.clone()).unwrap();
        let _second = ledger.issue(key).unwrap();
    }

    #[test]
    #[should_panic(expected = "dispatch reservations dropped without settlement")]
    fn forgotten_owner_is_detected() {
        let ledger = Reservations::default();
        std::mem::forget(owner(&ledger));
        drop(ledger);
    }

    #[test]
    #[should_panic(expected = "dispatch reservations dropped without settlement")]
    fn swallowed_thread_panic_still_fails_on_the_writer() {
        let ledger = Reservations::default();
        let owner = owner(&ledger);
        assert!(std::thread::spawn(move || drop(owner)).join().is_err());
        drop(ledger);
    }
}
