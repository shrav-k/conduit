//! IMP-013: the one decision (`judge`) over the ledger its writer builds,
//! against an independent model of the included-first rule (owner,
//! 2026-12-16). A turn starts only on an explicit included-usage permission
//! with every window below refusal and the role's measured margin. Every
//! unknown holds, and a crossing holds until a fresh read confirms a later
//! epoch. An unknown epoch holds until a known reset is observed (item 747).
//!
//! In memory, without a store. Each generated sequence drives the writer
//! functions the request paths call (issue, keep, observe, observe_report,
//! end, spend, REC-007 capture and replay, recovery) and compares every
//! start, and after each event what any start would meet from the crossings
//! (none, a live barrier, or an unconfirmed one with the known epochs the
//! hook is told), with the model. A failed write is a ledger state: its
//! evidence is held until the next commit, and a second failure fails that
//! commit too. Rows grow here by generated pairs. Pair learning at a turn's
//! close has its own tests.
//!
//! The model is written from the rule's text (items 578, 595 and 747). It
//! imports, calls and copies no production helper: it keeps every crossing
//! as its own record, never merged, and derives each window's barrier from
//! those records when it decides.
use super::{
    CROSSINGS_KEPT, End, Kept, Live, Margins, Pending, Report, Series, end, issue, judge,
    margin_input, merge, observe, observe_report, profile, profile_key, role, spend,
};
use crate::State;
use serde_json::{Value, json};
use std::collections::VecDeque;

const LOGIN: &str = "login";
const IDS: [&str; 2] = ["example/all/300m", "example/all/10080m"];
const MINUTES: [i64; 2] = [300, 10080];
const REASONS: [&str; 6] = [
    "within-levers",
    "warning",
    "cannot-tell",
    "included-spent",
    "threshold",
    "paid-in-use",
];

fn client() -> Value {
    json!({"name":"codex","version":"0.177.3"})
}

fn clock(t: i64) -> String {
    chrono::DateTime::from_timestamp(t, 0)
        .unwrap()
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

fn seconds(v: &Value) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(v.as_str()?)
        .ok()
        .map(|t| t.timestamp())
}

// ---------------------------------------------------------------------------
// Events. Times are relative to the clock when the event runs, so a shrunk
// sequence still means what its generator meant.

/// A window's reset as reported: the current epoch, none, some seconds ago,
/// exactly at the reading's observation, one epoch later or one earlier.
#[derive(Clone, Copy, Debug, PartialEq)]
enum At {
    Current,
    Unknown,
    Past(i64),
    Observed,
    Next,
    Prev,
}

#[derive(Clone, Debug)]
struct W {
    win: usize,
    at: At,
    used: u8,
}

/// One client reading, `age` seconds old (negative: from the future).
#[derive(Clone, Debug)]
struct R {
    age: i64,
    ordinary: Option<bool>,
    paid: bool,
    windows: Vec<W>,
}

/// The package's verdict. `window` indexes the reading's windows.
#[derive(Clone, Debug)]
struct P {
    allow: bool,
    reason: usize,
    valid: i64,
    mismatch: bool,
    window: Option<usize>,
    paid: bool,
}

#[derive(Clone, Debug)]
enum Ev {
    Tick(i64),
    /// Move to `after` seconds past the window's current reset.
    Reset(usize, i64),
    Ask,
    /// `answers` are per row (hold, truthful discard of a reversed last pair).
    Answer {
        read: Option<R>,
        report: P,
        answers: [(bool, bool); 4],
        fail: u8,
    },
    Start {
        stale: bool,
    },
    Close {
        read: Option<R>,
        fail: u8,
    },
    Restart,
    Levers {
        refuse: u8,
        warn: u8,
        control: bool,
    },
    Revision,
    LoginRevision,
    Pair {
        win: usize,
        before: u8,
        after: u8,
    },
}

#[derive(Clone, Debug, PartialEq)]
struct Reading {
    observed: i64,
    ordinary: Option<bool>,
    paid: bool,
    windows: Vec<(usize, Option<i64>, u8)>,
}

impl Reading {
    fn negative(&self) -> bool {
        self.paid || self.ordinary == Some(false)
    }
    fn json(&self) -> Value {
        let windows: Vec<_> = self
            .windows
            .iter()
            .map(|&(w, reset, used)| {
                json!({"id":IDS[w],"windowMinutes":MINUTES[w],"usedPercent":used,
                    "resetsAt":reset.map(clock)})
            })
            .collect();
        json!({"observedAt":clock(self.observed),"usageAllowed":self.ordinary,"client":client(),
            "paidUsage":{"inUse":self.paid,"possible":null,"resetsAt":null},"windows":windows})
    }
}

struct World {
    now: i64,
    epochs: [i64; 2],
}

impl World {
    fn new() -> Self {
        let t0 = seconds(&json!("2026-11-21T13:00:00Z")).unwrap();
        Self {
            now: t0,
            epochs: [t0 + 3600, t0 + 2 * 86400],
        }
    }
    fn advance(&mut self, dt: i64) {
        self.now += dt.max(0);
        for (epoch, minutes) in self.epochs.iter_mut().zip(MINUTES) {
            while *epoch <= self.now {
                *epoch += minutes * 60;
            }
        }
    }

    fn read(&self, r: &R) -> Reading {
        Reading {
            observed: self.now - r.age,
            ordinary: r.ordinary,
            paid: r.paid,
            windows: r
                .windows
                .iter()
                .map(|w| {
                    let period = MINUTES[w.win] * 60;
                    let reset = match w.at {
                        At::Current => Some(self.epochs[w.win]),
                        At::Unknown => None,
                        At::Past(k) => Some(self.now - k),
                        At::Observed => Some(self.now - r.age),
                        At::Next => Some(self.epochs[w.win] + period),
                        At::Prev => Some(self.epochs[w.win] - period),
                    };
                    (w.win, reset, w.used)
                })
                .collect(),
        }
    }
}

// The package's report as the controller receives it, and its model view.
#[derive(Clone, Debug)]
struct Verdict {
    allow: bool,
    reason: &'static str,
    paid: bool,
    observed: i64,
    single: bool,
    valid: i64,
    window: Option<(usize, Option<i64>)>,
}

impl Verdict {
    fn new(p: &P, read: Option<&Reading>, now: i64) -> Self {
        let reason = REASONS[p.reason % REASONS.len()];
        Self {
            allow: p.allow,
            reason,
            paid: p.paid,
            observed: read.map_or(now, |r| r.observed) + i64::from(p.mismatch),
            single: reason == "warning",
            valid: p.valid,
            window: p
                .window
                .and_then(|i| read?.windows.get(i))
                .map(|&(w, reset, _)| (w, reset)),
        }
    }
    fn json(&self) -> Value {
        let window = self.window.map_or(
            Value::Null,
            |(w, reset)| json!({"id":IDS[w],"resetsAt":reset.map(clock),"usedPercent":50}),
        );
        json!({"allow":self.allow,"reason":self.reason,"singleUse":self.single,
            "validForSeconds":if self.single {0} else {self.valid},
            "observedAt":clock(self.observed),
            "source":{"client":client(),"method":"account/rateLimits/read"},
            "paidUsage":{"inUse":self.paid,"possible":null,"resetsAt":null},"window":window})
    }
    fn denies(&self) -> bool {
        self.paid || matches!(self.reason, "included-spent" | "paid-in-use")
    }
}

fn levers(refuse: u8, warn: u8) -> Value {
    json!({"billing":"included","paidUsage":"refuse","whenUnknown":"hold","staleAfterMinutes":1,
        "windows":{"default":{"warnAt":warn,"refuseAt":refuse}}})
}

fn agent(revision: u64) -> Value {
    json!({"kind":"Agent","id":"agent","revision":revision,
        "config":{"model":"example-model"},"login_name":"model-login",
        "login_link":{"name":"model-login","resource":LOGIN}})
}

fn reversed(pairs: &Value) -> bool {
    pairs
        .as_array()
        .and_then(|p| p.last())
        .is_some_and(|p| p[1].as_i64() < p[0].as_i64())
}

