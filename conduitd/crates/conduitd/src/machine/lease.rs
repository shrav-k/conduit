//! MCH-031, MCH-033. One lease, two independent bounds. Work requires
//! separate authorization even while both bounds hold.
use crate::{Result, Shell};
use std::{
    sync::{Arc, Weak},
    time::{Duration, SystemTime},
};

#[derive(Clone, Copy, Debug)]
pub(crate) struct Now {
    pub wall: Duration,
    pub elapsed: Duration,
}

impl Now {
    fn read() -> Option<Self> {
        // Darwin clock_gettime(3): MONOTONIC includes sleep, UPTIME_RAW does
        // not. Linux clock_gettime(2): use BOOTTIME to include suspension.
        #[cfg(target_os = "macos")]
        let clock = libc::CLOCK_MONOTONIC;
        #[cfg(target_os = "linux")]
        let clock = libc::CLOCK_BOOTTIME;
        let mut ts = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: ts is writable for the duration of the call.
        if unsafe { libc::clock_gettime(clock, &mut ts) } != 0 {
            return None;
        }
        let elapsed = Duration::new(ts.tv_sec.try_into().ok()?, ts.tv_nsec.try_into().ok()?);
        Some(Self {
            wall: SystemTime::UNIX_EPOCH.elapsed().ok()?,
            elapsed,
        })
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Lease {
    pub epoch: u64,
    pub issued: Now,
    pub length: Duration,
    pub valid_until: Duration,
    pub deadline: Duration,
}

impl Lease {
    fn issue(epoch: u64, issued: Now, length: Duration) -> Option<Self> {
        Some(Self {
            epoch,
            issued,
            length,
            valid_until: issued.wall.checked_add(length)?,
            deadline: issued.elapsed.checked_add(length)?,
        })
    }

    pub fn renew_after(self) -> Duration {
        self.length / 3
    }

    pub fn valid(&self, now: Now) -> bool {
        now.wall < self.valid_until
            && now.elapsed < self.deadline
            && now.elapsed >= self.issued.elapsed
    }

    pub fn message(self) -> String {
        format!(
            "The lease ended with a scheduled wall deadline of Unix second {} and last renewal at Unix second {}, and a new setup is needed.",
            self.valid_until.as_secs(),
            self.issued.wall.as_secs()
        )
    }
}

impl Shell {
    fn issue_lease(&self, now: Now) -> Option<Lease> {
        let state = self.state().ok()?;
        if state.stop.is_some() || self.outcome_unknown.is_cancelled() {
            return None;
        }
        let computer = super::Computer::stored(&state, &self.context).ok()?;
        Lease::issue(self.epoch().ok()?, now, computer.lease)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Live,
    Ending,
    Ended,
}

#[cfg(any(test, feature = "store-checks"))]
const TEST_RENEWAL_WAIT: Duration = Duration::from_millis(250);

pub(crate) struct Role {
    lease: Lease,
    renewal_wait: Duration,
    late: Option<std::sync::mpsc::Receiver<Option<Lease>>>,
    phase: Phase,
    generation: u64,
    clock: Arc<dyn Fn() -> Option<Now> + Send + Sync>,
    issue: Arc<dyn Fn(Now) -> Option<Lease> + Send + Sync>,
}

pub(crate) enum Check {
    Live(u64),
    Lapse(Lease, &'static str),
    Blocked,
}

impl Role {
    pub fn attach(shell: Weak<Shell>, fence: &mut super::Fence) -> Result<Self> {
        let issue = Arc::new(move |now| shell.upgrade()?.issue_lease(now));
        let lease = Now::read().and_then(&*issue).ok_or(
            "Controller could not issue the first lease (MCH-031). Check its state and clocks.",
        )?;
        Self::first(lease, || fence.accept(lease.epoch), Now::read)?;
        Ok(Self {
            lease,
            // A live writer can be syncing a commit or removing retired state on wake.
            renewal_wait: Duration::from_secs(10),
            phase: Phase::Live,
            late: None,
            generation: 1,
            clock: Arc::new(Now::read),
            issue,
        })
    }

    fn first(
        offer: Lease,
        secure: impl FnOnce() -> Result<()>,
        clock: impl FnOnce() -> Option<Now>,
    ) -> Result<()> {
        secure()?;
        if !clock().is_some_and(|after| offer.valid(after)) {
            return Err("First lease expired while securing epoch evidence (MCH-031). Check the clocks and retry.".into());
        }
        Ok(())
    }

    // Callers must check again before use. A copy exposes both deadlines
    // without conferring authority to extend them.
    pub fn current(&self) -> Lease {
        self.lease
    }

    // The role stays locked while a prepared request reaches its first write.
    // Sample both clocks there without consulting the issuer under the writer.
    pub(crate) fn validity(&self) -> impl Fn() -> bool + use<> {
        let lease = self.current();
        let clock = self.clock.clone();
        move || clock().is_some_and(|now| lease.valid(now))
    }

    pub fn is_live(&self) -> bool {
        self.phase == Phase::Live
    }

    // A timed-out issuer may finish later. Never use that reply or start
    // another issuer alongside it, even after cleanup.
    fn renew(&mut self, now: Now) -> Option<Lease> {
        use std::sync::mpsc;
        if self
            .late
            .as_ref()
            .is_some_and(|rx| matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)))
        {
            return None;
        }
        let issue = self.issue.clone();
        let (tx, rx) = mpsc::channel();
        self.late = None;
        std::thread::Builder::new()
            .spawn(move || {
                let _ = tx.send(issue(now));
            })
            .ok()?;
        match rx.recv_timeout(self.renewal_wait) {
            Ok(next) => next,
            Err(_) => {
                self.late = Some(rx);
                None
            }
        }
    }

    // Called under the same lock for timers, admission and deferred work.
    // An overdue built-in role always asks first. No stale timer holds a lease.
    pub fn check(&mut self, current_epoch: bool, timer: bool) -> Check {
        if self.phase == Phase::Ending || (self.phase == Phase::Ended && !timer) {
            return Check::Blocked;
        }
        let mut sample = (self.clock)();
        if current_epoch && let Some(now) = sample {
            let valid = self.phase == Phase::Live && self.lease.valid(now);
            let due =
                now.elapsed.saturating_sub(self.lease.issued.elapsed) >= self.lease.renew_after();
            if valid && (!timer || !due) {
                return Check::Live(self.generation);
            }
            let next = self.renew(now);
            let after = (self.clock)();
            if let Some(next) = next
                && next.epoch == self.lease.epoch
                && next.valid(now)
                && after.is_some_and(|n| next.valid(n))
            {
                self.lease = next;
                self.phase = Phase::Live;
                return Check::Live(self.generation);
            }
            if valid {
                if after.is_some_and(|n| self.lease.valid(n)) {
                    return Check::Live(self.generation);
                }
                sample = after;
            }
        }
        if self.phase != Phase::Live {
            return Check::Blocked;
        }
        let bound = match sample {
            _ if !current_epoch => "epoch",
            Some(n) if n.wall >= self.lease.valid_until => "wall deadline",
            Some(n) if n.elapsed >= self.lease.deadline => "elapsed deadline",
            _ => "clock failure",
        };
        self.phase = Phase::Ending;
        self.generation += 1;
        Check::Lapse(self.lease, bound)
    }

    pub fn applied(&mut self) {
        self.phase = Phase::Ended;
    }

    // The first-write test needs a whole lease after the dispatch commit.
    // Hold the fixture at issuance until the test starts its measured pause.
    #[cfg(test)]
    pub(crate) fn start_clock_at(&mut self, start: Arc<std::sync::OnceLock<std::time::Instant>>) {
        let issued = self.lease.issued;
        self.clock = Arc::new(move || {
            let elapsed = start
                .get()
                .map_or(Duration::ZERO, std::time::Instant::elapsed);
            Some(Now {
                wall: issued.wall + elapsed,
                elapsed: issued.elapsed + elapsed,
            })
        });
    }

    // Advance only the clocks. The real Shell still issues the renewal.
    #[cfg(feature = "store-checks")]
    pub fn wake_past_deadlines(&mut self, entered: std::sync::mpsc::Sender<()>) {
        let now = Now {
            wall: self.lease.valid_until + Duration::from_secs(1),
            elapsed: self.lease.deadline + Duration::from_secs(1),
        };
        self.clock = Arc::new(move || {
            let _ = entered.send(());
            Some(now)
        });
    }

    #[cfg(feature = "store-checks")]
    pub fn inject(&mut self, wall: u64, elapsed: u64, renew: bool) {
        self.renewal_wait = TEST_RENEWAL_WAIT;
        let issued = self.lease.issued;
        let length = self.lease.length;
        self.clock = Arc::new(move || {
            Some(Now {
                wall: issued.wall + Duration::from_secs(wall),
                elapsed: issued.elapsed + Duration::from_secs(elapsed),
            })
        });
        let epoch = self.lease.epoch;
        self.issue = Arc::new(move |now| {
            if renew {
                Lease::issue(epoch, now, length)
            } else {
                None
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn issue(epoch: u64, now: Now) -> Option<Lease> {
        Lease::issue(epoch, now, Duration::from_secs(300))
    }
    fn now(wall: u64, elapsed: u64) -> Now {
        Now {
            wall: Duration::from_secs(wall),
            elapsed: Duration::from_secs(elapsed),
        }
    }
    #[test]
    fn sleep_clock_and_wall_are_independent_strict_bounds() {
        let a = Now::read().unwrap();
        assert!(Now::read().unwrap().elapsed >= a.elapsed);
        let lease = issue(1, now(500, 90)).unwrap();
        assert!(
            Role::first(
                lease,
                || Err("failed advance".into()),
                || Some(now(500, 90))
            )
            .is_err()
        );
        assert!(Role::first(lease, || Ok(()), || Some(now(1, 390))).is_err());
        assert!(lease.valid(now(799, 389)));
        assert!(lease.valid(now(1, 389)));
        assert!(!lease.valid(now(800, 91)));
        assert!(!lease.valid(now(1, 390)));
        assert!(
            issue(
                1,
                Now {
                    wall: Duration::MAX,
                    elapsed: Duration::ZERO
                }
            )
            .is_none()
        );
    }
    #[test]
    fn wake_renews_once_in_either_order_and_clock_failure_blocks() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        for timer in [true, false] {
            let count = Arc::new(AtomicUsize::new(0));
            let calls = count.clone();
            let mut role = Role {
                lease: issue(1, now(1, 1)).unwrap(),
                generation: 1,
                phase: Phase::Live,
                late: None,
                renewal_wait: TEST_RENEWAL_WAIT,
                clock: Arc::new(|| Some(now(600, 600))),
                issue: Arc::new(move |n| {
                    calls.fetch_add(1, Ordering::SeqCst);
                    issue(1, n)
                }),
            };
            for first in [timer, !timer] {
                assert!(matches!(role.check(true, first), Check::Live(1)));
            }
            assert_eq!(count.load(Ordering::SeqCst), 1);
            role.clock = Arc::new(|| None);
            assert!(matches!(role.check(true, timer), Check::Lapse(..)));
            assert!(matches!(role.check(true, !timer), Check::Blocked));
            role.applied();
            assert!(matches!(role.check(true, true), Check::Blocked));
        }
    }

    #[test]
    fn silent_issuer_cannot_block_lapse() {
        use std::sync::{Mutex, mpsc};
        for timer in [true, false] {
            let (tx, rx) = mpsc::channel();
            let (release, wait) = mpsc::channel();
            let wait = Mutex::new(wait);
            let mut role = Role {
                lease: issue(1, now(500, 90)).unwrap(),
                phase: Phase::Live,
                late: None,
                renewal_wait: TEST_RENEWAL_WAIT,
                generation: 1,
                clock: Arc::new(|| Some(now(1, 390))),
                issue: Arc::new(move |n| {
                    wait.lock().unwrap().recv().unwrap();
                    issue(1, n)
                }),
            };
            std::thread::scope(|s| {
                s.spawn(|| {
                    let result = role.check(true, timer);
                    tx.send(result).unwrap();
                });
                let result = rx.recv_timeout(Duration::from_secs(1));
                release.send(()).unwrap();
                let Ok(Check::Lapse(lease, "elapsed deadline")) = result else {
                    panic!("silent renewal blocked expiry")
                };
                assert!(
                    lease
                        .message()
                        .contains("scheduled wall deadline of Unix second 800")
                );
            });
            assert!(matches!(role.check(true, !timer), Check::Blocked));
            role.applied();
            // A fresh refusal must win even if the prior issuer returned a valid lease.
            role.issue = Arc::new(|_| None);
            assert!(matches!(role.check(true, true), Check::Blocked));
        }
    }

    #[test]
    fn admission_waits_for_renewal_and_decline_fences_old_work() {
        use std::sync::{Barrier, Mutex};
        for timer in [false, true] {
            for renew in [false, true] {
                let ready = Arc::new(Barrier::new(2));
                let release = Arc::new(Barrier::new(2));
                let (entered, unblock) = (ready.clone(), release.clone());
                let role = Mutex::new(Role {
                    lease: issue(1, now(1, 1)).unwrap(),
                    generation: 1,
                    phase: Phase::Live,
                    late: None,
                    renewal_wait: TEST_RENEWAL_WAIT,
                    clock: Arc::new(|| Some(now(301, 100))),
                    issue: Arc::new(move |n| {
                        entered.wait();
                        unblock.wait();
                        renew.then(|| issue(1, n).unwrap())
                    }),
                });
                std::thread::scope(|s| {
                    let first = s.spawn(|| role.lock().unwrap().check(true, timer));
                    ready.wait();
                    assert!(role.try_lock().is_err());
                    let second = s.spawn(|| role.lock().unwrap().check(true, !timer));
                    release.wait();
                    let pair = (first.join().unwrap(), second.join().unwrap());
                    if renew {
                        assert!(matches!(pair, (Check::Live(1), Check::Live(1))));
                    } else {
                        assert!(matches!(pair, (Check::Lapse(..), Check::Blocked)));
                        let mut role = role.lock().unwrap();
                        role.issue = Arc::new(|n| issue(1, n));
                        assert!(matches!(role.check(true, true), Check::Blocked));
                        role.applied();
                        assert!(matches!(role.check(true, true), Check::Live(2)));
                    }
                });
            }
        }
    }
}
