//! IFC-074 through IFC-077. One Reader per applied view. Keep its checkpoint
//! in the same transaction as the caller's effects, never in an SSE parser.
use crate::{
    Client, Error, Observation, Problem, Reply, exchange::body, operation::strict, transport::Wire,
};
use http_body_util::BodyExt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, sync::Arc, time::Duration};
use tokio::sync::watch;

mod sse;
#[cfg(test)]
mod tests;

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    Record,
    PendingAdded,
    PendingAnswered,
    MachineStatus,
    InstanceState,
    TurnStarted,
    TurnEnded,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Event {
    pub event_id: String,
    pub kind: Kind,
    pub change: Value,
}
impl Event {
    pub fn fingerprint(&self) -> [u8; 32] {
        Sha256::digest(serde_json::to_vec(self).expect("event has JSON values")).into()
    }
    fn valid(&self) -> bool {
        let text = |k: &str| self.change[k].as_str().is_some_and(|v| !v.is_empty());
        !self.event_id.is_empty()
            && self.change.is_object()
            && match self.kind {
                Kind::Record => text("record") && text("source") && text("time"),
                Kind::PendingAdded | Kind::PendingAnswered => text("action"),
                Kind::MachineStatus => text("machine"),
                Kind::InstanceState => {
                    text("object")
                        && text("instance")
                        && matches!(
                            self.change["state"].as_str(),
                            Some(
                                "starting" | "running" | "stopping" | "ended" | "unknown" | "lost"
                            )
                        )
                }
                Kind::TurnStarted | Kind::TurnEnded => {
                    text("agent")
                        && text("invocation")
                        && text("time")
                        && self.change["attempt"].as_u64().is_some_and(|v| v > 0)
                        && (self.kind == Kind::TurnStarted
                            || matches!(
                                self.change["state"].as_str(),
                                Some(
                                    "succeeded"
                                        | "failed"
                                        | "unknown"
                                        | "refused"
                                        | "unavailable"
                                        | "invalid"
                                        | "conflict"
                                        | "cancelled"
                                )
                            ))
                }
            }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Page {
    pub events: Vec<Event>,
    pub through: String,
    pub more: bool,
    pub older: Option<String>,
    pub gap: Option<Value>,
}

pub struct Feed {
    /// None selects the controller journal. Fleet names are never resolved here.
    pub fleet: Option<String>,
    pub filter: Vec<Kind>,
}
impl Feed {
    fn scope(&self) -> Value {
        let mut v = json!({"fleet":self.fleet});
        if !self.filter.is_empty() {
            v["filter"] = json!(self.filter);
        }
        v
    }
}
pub enum Window<'a> {
    Recent,
    Older(&'a str),
    After { cursor: &'a str, wait: u8 },
}

impl Client {
    pub async fn history(
        &self,
        feed: &Feed,
        window: Window<'_>,
        limit: u8,
    ) -> Result<Reply<Page>, Error> {
        let mut v = feed.scope();
        let mut forward = false;
        match window {
            Window::Recent => (),
            Window::Older(token) => v["older"] = json!(token),
            Window::After { cursor, wait } => {
                forward = true;
                v["after"] = json!(cursor);
                v["wait"] = json!(wait);
            }
        }
        v["limit"] = json!(limit);
        let (wire, response) = self.send_once(Wire::private("history", body(&v)?)).await?;
        response.interpret(&wire, |bytes| {
            if bytes.len() > 256 * 1024 {
                return None;
            }
            let page: Page = serde_json::from_value(strict(bytes)?).ok()?;
            (!page.through.is_empty()
                && page.events.len() <= usize::from(limit)
                && page.events.iter().all(Event::valid)
                && (!forward || page.older.is_none() && page.gap.is_none())
                && (forward || page.more == page.older.is_some()))
            .then_some(page)
        })
    }
}

/// A durable implementation checks the previous cursor again inside commit.
/// A failed transaction leaves all three (effects, fingerprints, cursor) intact.
pub trait Checkpoint {
    fn cursor(&self) -> Option<String>;
    fn seen(&self, id: &str) -> Option<[u8; 32]>;
    fn commit(
        &mut self,
        previous: Option<&str>,
        events: &[&Event],
        through: &str,
    ) -> Result<(), Error>;
}

#[derive(Clone, Default)]
pub struct Reader(Arc<watch::Sender<u64>>);
pub struct Session {
    // A session outlives the Reader handle that created it.
    owner: Reader,
    generation: watch::Receiver<u64>,
    number: u64,
}
impl Reader {
    /// Cancels the old response. A commit already in progress finishes first.
    pub fn take_over(&self) -> Session {
        let mut number = 0;
        self.0.send_modify(|n| {
            *n += 1;
            number = *n;
        });
        Session {
            owner: self.clone(),
            generation: self.0.subscribe(),
            number,
        }
    }
}

fn broken() -> Error {
    Error::Unread {
        check: "IFC-077: broken feed link or event. Catch up from the last committed cursor.",
    }
}
impl Session {
    /// Use the predecessor supplied to the request. For Older pass the live
    /// checkpoint and set backfill to keep it even after a newer page arrives.
    pub fn apply(
        &self,
        store: &mut impl Checkpoint,
        previous: Option<&str>,
        page: &Page,
        backfill: bool,
    ) -> Result<(), Error> {
        let current = self.generation.borrow();
        if *current != self.number {
            return Err(Error::Stale);
        }
        let saved = store.cursor();
        let mut batch = BTreeMap::new();
        let mut unseen = vec![];
        for event in &page.events {
            if !event.valid() {
                return Err(broken());
            }
            let id = event.event_id.as_str();
            let hash = event.fingerprint();
            match store.seen(id).or_else(|| batch.insert(id, hash)) {
                Some(known) if known != hash => return Err(broken()),
                Some(_) => (),
                None => unseen.push(event),
            }
        }
        if page.through.is_empty() {
            return Err(broken());
        }
        if !backfill && previous != saved.as_deref() {
            if !page.events.is_empty() && unseen.is_empty() {
                return Ok(());
            }
            return Err(broken());
        }
        let through = if backfill {
            saved.as_deref().ok_or_else(broken)?
        } else {
            &page.through
        };
        if !backfill && previous == Some(through) && !unseen.is_empty() {
            return Err(broken());
        }
        store.commit(saved.as_deref(), &unseen, through)
    }
}

pub enum End {
    Turn,
    /// Record the gap before resuming. A lost history cut has no safe cursor.
    Gap {
        cursor: Option<String>,
    },
    Stopped(Box<Problem>),
}

fn gap_cursor(gap: &Value) -> Result<Option<String>, Error> {
    let fields = gap.as_object().ok_or_else(broken)?;
    match fields.get("cursor") {
        Some(Value::String(cursor)) if !cursor.is_empty() => Ok(Some(cursor.clone())),
        None if gap["missing"] != "event" => Ok(None),
        _ => Err(broken()),
    }
}
enum Step {
    Retry(Option<Duration>),
    Stop(End),
    More,
}
impl Step {
    fn problem<T>(reply: Reply<T>) -> Result<Self, Error> {
        Ok(match reply.observation {
            Observation::Unavailable(p) if p.rule() == "IFC-076" => {
                let gap = p.extensions.get("gap").ok_or_else(broken)?;
                Self::Stop(End::Gap {
                    cursor: gap_cursor(gap)?,
                })
            }
            Observation::Unavailable(p) if p.rule() == "IFC-074" => {
                Self::Stop(End::Stopped(Box::new(p)))
            }
            Observation::Unavailable(p) => Self::Retry(
                p.retry_after
                    .and_then(|v| v.parse().ok())
                    .map(Duration::from_secs),
            ),
            Observation::Unauthenticated(p)
            | Observation::Frozen(p)
            | Observation::Paused(p)
            | Observation::Refused(p)
            | Observation::Conflict(p)
            | Observation::Invalid(p) => Self::Stop(End::Stopped(Box::new(p))),
            _ => return Err(broken()),
        })
    }
}

fn ended(page: &Page, turn: Option<&str>) -> bool {
    turn.is_some_and(|id| {
        page.events
            .iter()
            .any(|e| e.kind == Kind::TurnEnded && e.change["invocation"] == id)
    })
}

impl Session {
    async fn once(
        &self,
        client: &Client,
        feed: &Feed,
        store: &mut impl Checkpoint,
        turn: Option<&str>,
        poll: bool,
    ) -> Result<Step, Error> {
        let cursor = store.cursor().ok_or_else(broken)?;
        if poll {
            let reply = client
                .history(
                    feed,
                    Window::After {
                        cursor: &cursor,
                        wait: 30,
                    },
                    100,
                )
                .await?;
            let Observation::Succeeded(page) = reply.observation else {
                return Step::problem(reply);
            };
            self.apply(store, Some(&cursor), &page, false)?;
            return Ok(if ended(&page, turn) {
                Step::Stop(End::Turn)
            } else {
                Step::More
            });
        }
        let mut v = feed.scope();
        v["cursor"] = json!(cursor);
        let wire = Wire::private("stream", body(&v)?);
        let generation = self.generation.clone();
        let number = self.number;
        let (wire, response, stream) = client
            .send_body(
                wire,
                Arc::new(move || *generation.borrow() == number),
                Some(&cursor),
            )
            .await?;
        let Some(mut stream) = stream else {
            return Step::problem(response.interpret(&wire, |_| None::<()>)?);
        };
        let mut parser = sse::Parser::default();
        while let Ok(Some(Ok(frame))) =
            tokio::time::timeout(Duration::from_secs(45), stream.frame()).await
        {
            let bytes = frame.into_data().map_err(|_| broken())?;
            for byte in bytes {
                match parser.push(byte)? {
                    None => (),
                    Some(sse::Frame::Gap(cursor)) => return Ok(Step::Stop(End::Gap { cursor })),
                    Some(sse::Frame::End(resume)) => {
                        // An end is a repair instruction, never a checkpoint.
                        if store.cursor().as_deref() != Some(&resume) {
                            return Err(broken());
                        }
                        return Ok(Step::Retry(parser.retry));
                    }
                    Some(sse::Frame::Link(prev, page)) => {
                        self.apply(store, Some(&prev), &page, false)?;
                        if ended(&page, turn) {
                            return Ok(Step::Stop(End::Turn));
                        }
                    }
                }
            }
        }
        Ok(Step::Retry(parser.retry))
    }

    /// Follow from a committed page. Losing a stream switches to polling.
    /// Denials end the session. A fresh call is required after explicit thaw.
    pub async fn follow(
        mut self,
        client: &Client,
        feed: &Feed,
        store: &mut impl Checkpoint,
        turn: Option<&str>,
    ) -> Result<End, Error> {
        let mut stale = self.generation.clone();
        let mut poll = !cfg!(feature = "feed-http2");
        let mut delay = 100;
        loop {
            if *stale.borrow() != self.number {
                return Err(Error::Stale);
            }
            let step = tokio::select! {
                _=stale.changed()=>return Err(Error::Stale),
                result=self.once(client,feed,store,turn,poll)=>result
            };
            let retry = match step {
                Ok(Step::Stop(end)) => return Ok(end),
                Ok(Step::More) => {
                    delay = 100;
                    continue;
                }
                Ok(Step::Retry(wait)) => wait,
                Err(Error::Unavailable { .. }) => None,
                Err(e) => return Err(e),
            };
            // Renew only if no other route has already taken over.
            if !self.owner.0.send_if_modified(|n| {
                if *n != self.number {
                    return false;
                }
                *n += 1;
                true
            }) {
                return Err(Error::Stale);
            }
            self.number += 1;
            self.generation = self.owner.0.subscribe();
            stale = self.generation.clone();
            poll = true;
            let mut byte = [0u8];
            let _ = getrandom::fill(&mut byte);
            let backoff = Duration::from_millis(delay + delay * u64::from(byte[0]) / 512);
            tokio::select! {
                _=stale.changed()=>return Err(Error::Stale),
                _=tokio::time::sleep(backoff.max(retry.unwrap_or_default()))=>()
            }
            delay = (delay * 2).min(30_000);
        }
    }
}