// What any start would meet from the crossings alone: none, a live barrier
// (a hold without an ask), or an unconfirmed one, with the known epochs the
// hook's `crossing` input names as (window, reset).
#[derive(Clone, Debug, PartialEq)]
enum Barrier {
    None,
    Live,
    Unconfirmed(Vec<(usize, i64)>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Class {
    Dispatch,
    HoldNoAsk,
    Other,
}

// ---------------------------------------------------------------------------
// Production: the writer functions and the decision, in request-path order.

struct Ask {
    id: String,
    sequence: u64,
    sent: Value,
    levers: Value,
    revision: Value,
    changed: bool,
}

struct Prod {
    state: State,
    held: Option<Pending>,
    failing: u8,
    ask: Option<Ask>,
    running: VecDeque<String>,
    next: u64,
    levers: Value,
    revision: Value,
    agent: Value,
    approved: Value,
}

impl Prod {
    fn new() -> Self {
        Self {
            state: State::default(),
            held: None,
            failing: 0,
            ask: None,
            running: VecDeque::from(["turn-0".to_owned()]),
            next: 0,
            levers: levers(90, 80),
            revision: json!(1),
            agent: agent(1),
            approved: agent(1),
        }
    }

    fn id(&mut self, kind: &str) -> String {
        self.next += 1;
        format!("{kind}-{}", self.next)
    }

    // Every held record replays before a commit. A second failure fails it.
    fn commit(&mut self, time: &str) -> bool {
        if self.held.is_some() {
            if self.failing > 0 {
                self.failing -= 1;
                return false;
            }
            self.held.take().unwrap().apply(&mut self.state, time);
        }
        true
    }

    fn hold(&mut self, trial: &State, invocation: &str, fail: u8) {
        if let Some(pending) = Pending::capture(trial, invocation) {
            self.held = Some(pending);
            self.failing = u8::from(fail > 1);
        }
    }

    fn ask(&mut self, time: &str) {
        if !self.commit(time) || self.ask.is_some() {
            return;
        }
        let id = self.id("ask");
        let sequence = issue(&mut self.state, LOGIN, &id, time);
        let sent = margin_input(&self.state, LOGIN, &self.levers).expect("measured profile");
        self.ask = Some(Ask {
            id,
            sequence,
            sent,
            levers: self.levers.clone(),
            revision: self.revision.clone(),
            changed: false,
        });
    }

    // requests::complete for the guard hook: keep, limits, report evidence.
    fn answer(
        state: &mut State,
        ask: &Ask,
        report: Value,
        answers: Value,
        read: Option<&Value>,
        time: &str,
    ) {
        let r = Report {
            sequence: Some(ask.sequence),
            profile: profile_key(&ask.revision, &ask.levers),
            sent: Some(ask.sent.clone()),
            answers,
            report,
            login: LOGIN.into(),
        };
        r.keep(&mut state.guard_reports, &ask.id, time, ask.changed);
        if let Some(read) = read {
            observe(&mut state.guard_reports, LOGIN, &ask.id, read, true, time);
            end(
                &mut state.guard_reports,
                LOGIN,
                time,
                End::NewerLimits,
                Some(&ask.id),
            );
        }
        observe_report(state, LOGIN, &ask.id);
    }

    fn answers(&self, answers: &[(bool, bool); 4]) -> Value {
        let rows = self
            .state
            .guard_reports
            .get(LOGIN)
            .and_then(|k| k.margins.as_ref())
            .map_or(&[][..], |m| &m.rows[..]);
        Value::Array(
            rows.iter()
                .enumerate()
                .map(|(i, s)| {
                    let (hold, truthful) = answers.get(i).copied().unwrap_or((false, true));
                    let reversed = reversed(&s.window["pairs"]);
                    json!({"hold":hold,"discardLast":if truthful {reversed} else {!reversed}})
                })
                .collect(),
        )
    }

    fn reply(
        &mut self,
        report: &Verdict,
        answers: &[(bool, bool); 4],
        read: Option<&Reading>,
        fail: u8,
        time: &str,
    ) {
        if !self.commit(time) {
            return;
        }
        let Some(ask) = self.ask.take() else {
            return;
        };
        let answers = self.answers(answers);
        let read = read.map(Reading::json);
        if fail > 0 {
            let mut trial = self.state.clone();
            Self::answer(
                &mut trial,
                &ask,
                report.json(),
                answers,
                read.as_ref(),
                time,
            );
            self.hold(&trial, &ask.id, fail);
            return;
        }
        Self::answer(
            &mut self.state,
            &ask,
            report.json(),
            answers,
            read.as_ref(),
            time,
        );
    }

    // requests::complete for a turn: its limits, then LGN-010's end.
    fn close(&mut self, read: Option<&Reading>, fail: u8, time: &str) {
        if !self.commit(time) {
            return;
        }
        let Some(turn) = self.running.pop_front() else {
            return;
        };
        self.state.invocations.retain(|v| v["id"] != turn.as_str());
        let Some(read) = read.map(Reading::json) else {
            return;
        };
        // `limits::Report::record_end` takes `measured` from the live levers
        // (`guard::measured` resolves them through the login's Type, which
        // this store-free harness has not got). The generated levers are
        // always the measured profile. `guard_tests::
        // guard_close_before_any_ledger_records_its_crossing` pins
        // `record_end` itself.
        let measured = profile(&self.levers);
        let apply = |state: &mut State| {
            observe(
                &mut state.guard_reports,
                LOGIN,
                &turn,
                &read,
                measured,
                time,
            );
            end(
                &mut state.guard_reports,
                LOGIN,
                time,
                End::NewerLimits,
                Some(&turn),
            );
        };
        if fail > 0 {
            let mut trial = self.state.clone();
            apply(&mut trial);
            self.hold(&trial, &turn, fail);
            return;
        }
        apply(&mut self.state);
    }

    fn start(&mut self, stale: bool, time: &str) -> (Class, Option<String>) {
        if !self.commit(time) {
            return (Class::Other, None);
        }
        let approved = if stale {
            self.approved.clone()
        } else {
            self.agent.clone()
        };
        let live = Live {
            levers: &self.levers,
            revision: Some(&self.revision),
            agent: Some((&approved, Some(&self.agent))),
        };
        let verdict = judge(self.state.guard_reports.get(LOGIN), &live, time);
        let class = if verdict.crossed && !verdict.retry && verdict.failure.is_some() {
            Class::HoldNoAsk
        } else if verdict.failure.is_none()
            && super::current(&self.state, LOGIN, time).is_some_and(|r| r["allow"] == true)
        {
            Class::Dispatch
        } else {
            Class::Other
        };
        if class == Class::Dispatch {
            let id = self.id("turn");
            self.state
                .invocations
                .push(json!({"id":id,"attempt":1,"state":"in-progress",
                "contract":{"spec":{"startsModelWork":true}},"held_target":approved}));
            let i = self.state.invocations.len() - 1;
            spend(&mut self.state, i, time);
            self.running.push_back(id);
        }
        (class, verdict.failure)
    }

    // Orderly shutdown flushes held evidence. Recovery has no approved caller.
    fn restart(&mut self, time: &str) {
        if let Some(pending) = self.held.take() {
            pending.apply(&mut self.state, time);
        }
        self.failing = 0;
        let stored = serde_json::to_value(&self.state.guard_reports).unwrap();
        self.state.guard_reports = serde_json::from_value(stored).unwrap();
        let live = Live {
            levers: &self.levers,
            revision: Some(&self.revision),
            agent: None,
        };
        let refresh = self.state.guard_reports.get(LOGIN).is_some_and(|k| {
            k.report["allow"] == true
                && k.ended.is_none()
                && judge(Some(k), &live, time).failure.is_some()
        });
        if refresh {
            end(
                &mut self.state.guard_reports,
                LOGIN,
                time,
                End::ValidForEnded,
                None,
            );
        }
        self.ask = None;
        self.running.clear();
        self.state.invocations.clear();
    }

    fn levers(&mut self, refuse: u8, warn: u8, control: bool, time: &str) {
        if !self.commit(time) {
            return;
        }
        self.levers = levers(refuse, warn);
        if control {
            end(
                &mut self.state.guard_reports,
                LOGIN,
                time,
                End::LeversChanged,
                None,
            );
            if let Some(ask) = &mut self.ask {
                ask.changed = true;
            }
        }
    }

    // A pair learned at a close, as `guard::close` adds it.
    fn pair(&mut self, win: usize, before: u8, after: u8, reset: i64, time: &str) {
        if !self.commit(time) {
            return;
        }
        let key = role(&self.agent);
        let Some(m) = self
            .state
            .guard_reports
            .get_mut(LOGIN)
            .and_then(|k| k.margins.as_mut())
        else {
            return;
        };
        let resets = json!(clock(reset));
        let found = m.rows.iter().position(|s| {
            s.role == key && s.window["id"] == IDS[win] && s.window["resetsAt"] == resets
        });
        let series = match found {
            Some(i) => &mut m.rows[i],
            None => {
                if m.rows.len() >= 64 {
                    return;
                }
                m.rows.push(Series {
                    role: key,
                    hold: false,
                    window: json!({"client":client(),"id":IDS[win],"resetsAt":resets,"pairs":[]}),
                });
                m.rows.last_mut().unwrap()
            }
        };
        let pairs = series.window["pairs"].as_array_mut().unwrap();
        if pairs.len() < 9 {
            pairs.push(json!([before, after]));
        }
    }

    // What a start would meet from the crossings, read from the decision's
    // own output: whether a barrier exists, whether it holds without an
    // ask, and the known epochs the hook would be told.
    fn barrier(&self, time: &str) -> Barrier {
        let live = Live {
            levers: &self.levers,
            revision: Some(&self.revision),
            agent: Some((&self.agent, Some(&self.agent))),
        };
        let verdict = judge(self.state.guard_reports.get(LOGIN), &live, time);
        if !verdict.crossed {
            return Barrier::None;
        }
        if !verdict.retry {
            return Barrier::Live;
        }
        let mut known: Vec<_> = verdict
            .reset
            .iter()
            .flat_map(|r| r["windows"].as_array().unwrap())
            .map(|w| {
                let win = IDS.iter().position(|id| w["id"] == *id).unwrap();
                (win, seconds(&w["resetsAt"]).unwrap())
            })
            .collect();
        known.sort_unstable();
        Barrier::Unconfirmed(known)
    }
}

// ---------------------------------------------------------------------------
// The model: item by item, in its own terms.

#[derive(Clone, Debug, PartialEq)]
struct Seen {
    order: u64,
    observed: i64,
    reset: Option<i64>,
    used: u8,
}

/// One observed crossing, kept as observed and never merged: its window
/// (none when it names none), its reset when reported still ahead, and when
/// it was observed.
#[derive(Clone, Debug, PartialEq)]
struct Crossing {
    win: Option<usize>,
    reset: Option<i64>,
    seen: i64,
}

/// A reading of a window's reset, made at or after the window's latest
/// crossing while that crossing's epoch was unknown: (window, observed,
/// reset).
type Bound = (usize, i64, i64);

#[derive(Clone, Debug)]
struct Permit {
    order: u64,
    read: Option<Reading>,
    report: Verdict,
    kept: i64,
    ended: bool,
    levers: (u8, u8),
    login: u64,
    answered: bool,
}

impl Permit {
    fn current(&self, now: i64) -> bool {
        let live = if self.report.single {
            now - self.report.observed < 60
        } else {
            now < self.kept + self.report.valid
        };
        !self.ended && live && self.report.allow
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Row {
    role: u64,
    win: usize,
    reset: i64,
    pairs: Vec<(i16, i16)>,
    hold: bool,
}

type Rows = Vec<(usize, i64, Vec<(i16, i16)>)>;

#[derive(Clone)]
struct MAsk {
    order: u64,
    levers: (u8, u8),
    login: u64,
    rows: Rows,
    changed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Outcome {
    Blocked,
    Retry,
    Hold(&'static str),
    Allow,
}

// Evidence a failed write holds until it lands whole.
#[derive(Clone)]
struct Held {
    newest: [Option<Seen>; 2],
    crossings: Vec<Crossing>,
    bounds: Vec<Bound>,
    order: u64,
}

#[derive(Clone)]
struct Model {
    order: u64,
    ledger: bool,
    newest: [Option<Seen>; 2],
    crossings: Vec<Crossing>,
    bounds: Vec<Bound>,
    // Bounds recorded over the sequence, for the coverage counters.
    bounded: u64,
    permit: Option<Permit>,
    ask: Option<MAsk>,
    rows: Vec<Row>,
    held: Option<Box<Held>>,
    failing: u8,
    running: usize,
    levers: (u8, u8),
    login: u64,
    role: u64,
    before: u64,
}

// A measured margin: the largest of the last eight increases plus two points
// once three are known. Only a provisional last pair may be reversed.
fn margin_ok(pairs: &[(i16, i16)], used: u8) -> bool {
    if pairs.is_empty() || pairs.len() > 9 {
        return false;
    }
    let mut increases = Vec::new();
    for (i, &(before, after)) in pairs.iter().enumerate() {
        if after >= before {
            increases.push(after - before);
        } else if i + 1 != pairs.len() {
            return false;
        }
    }
    increases.len() < 3
        || 100 - i16::from(used) >= increases.iter().rev().take(8).max().unwrap() + 2
}

impl Model {
    fn new() -> Self {
        Self {
            order: 0,
            ledger: false,
            newest: [None, None],
            crossings: vec![],
            bounds: vec![],
            bounded: 0,
            permit: None,
            ask: None,
            rows: vec![],
            held: None,
            failing: 0,
            running: 1,
            levers: (90, 80),
            login: 1,
            role: 1,
            before: 1,
        }
    }

    fn rows(&self) -> Rows {
        self.rows
            .iter()
            .map(|r| (r.win, r.reset, r.pairs.clone()))
            .collect()
    }

    fn commit(&mut self) -> bool {
        if let Some(held) = self.held.take() {
            if self.failing > 0 {
                self.failing -= 1;
                self.held = Some(held);
                return false;
            }
            self.land(*held);
        }
        true
    }

    // REC-007: held evidence lands whole and ends the kept report. A
    // rejected write never clears: the trial only adds records.
    fn land(&mut self, held: Held) {
        self.newest = held.newest;
        self.crossings = held.crossings;
        self.bounds = held.bounds;
        self.order = held.order;
        self.ledger = true;
        if let Some(p) = &mut self.permit {
            p.ended = true;
        }
    }

    fn hold(&mut self, trial: Model, fail: u8) {
        self.bounded = trial.bounded;
        self.held = Some(Box::new(Held {
            newest: trial.newest,
            crossings: trial.crossings,
            bounds: trial.bounds,
            order: trial.order,
        }));
        self.failing = u8::from(fail > 1);
    }

    // Each window keeps its newest consistent observation: later in arrival,
    // not observed earlier, and never an earlier epoch or a later epoch
    // claimed before the known one ended.
    fn append(&mut self, r: &Reading, order: u64) -> bool {
        let mut accepted = false;
        for &(w, reset, used) in &r.windows {
            if let Some(s) = &self.newest[w] {
                let inconsistent = matches!((reset, s.reset),
                    (Some(e), Some(old)) if e < old || (e > old && r.observed < old));
                if s.order >= order || r.observed < s.observed || inconsistent {
                    continue;
                }
            }
            self.newest[w] = Some(Seen {
                order,
                observed: r.observed,
                reset,
                used,
            });
            accepted = true;
        }
        accepted
    }

    // Any observed crossing is recorded (item 578). It belongs to the epoch
    // current when observed (item 595): a reported reset still ahead, else
    // the epoch of a reading covering it, else unknown. Each crossing is its
    // own record.
    fn cross(&mut self, windows: Vec<(Option<usize>, Option<i64>)>, seen: i64) {
        let mut targets = windows;
        if targets.is_empty() {
            targets = (0..2)
                .filter_map(|w| {
                    let s = self.newest[w].as_ref()?;
                    (s.observed <= seen && s.reset.is_some_and(|e| e > seen))
                        .then_some((Some(w), s.reset))
                })
                .collect();
        }
        if targets.is_empty() {
            targets.push((None, None));
        }
        for (win, reset) in targets {
            let reset = reset.filter(|&e| e > seen);
            // A later epoch already observed outlives this crossing.
            if let (Some(w), Some(e)) = (win, reset)
                && self.newest[w]
                    .as_ref()
                    .is_some_and(|s| s.reset.is_some_and(|n| n > e) && s.observed >= e)
            {
                continue;
            }
            self.crossings.push(Crossing { win, reset, seen });
        }
    }

    // The latest crossing recorded on a window.
    fn latest_crossing(&self, w: usize) -> Option<i64> {
        self.crossings
            .iter()
            .filter(|c| c.win == Some(w))
            .map(|c| c.seen)
            .max()
    }

    // Every report of a window's reset that counts against its crossings:
    // its known crossings and its bounds, as (observed, reset).
    fn reports(&self, w: usize) -> impl Iterator<Item = (i64, i64)> + '_ {
        let crossed = self
            .crossings
            .iter()
            .filter(move |c| c.win == Some(w))
            .filter_map(|c| Some((c.seen, c.reset?)));
        let bounds = self
            .bounds
            .iter()
            .filter(move |b| b.0 == w)
            .map(|&(_, at, reset)| (at, reset));
        crossed.chain(bounds)
    }

    // A window's epoch is known when some report of its reset was made at or
    // after its latest crossing.
    fn known(&self, w: usize) -> bool {
        self.latest_crossing(w)
            .is_some_and(|seen| self.reports(w).any(|(at, _)| at >= seen))
    }

    // The furthest reset reported against a window's crossings: no crossing
    // on it ends later than this once its epoch is known.
    fn end(&self, w: usize) -> Option<i64> {
        self.reports(w).map(|(_, reset)| reset).max()
    }

    // An unknown epoch holds until a known reset is observed (item 747):
    // the window's newest reading, made at or after its latest crossing,
    // reporting a reset still ahead then. Applied once each write lands.
    fn settle(&mut self) {
        for w in 0..2 {
            let Some(seen) = self.latest_crossing(w) else {
                continue;
            };
            if self.known(w) {
                continue;
            }
            if let Some(s) = &self.newest[w]
                && s.observed >= seen
                && let Some(reset) = s.reset.filter(|&r| r > s.observed)
            {
                self.bounds.push((w, s.observed, reset));
                self.bounded += 1;
            }
        }
    }

    fn barrier(&self, now: i64) -> Barrier {
        if self.crossings.is_empty() {
            return Barrier::None;
        }
        // A crossing that names no window has no reset to observe: it holds
        // without an ask, as does a known reset still ahead.
        if self.crossings.iter().any(|c| c.win.is_none())
            || (0..2).any(|w| self.end(w).is_some_and(|e| e > now))
        {
            return Barrier::Live;
        }
        Barrier::Unconfirmed(
            (0..2)
                .filter(|&w| self.known(w))
                .map(|w| (w, self.end(w).unwrap()))
                .collect(),
        )
    }

    // The rule. `role` is None for the clearance check, which ignores the
    // role and its profile, and `confirming` marks that fresh answer.
    fn decide(
        &self,
        p: Option<&Permit>,
        now: i64,
        levers: (u8, u8),
        role: Option<u64>,
        confirming: bool,
    ) -> Outcome {
        let read = p.and_then(|p| p.read.as_ref());
        match self.barrier(now) {
            Barrier::None => {}
            Barrier::Live => return Outcome::Blocked,
            Barrier::Unconfirmed(_) => {
                // Every crossed window needs a known epoch, a fresh read made
                // at or after its end and the window live in that read. A
                // crossing that names no window can never be confirmed.
                let windows = read.map_or(&[][..], |r| &r.windows[..]);
                let confirmed = |c: &Crossing| {
                    c.win.is_some_and(|w| {
                        self.known(w)
                            && read.is_some_and(|r| self.end(w).is_some_and(|e| r.observed >= e))
                            && windows
                                .iter()
                                .any(|x| x.0 == w && x.1.is_some_and(|e| e > now))
                    })
                };
                if !confirming || !self.crossings.iter().all(confirmed) {
                    return Outcome::Retry;
                }
            }
        }
        let Some(p) = p else {
            return Outcome::Hold("no report");
        };
        if let Some(role) = role {
            if p.levers != levers || p.login != self.login {
                return Outcome::Hold("profile");
            }
            if role != self.role {
                return Outcome::Hold("revision");
            }
            if !p.answered {
                return Outcome::Hold("unanswered rows");
            }
        }
        if !p.report.allow || p.report.reason == "cannot-tell" || p.report.paid {
            return Outcome::Hold("report");
        }
        let Some(r) = read else {
            return Outcome::Hold("no opening");
        };
        if p.report.observed != r.observed {
            return Outcome::Hold("no opening");
        }
        if r.negative() || r.ordinary != Some(true) {
            return Outcome::Hold("not included");
        }
        if r.windows.is_empty() || r.observed > now || now - r.observed >= 60 {
            return Outcome::Hold("not fresh");
        }
        for w in 0..2 {
            let Some(s) = &self.newest[w] else { continue };
            let reported = r.windows.iter().any(|x| x.0 == w);
            if reported && s.order != p.order {
                return Outcome::Hold("superseded");
            }
            if !reported && s.reset.is_none_or(|e| e > now) {
                return Outcome::Hold("omitted");
            }
        }
        for &(w, reset, used) in &r.windows {
            if self.newest[w].as_ref().is_none_or(|s| s.order != p.order) {
                return Outcome::Hold("unordered");
            }
            if reset.is_none_or(|e| e <= now) {
                return Outcome::Hold("window not live");
            }
            if used >= levers.0 {
                return Outcome::Hold("threshold");
            }
            if let Some(role) = role {
                for row in self
                    .rows
                    .iter()
                    .filter(|x| x.role == role && x.win == w && Some(x.reset) == reset)
                {
                    if row.hold || !margin_ok(&row.pairs, used) {
                        return Outcome::Hold("margin");
                    }
                }
            }
        }
        Outcome::Allow
    }

    fn ask(&mut self) {
        if !self.commit() || self.ask.is_some() {
            return;
        }
        self.order += 1;
        self.ledger = true;
        self.ask = Some(MAsk {
            order: self.order,
            levers: self.levers,
            login: self.login,
            rows: self.rows(),
            changed: false,
        });
    }

    // Evidence an answer carries, whether or not its write lands.
    fn evidence(&mut self, ask: &MAsk, read: Option<&Reading>) -> (bool, bool) {
        let mut captured = false;
        let mut denied = false;
        if let Some(r) = read {
            captured |= self.append(r, ask.order);
            if r.negative() {
                self.cross(
                    r.windows.iter().map(|x| (Some(x.0), x.1)).collect(),
                    r.observed,
                );
                captured = true;
                denied = true;
            }
            self.settle();
        }
        (captured, denied)
    }

    // A denying report alone is a crossing too, when its reading was not.
    fn report_crossing(&mut self, report: &Verdict) {
        self.cross(
            report
                .window
                .map(|(w, e)| (Some(w), e))
                .into_iter()
                .collect(),
            report.observed,
        );
        self.settle();
    }

    fn reply(
        &mut self,
        report: &Verdict,
        answers: &[(bool, bool); 4],
        read: Option<&Reading>,
        fail: u8,
        now: i64,
        stats: &mut Stats,
    ) {
        if !self.commit() {
            return;
        }
        let Some(ask) = self.ask.take() else {
            return;
        };
        if read.is_some_and(|r| {
            r.windows.iter().any(|x| {
                self.newest[x.0]
                    .as_ref()
                    .is_some_and(|s| s.order > ask.order)
            })
        }) {
            stats.superseded += 1;
        }
        if fail > 0 {
            let mut trial = self.clone();
            let (mut captured, denied) = trial.evidence(&ask, read);
            if !denied && report.denies() {
                trial.report_crossing(report);
                captured = true;
            }
            if captured {
                stats.failed += 1;
                self.hold(trial, fail);
            }
            return;
        }
        let answered = self.rows() == ask.rows;
        if answered {
            for (i, row) in self.rows.iter_mut().enumerate() {
                let (hold, truthful) = answers.get(i).copied().unwrap_or((false, true));
                let reversed = row.pairs.last().is_some_and(|&(a, b)| b < a);
                if truthful == reversed {
                    row.pairs.pop();
                }
                if row.pairs.len() > 8 {
                    row.pairs.remove(0);
                }
                row.hold = hold;
            }
            self.rows.retain(|r| !r.pairs.is_empty());
        }
        self.permit = Some(Permit {
            order: ask.order,
            read: read.cloned(),
            report: report.clone(),
            kept: now,
            ended: ask.changed,
            levers: ask.levers,
            login: ask.login,
            answered,
        });
        let (_, denied) = self.evidence(&ask, read);
        if read.is_some() {
            self.rows.retain(|r| r.reset > now);
            if !self.crossings.is_empty()
                && !ask.changed
                && answered
                && self.decide(self.permit.as_ref(), now, ask.levers, None, true) == Outcome::Allow
            {
                stats.cleared += 1;
                self.crossings.clear();
                self.bounds.clear();
            }
        }
        if !denied && report.denies() {
            self.report_crossing(report);
        }
    }

    fn close(&mut self, read: Option<&Reading>, fail: u8, stats: &mut Stats) {
        if !self.commit() || self.running == 0 {
            return;
        }
        self.running -= 1;
        let Some(r) = read else {
            return;
        };
        // Any observed crossing is recorded, ledger or not (owner, 2026-12-16).
        let evidence = |m: &mut Model| {
            m.ledger = true;
            m.order += 1;
            let accepted = m.append(r, m.order);
            if r.negative() {
                m.cross(
                    r.windows.iter().map(|x| (Some(x.0), x.1)).collect(),
                    r.observed,
                );
            }
            m.settle();
            accepted || r.negative()
        };
        if fail > 0 {
            let mut trial = self.clone();
            if evidence(&mut trial) {
                stats.failed += 1;
                self.hold(trial, fail);
            }
            return;
        }
        evidence(self);
        if let Some(p) = &mut self.permit {
            p.ended = true;
        }
    }

    fn start(&mut self, stale: bool, now: i64) -> (Class, Outcome) {
        if !self.commit() {
            return (Class::Other, Outcome::Hold("commit failed"));
        }
        let role = if stale { self.before } else { self.role };
        let outcome = self.decide(self.permit.as_ref(), now, self.levers, Some(role), false);
        let current = self.permit.as_ref().is_some_and(|p| p.current(now));
        let class = match outcome {
            Outcome::Blocked => Class::HoldNoAsk,
            Outcome::Allow if current => Class::Dispatch,
            _ => Class::Other,
        };
        if class == Class::Dispatch {
            let p = self.permit.as_mut().unwrap();
            if p.report.single {
                p.ended = true;
            }
            self.running += 1;
        }
        (class, outcome)
    }

    fn restart(&mut self) {
        if let Some(held) = self.held.take() {
            self.land(*held);
        }
        self.failing = 0;
        if let Some(p) = &mut self.permit
            && p.report.allow
        {
            p.ended = true;
        }
        self.ask = None;
        self.running = 0;
    }

    fn pair(&mut self, win: usize, before: u8, after: u8, reset: i64) {
        if !self.commit() || !self.ledger {
            return;
        }
        let role = self.role;
        let row = match self
            .rows
            .iter()
            .position(|r| r.role == role && r.win == win && r.reset == reset)
        {
            Some(i) => &mut self.rows[i],
            None => {
                self.rows.push(Row {
                    role,
                    win,
                    reset,
                    pairs: vec![],
                    hold: false,
                });
                self.rows.last_mut().unwrap()
            }
        };
        if row.pairs.len() < 9 {
            row.pairs.push((i16::from(before), i16::from(after)));
        }
    }
}

// ---------------------------------------------------------------------------
// Running, generating and shrinking.

#[derive(Default)]
struct Stats {
    sequences: u64,
    events: u64,
    dispatch: u64,
    blocked: u64,
    other: u64,
    holds: std::collections::BTreeMap<&'static str, u64>,
    two_window_dispatch: u64,
    measured_dispatch: u64,
    known_crossings: u64,
    unknown_crossings: u64,
    nameless_crossings: u64,
    bounded: u64,
    reset_at_observation: u64,
    future_readings: u64,
    cleared: u64,
    superseded: u64,
    failed: u64,
    restarts: u64,
    profile_changes: u64,
    retries: u64,
    // Production's class at each start, for the fixed sequences.
    starts: Vec<Class>,
}

fn run(events: &[Ev]) -> Result<(), String> {
    run_with(events, &mut Stats::default())
}

// Counts the boundary readings the generator makes.
fn sampled(read: Option<&R>, stats: &mut Stats) {
    if let Some(r) = read {
        stats.future_readings += u64::from(r.age < 0);
        stats.reset_at_observation +=
            r.windows.iter().filter(|w| w.at == At::Observed).count() as u64;
    }
}

// A divergence's first line names its kind and never its position, so a
// shrunk sequence must keep the same kind (`shrink`).
fn run_with(events: &[Ev], stats: &mut Stats) -> Result<(), String> {
    let mut world = World::new();
    let mut prod = Prod::new();
    let mut model = Model::new();
    stats.sequences += 1;
    for (n, event) in events.iter().enumerate() {
        stats.events += 1;
        let time = clock(world.now);
        let now = world.now;
        if let Ev::Answer { read, .. } | Ev::Close { read, .. } = event {
            sampled(read.as_ref(), stats);
        }
        match event {
            Ev::Tick(dt) => world.advance(*dt),
            Ev::Reset(win, after) => {
                let dt = world.epochs[*win % 2] - world.now + after;
                world.advance(dt);
            }
            Ev::Ask => {
                prod.ask(&time);
                model.ask();
            }
            Ev::Answer {
                read,
                report,
                answers,
                fail,
            } => {
                let read = read.as_ref().map(|r| world.read(r));
                let verdict = Verdict::new(report, read.as_ref(), now);
                prod.reply(&verdict, answers, read.as_ref(), *fail, &time);
                model.reply(&verdict, answers, read.as_ref(), *fail, now, stats);
            }
            Ev::Start { stale } => {
                let (class, failure) = prod.start(*stale, &time);
                let (expected, outcome) = model.start(*stale, now);
                stats.starts.push(class);
                if class != expected {
                    return Err(format!(
                        "start: production {class:?}, model {expected:?}\n\
                         at event {n} ({time}): production {failure:?}, model {outcome:?}"
                    ));
                }
                match class {
                    Class::Dispatch => {
                        stats.dispatch += 1;
                        let p = model.permit.as_ref().unwrap();
                        let r = p.read.as_ref().unwrap();
                        if r.windows.len() == 2 {
                            stats.two_window_dispatch += 1;
                        }
                        if model
                            .rows
                            .iter()
                            .any(|x| x.role == model.role && x.pairs.len() >= 3)
                        {
                            stats.measured_dispatch += 1;
                        }
                    }
                    Class::HoldNoAsk => {
                        stats.blocked += 1;
                        // D-06: a live barrier names its window. A crossing
                        // that names none holds unnamed.
                        let named = failure.unwrap_or_default();
                        let live: Vec<_> = (0..2)
                            .filter(|&w| model.end(w).is_some_and(|e| e > now))
                            .collect();
                        let unnamed = live.is_empty()
                            && model.crossings.iter().any(|c| c.win.is_none())
                            && !named.contains("for window");
                        if !unnamed
                            && !live
                                .iter()
                                .any(|&w| named.ends_with(&format!("for window {}", IDS[w])))
                        {
                            return Err(format!(
                                "hold names no live barrier\nat event {n} ({time}): {named}"
                            ));
                        }
                    }
                    Class::Other => {
                        stats.other += 1;
                        match outcome {
                            Outcome::Hold(reason) => *stats.holds.entry(reason).or_default() += 1,
                            Outcome::Retry => stats.retries += 1,
                            _ => {}
                        }
                    }
                }
            }
            Ev::Close { read, fail } => {
                let read = read.as_ref().map(|r| world.read(r));
                prod.close(read.as_ref(), *fail, &time);
                model.close(read.as_ref(), *fail, stats);
            }
            Ev::Restart => {
                stats.restarts += 1;
                prod.restart(&time);
                model.restart();
            }
            Ev::Levers {
                refuse,
                warn,
                control,
            } => {
                stats.profile_changes += 1;
                prod.levers(*refuse, *warn, *control, &time);
                if model.commit() {
                    model.levers = (*refuse, *warn);
                    if *control {
                        if let Some(p) = &mut model.permit {
                            p.ended = true;
                        }
                        if let Some(a) = &mut model.ask {
                            a.changed = true;
                        }
                    }
                }
            }
            Ev::Revision => {
                stats.profile_changes += 1;
                if prod.commit(&time) {
                    prod.approved = prod.agent.clone();
                    let next = prod.agent["revision"].as_u64().unwrap() + 1;
                    prod.agent = agent(next);
                }
                if model.commit() {
                    model.before = model.role;
                    model.role += 1;
                }
            }
            Ev::LoginRevision => {
                stats.profile_changes += 1;
                if prod.commit(&time) {
                    prod.revision = json!(prod.revision.as_u64().unwrap() + 1);
                }
                if model.commit() {
                    model.login += 1;
                }
            }
            Ev::Pair { win, before, after } => {
                let win = *win % 2;
                prod.pair(win, *before, *after, world.epochs[win], &time);
                model.pair(win, *before, *after, world.epochs[win]);
            }
        }
        // Whether any barrier holds, and what the hook would be told, after
        // every event.
        let (actual, expected) = (prod.barrier(&clock(world.now)), model.barrier(world.now));
        if actual != expected {
            let kind = |b: &Barrier| match b {
                Barrier::None => "none",
                Barrier::Live => "live",
                Barrier::Unconfirmed(_) => "unconfirmed",
            };
            return Err(format!(
                "barrier: production {}, model {}\nafter event {n} {event:?} at {}: production {actual:?}, model {expected:?}",
                kind(&actual),
                kind(&expected),
                clock(world.now)
            ));
        }
        for w in 0..2 {
            if model.latest_crossing(w).is_some() {
                if model.known(w) {
                    stats.known_crossings += 1;
                } else {
                    stats.unknown_crossings += 1;
                }
            }
        }
        if model.crossings.iter().any(|c| c.win.is_none()) {
            stats.nameless_crossings += 1;
        }
    }
    stats.bounded += model.bounded;
    Ok(())
}

fn random(seed: &mut u64) -> u64 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    *seed
}

fn pick(seed: &mut u64, n: u64) -> u64 {
    random(seed) % n
}

fn mix(k: u64) -> u64 {
    let mut z = k.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    (z ^ (z >> 31)) | 1
}

fn reading(s: &mut u64) -> R {
    let age = match pick(s, 100) {
        0..68 => 0,
        68..83 => 1 + pick(s, 58) as i64,
        83..88 => 60,
        88..98 => 61 + pick(s, 240) as i64,
        // Observed in the future.
        _ => -1 - pick(s, 30) as i64,
    };
    let ordinary = match pick(s, 100) {
        0..86 => Some(true),
        86..93 => Some(false),
        _ => None,
    };
    let omit = pick(s, 100);
    let mut windows = Vec::new();
    for win in 0..2 {
        if omit < 5 || (omit < 12 && win == 1) || ((12..18).contains(&omit) && win == 0) {
            continue;
        }
        let at = match pick(s, 100) {
            0..78 => At::Current,
            78..86 => At::Unknown,
            86..90 => At::Past(1 + pick(s, 900) as i64),
            90..92 => At::Observed,
            92..96 => At::Next,
            _ => At::Prev,
        };
        let used = (if pick(s, 100) < 75 {
            pick(s, 60)
        } else {
            pick(s, 101)
        }) as u8;
        windows.push(W { win, at, used });
    }
    if pick(s, 2) == 0 {
        windows.reverse();
    }
    R {
        age,
        ordinary,
        paid: pick(s, 100) < 3,
        windows,
    }
}

fn fail(s: &mut u64) -> u8 {
    match pick(s, 100) {
        0..80 => 0,
        80..94 => 1,
        _ => 2,
    }
}

fn answer_event(s: &mut u64) -> Ev {
    Ev::Answer {
        read: (pick(s, 100) < 94).then(|| reading(s)),
        report: P {
            allow: pick(s, 100) < 88,
            reason: match pick(s, 100) {
                0..68 => 0,
                68..86 => 1,
                86..92 => 2,
                92..96 => 3,
                96..98 => 4,
                _ => 5,
            },
            valid: if pick(s, 10) == 0 {
                1 + pick(s, 59) as i64
            } else {
                60
            },
            mismatch: pick(s, 100) < 4,
            window: (pick(s, 100) < 70).then(|| pick(s, 2) as usize),
            paid: pick(s, 100) < 4,
        },
        answers: [0; 4].map(|_| (pick(s, 100) < 10, pick(s, 100) < 90)),
        fail: fail(s),
    }
}

fn close_event(s: &mut u64) -> Ev {
    Ev::Close {
        read: (pick(s, 100) < 85).then(|| reading(s)),
        fail: fail(s),
    }
}

fn pair_event(s: &mut u64) -> Ev {
    let before = pick(s, 80) as u8;
    let after = if pick(s, 100) < 85 {
        before + pick(s, 15) as u8
    } else {
        before.saturating_sub(1 + pick(s, 10) as u8)
    };
    Ev::Pair {
        win: pick(s, 2) as usize,
        before,
        after,
    }
}

fn generate(s: &mut u64) -> Vec<Ev> {
    let mut events = Vec::new();
    // Measured margins: some histories start with learned pairs.
    if pick(s, 100) < 40 {
        events.push(Ev::Ask);
        for win in 0..2 {
            for _ in 0..3 + pick(s, 3) {
                let before = pick(s, 60) as u8;
                events.push(Ev::Pair {
                    win,
                    before,
                    after: before + pick(s, 12) as u8,
                });
            }
        }
    }
    let len = events.len() as u64 + 8 + pick(s, 40);
    while (events.len() as u64) < len {
        let mut batch = Vec::new();
        match pick(s, 100) {
            // A start cycle: ask, maybe a close arriving first, the answer, starts.
            0..40 => {
                batch.push(Ev::Ask);
                if pick(s, 100) < 20 {
                    batch.push(close_event(s));
                }
                if pick(s, 100) < 15 {
                    batch.push(Ev::Tick(1 + pick(s, 30) as i64));
                }
                batch.push(answer_event(s));
                batch.push(Ev::Start {
                    stale: pick(s, 100) < 5,
                });
                if pick(s, 2) == 0 {
                    batch.push(Ev::Start { stale: false });
                }
            }
            40..52 => batch.push(Ev::Tick(1 + pick(s, 60) as i64)),
            52..57 => batch.push(Ev::Tick(61 + pick(s, 840) as i64)),
            57..63 => batch.push(Ev::Reset(
                usize::from(pick(s, 10) == 0),
                pick(s, 120) as i64,
            )),
            63..67 => batch.push(Ev::Ask),
            67..71 => batch.push(answer_event(s)),
            71..76 => batch.push(Ev::Start {
                stale: pick(s, 100) < 12,
            }),
            76..84 => batch.push(close_event(s)),
            84..86 => batch.push(Ev::Restart),
            86..88 => batch.push(Ev::Levers {
                refuse: [50, 70, 90][pick(s, 3) as usize],
                warn: [40, 60, 80][pick(s, 3) as usize],
                control: pick(s, 2) == 0,
            }),
            88..89 => batch.push(Ev::Revision),
            89..90 => batch.push(Ev::LoginRevision),
            _ => batch.push(pair_event(s)),
        }
        for event in batch {
            // A second failure fails the next commit: let a start meet it.
            let failing = matches!(
                event,
                Ev::Answer { fail: 2, .. } | Ev::Close { fail: 2, .. }
            );
            events.push(event);
            if failing {
                events.push(Ev::Start { stale: false });
            }
        }
    }
    events
}

fn first_line(error: &str) -> &str {
    error.lines().next().unwrap_or_default()
}

// Keeps only removals that still fail with the original kind of divergence.
fn shrink(mut events: Vec<Ev>) -> Vec<Ev> {
    let original = run(&events).expect_err("a failing sequence");
    let kind = first_line(&original);
    loop {
        let mut changed = false;
        let mut i = 0;
        while i < events.len() {
            let mut candidate = events.clone();
            candidate.remove(i);
            if run(&candidate).is_err_and(|e| first_line(&e) == kind) {
                events = candidate;
                changed = true;
            } else {
                i += 1;
            }
        }
        if !changed {
            return events;
        }
    }
}

// At least 10,000 generated sequences per run, from a fixed base so a
// failure replays. The core reads no environment: change these to sweep.
const SEQUENCES: u64 = 10_000;
const BASE: u64 = 0x0578_0595;

#[test]
fn guard_decision_matches_the_model_over_generated_sequences() {
    let mut stats = Stats::default();
    for k in 0..SEQUENCES {
        let mut seed = mix(BASE.wrapping_add(k));
        let events = generate(&mut seed);
        if let Err(error) = run_with(&events, &mut stats) {
            let minimal = shrink(events);
            panic!(
                "sequence {k} (base {BASE:#x}) diverged: {error}\nshrunk to {} events: {}\nshrunk sequence: {minimal:?}",
                minimal.len(),
                run(&minimal).unwrap_err()
            );
        }
    }
    assert_eq!(stats.sequences, SEQUENCES);
    assert!(stats.events >= 8 * SEQUENCES);
    assert_eq!(
        stats.dispatch + stats.blocked + stats.other,
        stats.starts.len() as u64
    );
    // Every dimension the decision depends on is exercised in each run.
    let holds = |reason| stats.holds.get(reason).copied().unwrap_or(0);
    for (what, seen) in [
        ("dispatches", stats.dispatch),
        ("live-barrier holds", stats.blocked),
        ("two-window dispatches", stats.two_window_dispatch),
        ("measured-margin dispatches", stats.measured_dispatch),
        ("known-epoch crossings", stats.known_crossings),
        ("unknown-epoch crossings", stats.unknown_crossings),
        ("crossings naming no window", stats.nameless_crossings),
        ("unknown epochs bounded by a later reset", stats.bounded),
        (
            "resets equal to their observation",
            stats.reset_at_observation,
        ),
        ("readings from the future", stats.future_readings),
        ("cleared crossings", stats.cleared),
        ("out-of-order answers", stats.superseded),
        ("held failed writes", stats.failed),
        ("restarts", stats.restarts),
        ("profile changes", stats.profile_changes),
        ("retries after a crossing", stats.retries),
        ("margin holds", holds("margin")),
        ("superseded holds", holds("superseded")),
        ("omitted-window holds", holds("omitted")),
        ("missing-reset holds", holds("window not live")),
        ("threshold holds", holds("threshold")),
        ("profile holds", holds("profile")),
        ("revision holds", holds("revision")),
    ] {
        assert!(seen >= 10, "the generator exercised too few {what}: {seen}");
    }
}

// ---------------------------------------------------------------------------
// The earlier controller kept a login's report without a ledger. Two
// independent layers refuse to start on it, and each is proved alone.

fn legacy() -> super::Kept {
    serde_json::from_value(json!({
        "report":{"allow":true,"reason":"within-levers","singleUse":false,"validForSeconds":60,
            "observedAt":"2026-11-21T13:00:00Z",
            "source":{"client":client(),"method":"account/rateLimits/read"},
            "paidUsage":{"inUse":false,"possible":null,"resetsAt":null},"window":null},
        "invocation":"ask-0","keptAt":"2026-11-21T13:00:00Z","ended":null}))
    .unwrap()
}

#[test]
fn legacy_permission_ends_at_recovery_without_a_caller() {
    let kept = legacy();
    assert!(kept.end_at("2026-11-21T13:00:10Z").is_none());
    let live = Live {
        levers: &levers(90, 80),
        revision: Some(&json!(1)),
        agent: None,
    };
    let verdict = judge(Some(&kept), &live, "2026-11-21T13:00:10Z");
    assert_eq!(
        verdict.failure.as_deref(),
        Some("recovery requires a fresh included-usage check")
    );
}

#[test]
fn legacy_permission_needs_the_live_profile_for_a_caller() {
    let kept = legacy();
    let approved = agent(1);
    let live = Live {
        levers: &levers(90, 80),
        revision: Some(&json!(1)),
        agent: Some((&approved, Some(&approved))),
    };
    let verdict = judge(Some(&kept), &live, "2026-11-21T13:00:10Z");
    assert_eq!(
        verdict.failure.as_deref(),
        Some("the guard profile or its levers changed")
    );
}

// ---------------------------------------------------------------------------
// Fixed sequences. Each runs through both sides and also pins production's
// class at every start.

fn starts(events: &[Ev]) -> Vec<Class> {
    let mut stats = Stats::default();
    run_with(events, &mut stats).unwrap_or_else(|e| panic!("{e}"));
    stats.starts
}

fn read(ordinary: bool, windows: Vec<W>) -> Option<R> {
    Some(R {
        age: 0,
        ordinary: Some(ordinary),
        paid: false,
        windows,
    })
}

fn answer(read: Option<R>, allow: bool, reason: usize, window: Option<usize>, fail: u8) -> Ev {
    Ev::Answer {
        read,
        report: P {
            allow,
            reason,
            valid: 60,
            mismatch: false,
            window,
            paid: false,
        },
        answers: [(false, true); 4],
        fail,
    }
}

fn w0(at: At, used: u8) -> Vec<W> {
    vec![W { win: 0, at, used }]
}

fn denied(windows: Vec<W>, age: i64) -> Option<R> {
    Some(R {
        age,
        ordinary: Some(false),
        paid: false,
        windows,
    })
}

// Item 747: an unknown epoch holds until a known reset is observed. Each
// start may ask. A fresh reading after the crossing names the reset, which
// then holds without an ask, and only a read after it lifts.
#[test]
fn unknown_epoch_holds_until_a_known_reset_passes() {
    let events = [
        Ev::Ask,
        answer(denied(w0(At::Unknown, 100), 0), false, 3, None, 0),
        Ev::Start { stale: false },
        Ev::Tick(70),
        Ev::Ask,
        answer(read(true, w0(At::Current, 10)), true, 0, None, 0),
        Ev::Start { stale: false },
        Ev::Reset(0, 5),
        Ev::Ask,
        answer(read(true, w0(At::Current, 10)), true, 0, None, 0),
        Ev::Start { stale: false },
    ];
    assert_eq!(
        starts(&events),
        [Class::Other, Class::HoldNoAsk, Class::Dispatch]
    );
}

// No window's length lifts an unknown epoch: a later read with no reset
// leaves it unknown, however long the wait.
#[test]
fn unknown_epoch_never_lifts_by_elapsed_time() {
    let events = [
        Ev::Ask,
        answer(denied(w0(At::Unknown, 100), 0), false, 3, None, 0),
        Ev::Reset(0, 5),
        Ev::Reset(0, 5),
        Ev::Ask,
        answer(read(true, w0(At::Unknown, 10)), true, 0, None, 0),
        Ev::Start { stale: false },
    ];
    assert_eq!(starts(&events), [Class::Other]);
}

// A crossing that names no window has no reset to observe and holds without
// an ask.
#[test]
fn a_crossing_naming_no_window_keeps_holding() {
    let both = vec![
        W {
            win: 0,
            at: At::Current,
            used: 10,
        },
        W {
            win: 1,
            at: At::Current,
            used: 10,
        },
    ];
    let events = [
        Ev::Ask,
        answer(None, false, 3, None, 0),
        Ev::Reset(1, 5),
        Ev::Ask,
        answer(read(true, both), true, 0, None, 0),
        Ev::Start { stale: false },
    ];
    assert_eq!(starts(&events), [Class::HoldNoAsk]);
}

// Re-check 3, M1: a delayed close from the previous epoch with no reset
// meets the live barrier of a denial in the current epoch. The denial's
// reset still holds every start.
#[test]
fn a_delayed_unknown_close_keeps_a_live_crossing() {
    let events = [
        Ev::Reset(0, 30),
        Ev::Ask,
        answer(denied(w0(At::Current, 100), 0), false, 3, None, 0),
        Ev::Start { stale: false },
        Ev::Close {
            read: denied(w0(At::Unknown, 100), 60),
            fail: 0,
        },
        Ev::Start { stale: false },
        Ev::Tick(60),
        Ev::Ask,
        answer(read(true, w0(At::Current, 10)), true, 0, None, 0),
        Ev::Start { stale: false },
    ];
    assert_eq!(
        starts(&events),
        [Class::HoldNoAsk, Class::HoldNoAsk, Class::HoldNoAsk]
    );
}

// Re-check 3, M1: a known crossing in a later epoch meets an unknown-epoch
// barrier from an earlier one. The known reset holds.
#[test]
fn a_known_crossing_after_an_unknown_barrier_holds() {
    let events = [
        Ev::Ask,
        answer(denied(w0(At::Unknown, 100), 0), false, 3, None, 0),
        Ev::Start { stale: false },
        Ev::Reset(0, 30),
        Ev::Ask,
        answer(denied(w0(At::Current, 100), 0), false, 3, None, 0),
        Ev::Start { stale: false },
        Ev::Tick(60),
        Ev::Ask,
        answer(read(true, w0(At::Current, 10)), true, 0, None, 0),
        Ev::Start { stale: false },
    ];
    assert_eq!(
        starts(&events),
        [Class::Other, Class::HoldNoAsk, Class::HoldNoAsk]
    );
}

// Re-check 3, M1 through REC-007: the held unknown crossing and the live
// known barrier meet when the failed write lands.
#[test]
fn a_failed_unknown_close_keeps_a_live_crossing() {
    let events = [
        Ev::Reset(0, 30),
        Ev::Ask,
        answer(denied(w0(At::Current, 100), 0), false, 3, None, 0),
        Ev::Close {
            read: denied(w0(At::Unknown, 100), 60),
            fail: 1,
        },
        Ev::Start { stale: false },
        Ev::Tick(60),
        Ev::Ask,
        answer(read(true, w0(At::Current, 10)), true, 0, None, 0),
        Ev::Start { stale: false },
    ];
    assert_eq!(starts(&events), [Class::HoldNoAsk, Class::HoldNoAsk]);
}

// Re-check 3, S3: a read reporting the next epoch's reset (a window that has
// not begun yet) bounds an unknown epoch by that later reset. It holds.
#[test]
fn a_reset_reported_a_period_late_holds_longer() {
    let events = [
        Ev::Ask,
        answer(denied(w0(At::Unknown, 100), 0), false, 3, None, 0),
        Ev::Tick(60),
        Ev::Ask,
        answer(read(true, w0(At::Next, 10)), true, 0, None, 0),
        Ev::Start { stale: false },
    ];
    assert_eq!(starts(&events), [Class::HoldNoAsk]);
}

// Item 747: a barrier merge is a lattice join. Every arrival order of the
// same windows gives one barrier, which never lowers any input's crossing,
// reset or report of a reset. Equal instants are spelled two ways.
#[test]
fn barrier_merge_is_a_join_in_any_order() {
    let entry = |reset: Option<&str>, seen: &str| {
        json!({"id":IDS[0],"resetsAt":reset,"observedAt":seen,
            "knownAt":reset.map(|_| seen)})
    };
    let inputs = [
        entry(None, "2026-11-21T13:02:01Z"),
        entry(Some("2026-11-22T00:00:00Z"), "2026-11-21T19:30:05Z"),
        entry(Some("2026-11-21T19:00:00Z"), "2026-11-21T14:00:05Z"),
        entry(None, "2026-11-21T19:30:05+00:00"),
        json!({"id":IDS[0],"resetsAt":"2026-11-22T00:00:00+00:00",
            "observedAt":"2026-11-21T13:00:00Z","knownAt":"2026-11-21T19:30:05Z"}),
    ];
    let key = |v: &Value| seconds(v);
    let mut outcomes = Vec::new();
    let mut order: Vec<usize> = (0..inputs.len()).collect();
    // Every permutation (Heap's algorithm).
    let mut c = vec![0; order.len()];
    let mut i = 0;
    let mut run = |order: &[usize]| {
        let mut required = Vec::new();
        for &k in order {
            merge(&mut required, inputs[k].clone());
        }
        assert_eq!(required.len(), 1, "{required:?}");
        let joined = required.pop().unwrap();
        for input in &inputs {
            for field in ["resetsAt", "observedAt", "knownAt"] {
                assert!(
                    key(&joined[field]) >= key(&input[field]),
                    "{field} lowered: {joined} below {input}"
                );
            }
        }
        outcomes.push(joined);
    };
    run(&order);
    while i < order.len() {
        if c[i] < i {
            order.swap(if i % 2 == 0 { 0 } else { c[i] }, i);
            run(&order);
            c[i] += 1;
            i = 0;
        } else {
            c[i] = 0;
            i += 1;
        }
    }
    assert_eq!(outcomes.len(), 120);
    assert!(outcomes.windows(2).all(|p| p[0] == p[1]), "{outcomes:?}");
}

// A rejected trial cannot clear a barrier, even when its own report records a
// new crossing in another window. Once that one's reset passes, the earlier
// window's known epoch is still among those the hook is told.
#[test]
fn failed_answer_keeps_an_earlier_barrier() {
    let both = |used| {
        vec![
            W {
                win: 0,
                at: At::Current,
                used,
            },
            W {
                win: 1,
                at: At::Current,
                used,
            },
        ]
    };
    let events = [
        Ev::Ask,
        answer(
            read(
                false,
                vec![W {
                    win: 1,
                    at: At::Current,
                    used: 100,
                }],
            ),
            false,
            3,
            None,
            0,
        ),
        Ev::Reset(1, 5),
        Ev::Ask,
        answer(read(true, both(10)), true, 3, Some(0), 1),
        Ev::Start { stale: false },
        Ev::Reset(0, 5),
        Ev::Start { stale: false },
    ];
    assert_eq!(starts(&events), [Class::HoldNoAsk, Class::Other]);
}

// A window whose epoch was known becomes unknown again when a later crossing
// with no reset arrives (here from a superseded reading observed in the
// future). A fresh read made before that crossing cannot lift it, neither on
// the old reset nor because its window (reported a period late) seems to
// begin after the crossing: only a reset reported at or after the latest
// crossing counts.
#[test]
fn a_later_unknown_crossing_reopens_a_known_epoch() {
    let events = [
        Ev::Ask,
        answer(denied(w0(At::Current, 100), 0), false, 3, None, 0),
        Ev::Reset(0, 5),
        Ev::Ask,
        Ev::Close {
            read: read(true, w0(At::Unknown, 10)),
            fail: 0,
        },
        answer(denied(w0(At::Unknown, 100), -20), false, 3, None, 0),
        Ev::Tick(1),
        Ev::Ask,
        answer(read(true, w0(At::Next, 10)), true, 0, None, 0),
        Ev::Start { stale: false },
    ];
    assert_eq!(starts(&events), [Class::Other]);
}

// The hook's `crossing` input carries only known epochs. An unknown one still
// lets the controller ask, so that a reading can report its reset. A window
// whose latest crossing came after its last known reset is unknown again. A
// crossing that names no window holds without an ask.
#[test]
fn the_hook_learns_only_known_epochs() {
    let verdict = |windows: Value| {
        let mut m = Margins::default();
        m.ledger.crossing = Some(
            json!({"invocation":"turn","observedAt":"2026-11-21T13:00:00Z",
            "reason":"included-spent","windows":windows}),
        );
        let kept = Kept {
            report: Value::Null,
            invocation: "ask".into(),
            kept_at: "2026-11-21T13:00:00Z".into(),
            ended: None,
            after_single_use: None,
            margins: Some(m),
        };
        let approved = agent(1);
        let live = Live {
            levers: &levers(90, 80),
            revision: Some(&json!(1)),
            agent: Some((&approved, Some(&approved))),
        };
        judge(Some(&kept), &live, "2026-11-21T15:00:00Z")
    };
    let ask = |windows: Value| {
        let verdict = verdict(windows);
        assert!(verdict.crossed && verdict.retry, "{:?}", verdict.failure);
        verdict.reset
    };
    let known = json!({"id":IDS[0],"resetsAt":"2026-11-21T14:00:00Z",
        "observedAt":"2026-11-21T13:00:00Z","knownAt":"2026-11-21T13:00:00Z"});
    let unknown = json!({"id":IDS[1],"resetsAt":null,"observedAt":"2026-11-21T13:00:00Z",
        "knownAt":null});
    let again = json!({"id":IDS[1],"resetsAt":"2026-11-21T14:00:00Z",
        "observedAt":"2026-11-21T13:30:00Z","knownAt":"2026-11-21T13:00:00Z"});
    let nameless = json!({"id":null,"resetsAt":null,"observedAt":"2026-11-21T13:00:00Z"});
    assert_eq!(
        ask(json!([known, unknown])),
        Some(json!({"windows":[{"id":IDS[0],"resetsAt":"2026-11-21T14:00:00Z"}]}))
    );
    assert_eq!(ask(json!([unknown])), None);
    assert_eq!(ask(json!([again])), None);
    let held = verdict(json!([known, nameless]));
    assert!(held.crossed && !held.retry && held.reset.is_none());
    assert_eq!(
        held.failure.as_deref(),
        Some("the client denied ordinary usage")
    );
}

// Retention keeps each window's live epochs with their newest reading and the
// crossings of live or unknown epochs, however long the history.
#[test]
fn ledger_retention_is_bounded() {
    let mut world = World::new();
    let mut prod = Prod::new();
    for i in 0..400 {
        let time = clock(world.now);
        prod.ask(&time);
        let windows = vec![
            W {
                win: 0,
                at: At::Current,
                used: 10,
            },
            W {
                win: 1,
                at: if i % 11 == 0 {
                    At::Unknown
                } else {
                    At::Current
                },
                used: 10,
            },
        ];
        let r = world.read(&R {
            age: 0,
            ordinary: Some(i % 7 != 0),
            paid: false,
            windows,
        });
        let report = P {
            allow: true,
            reason: 0,
            valid: 60,
            mismatch: false,
            window: None,
            paid: false,
        };
        let verdict = Verdict::new(&report, Some(&r), world.now);
        prod.reply(&verdict, &[(false, true); 4], Some(&r), 0, &time);
        world.advance(900);
    }
    let ledger = &prod.state.guard_reports[LOGIN]
        .margins
        .as_ref()
        .unwrap()
        .ledger;
    for (id, epochs) in &ledger.observations {
        assert!(epochs.len() <= 2, "{id}: {} epochs kept", epochs.len());
        assert!(epochs.values().all(|samples| samples.len() == 1), "{id}");
    }
    assert!(
        ledger.crossings.len() <= 3,
        "{} crossing epochs",
        ledger.crossings.len()
    );
    assert!(ledger.crossings.values().all(|e| e.len() <= CROSSINGS_KEPT));
}

// Shrunk counterexamples from the generator, kept as regressions.

fn w(win: usize, at: At, used: u8) -> W {
    W { win, at, used }
}

fn rd(age: i64, ordinary: bool, windows: Vec<W>) -> Option<R> {
    Some(R {
        age,
        ordinary: Some(ordinary),
        paid: false,
        windows,
    })
}

// An answer with a full report: (allow, reason, validity, window, paid),
// the rows' answers and the write's failures.
fn full(
    read: Option<R>,
    (allow, reason, valid, window, paid): (bool, usize, i64, Option<usize>, bool),
    answers: [(bool, bool); 4],
    fail: u8,
) -> Ev {
    Ev::Answer {
        read,
        report: P {
            allow,
            reason,
            valid,
            mismatch: false,
            window,
            paid,
        },
        answers,
        fail,
    }
}

const TRUTHFUL: [(bool, bool); 4] = [(false, true); 4];

// Re-check 3, M2: the four sequences of the committed generator (base
// 0x05780595, k = 1081, 1394, 1868 and 5984) that dispatched inside a
// crossed epoch the merge had lost, shrunk.

// k = 1081: a paid report on a reading whose weekly reset is unknown,
// after a denial that recorded the weekly window's reset a period late.
#[test]
fn regression_k1081_paid_report_after_a_late_weekly_reset() {
    let events = [
        Ev::Ask,
        full(
            rd(0, false, vec![w(0, At::Current, 92), w(1, At::Next, 57)]),
            (true, 1, 29, None, false),
            [(false, true), (false, false), (false, true), (false, true)],
            0,
        ),
        Ev::Ask,
        full(
            rd(31, true, vec![w(1, At::Unknown, 44), w(0, At::Current, 49)]),
            (true, 1, 60, Some(0), true),
            TRUTHFUL,
            0,
        ),
        Ev::Reset(1, 31),
        Ev::Ask,
        full(
            rd(0, true, vec![w(0, At::Current, 50), w(1, At::Current, 41)]),
            (true, 0, 60, Some(1), false),
            TRUTHFUL,
            0,
        ),
        Ev::Start { stale: false },
    ];
    assert_eq!(starts(&events), [Class::HoldNoAsk]);
}

// k = 1394: a paid-use report borrows the 300-minute window's live epoch
// (reset 16:00) after a denial left that window's epoch unknown.
#[test]
fn regression_k1394_borrowed_epoch_after_an_unknown_one() {
    let events = [
        Ev::Ask,
        full(
            rd(
                0,
                false,
                vec![w(1, At::Current, 27), w(0, At::Past(617), 8)],
            ),
            (true, 0, 60, Some(0), false),
            [(false, true), (false, true), (false, true), (false, false)],
            0,
        ),
        Ev::Reset(1, 50),
        Ev::Ask,
        full(
            rd(
                0,
                true,
                vec![w(0, At::Current, 43), w(1, At::Past(368), 11)],
            ),
            (true, 5, 60, None, false),
            [(false, false), (false, true), (true, true), (false, true)],
            0,
        ),
        Ev::Ask,
        full(
            rd(0, true, vec![w(1, At::Current, 76), w(0, At::Current, 21)]),
            (true, 0, 60, Some(0), false),
            TRUTHFUL,
            0,
        ),
        Ev::Start { stale: false },
    ];
    assert_eq!(starts(&events), [Class::HoldNoAsk]);
}

// k = 1868: a failed denial write leaves the weekly epoch unknown; a later
// report recording the weekly reset met that barrier.
#[test]
fn regression_k1868_known_report_after_a_failed_unknown_denial() {
    let events = [
        Ev::Ask,
        full(
            rd(0, false, vec![w(1, At::Unknown, 32), w(0, At::Current, 31)]),
            (true, 0, 60, Some(0), false),
            [(false, true), (false, false), (false, true), (false, true)],
            1,
        ),
        Ev::Reset(1, 113),
        Ev::Ask,
        full(
            rd(
                0,
                true,
                vec![w(0, At::Past(322), 37), w(1, At::Current, 56)],
            ),
            (true, 3, 60, Some(1), false),
            [(false, false), (false, false), (false, true), (true, true)],
            0,
        ),
        Ev::Tick(46),
        Ev::Ask,
        full(
            rd(44, true, vec![w(1, At::Current, 56), w(0, At::Current, 43)]),
            (true, 0, 10, None, false),
            TRUTHFUL,
            0,
        ),
        Ev::Start { stale: false },
    ];
    assert_eq!(starts(&events), [Class::HoldNoAsk]);
}

// k = 5984: held writes (one failure, then two) carry a paid report and an
// unknown weekly epoch into a barrier with a known 300-minute reset.
#[test]
fn regression_k5984_held_paid_reports_keep_a_known_reset() {
    let events = [
        Ev::Ask,
        full(
            rd(0, true, vec![w(0, At::Past(347), 57)]),
            (true, 5, 60, Some(0), false),
            TRUTHFUL,
            1,
        ),
        Ev::Close {
            read: rd(0, true, vec![w(1, At::Current, 53), w(0, At::Next, 41)]),
            fail: 0,
        },
        Ev::Tick(359),
        Ev::Ask,
        full(
            rd(46, true, vec![w(1, At::Unknown, 48), w(0, At::Current, 6)]),
            (true, 5, 60, None, false),
            [(false, true), (true, true), (false, false), (false, true)],
            2,
        ),
        Ev::Start { stale: false },
        Ev::Ask,
        full(
            rd(38, true, vec![w(0, At::Next, 55), w(1, At::Current, 19)]),
            (true, 0, 60, None, false),
            [(true, false), (false, true), (false, true), (true, true)],
            0,
        ),
        Ev::Start { stale: false },
    ];
    assert_eq!(starts(&events), [Class::Other, Class::HoldNoAsk]);
}

// A turn started before the login's first ask closes reporting paid use. The
// crossing is recorded and the next start holds. This pins the ledger
// writer only: `limits::Report::record_end`, which derives `measured` for
// it, is pinned by `guard_tests::guard_close_before_any_ledger_records_its_crossing`.
#[test]
fn regression_a_close_before_any_ask_records_its_crossing() {
    let events = [
        Ev::Close {
            read: Some(R {
                age: 0,
                ordinary: Some(true),
                paid: true,
                windows: vec![
                    W {
                        win: 0,
                        at: At::Current,
                        used: 51,
                    },
                    W {
                        win: 1,
                        at: At::Prev,
                        used: 28,
                    },
                ],
            }),
            fail: 0,
        },
        Ev::Start { stale: false },
    ];
    assert_eq!(starts(&events), [Class::HoldNoAsk]);
}
