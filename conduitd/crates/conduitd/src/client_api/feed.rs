//! IFC-074 through IFC-078. History, follow and Agent reads use one scan.
use super::*;
use conduit_controller::{
    Context,
    access::Identity,
    feed::{Journal, View},
};
use release::{Fence, Released};
use ring::aead::{Aad, CHACHA20_POLY1305, LessSafeKey, Nonce, UnboundKey};
use std::{
    collections::HashMap,
    sync::{Mutex, Weak},
};

mod follow;
mod release;
pub(super) use follow::respond;

pub(crate) const INVALID: &str = "IFC-076: Send the cursor exactly as issued.";
pub(crate) const CONFLICT: &str = "IFC-076: Open a new history read for this scope.";
pub(crate) const GAP: &str =
    "IFC-076: Start a fresh history read. The missing range is no longer retained.";
const SHAPE: &str = "IFC-074: use one Fleet ID, kind filter and bounded page or poll";
const UNAVAILABLE: &str = "REC-007: cannot serve a protected read";
pub(crate) const TOO_LARGE: &str =
    "IFC-076: The next visible event exceeds the page size limit. Resume from the gap cursor.";
pub(crate) const STREAM_LIMIT: usize = 1024;
const LIMIT: usize = 100;
const BYTES: usize = 256 * 1024;
const FRAME: usize = 64 * 1024;

#[derive(Clone)]
pub(crate) struct Query {
    pub(crate) scope: String,
    kinds: BTreeSet<String>,
    limit: usize,
    pub(crate) wait: u64,
    after: Option<String>,
    older: Option<String>,
    stream: bool,
    index: Arc<Mutex<Index>>,
}

// Only offsets survive between pulls. Never cache visibility or a projection.
// Weak identity also prevents an allocation from being reused under our index.
#[derive(Default)]
struct Index {
    snapshot: Weak<State>,
    rows: Vec<usize>,
    records: HashMap<String, usize>,
}
impl Index {
    fn refresh(&mut self, s: &Arc<State>, scope: &str, journal: &Journal) -> Result<()> {
        let snapshot = Arc::downgrade(s);
        if self.snapshot.ptr_eq(&snapshot) {
            return Ok(());
        }
        let rows: Vec<_> = s
            .journal
            .iter()
            .enumerate()
            .filter_map(|(i, e)| (e.scope == scope).then_some(i))
            .collect();
        if journal.head.checked_sub(journal.floor) != Some(rows.len() as u64)
            || rows
                .iter()
                .enumerate()
                .any(|(n, &i)| s.journal[i].position != journal.floor + 1 + n as u64)
        {
            return Err(GAP.into());
        }
        let records = s
            .records
            .iter()
            .enumerate()
            .filter_map(|(i, r)| Some((r["id"].as_str()?.to_owned(), i)))
            .collect();
        *self = Self {
            snapshot,
            rows,
            records,
        };
        Ok(())
    }
}

pub(crate) fn scope(v: &Value) -> Result<&str> {
    match v.get("fleet") {
        Some(Value::Null) => Ok(""),
        Some(Value::String(s)) if !s.is_empty() && s.len() <= 256 => Ok(s),
        _ => Err(SHAPE.into()),
    }
}
impl Query {
    pub(crate) fn parse(v: &Value, stream: bool, last: Option<&str>) -> Result<Self> {
        let mut kinds = BTreeSet::new();
        if let Some(filter) = v.get("filter") {
            for k in filter.as_array().ok_or(SHAPE)? {
                match k.as_str() {
                    Some(
                        k @ ("pending-added" | "pending-answered" | "record" | "machine-status"
                        | "instance-state" | "turn-started" | "turn-ended"),
                    ) => {
                        kinds.insert(k.into());
                    }
                    _ => return Err(SHAPE.into()),
                }
            }
            if kinds.is_empty() {
                return Err(SHAPE.into());
            }
        }
        if v.as_object().ok_or(SHAPE)?.keys().any(|k| {
            !matches!(k.as_str(), "filter" | "fleet")
                && if stream {
                    k != "cursor"
                } else {
                    !matches!(k.as_str(), "after" | "older" | "wait" | "limit")
                }
        }) {
            return Err(SHAPE.into());
        }
        let text = |key: &str| {
            v.get(key)
                .map(|s| {
                    s.as_str()
                        .filter(|s| !s.is_empty() && s.len() <= 1024)
                        .map(String::from)
                        .ok_or(INVALID)
                })
                .transpose()
        };
        let after = text(if stream { "cursor" } else { "after" })?;
        let older = text("older")?;
        if stream && (last.is_none() || after.as_deref() != last)
            || !stream && last.is_some()
            || after.is_some() && older.is_some()
        {
            return Err(INVALID.into());
        }
        let number = |k: &str, n| v.get(k).map(|x| x.as_u64().ok_or(SHAPE)).unwrap_or(Ok(n));
        let wait = number("wait", 0)?;
        let limit = number("limit", LIMIT as u64)?;
        if wait > 30
            || (v.get("wait").is_some() && after.is_none())
            || !(1..=LIMIT as u64).contains(&limit)
        {
            return Err(SHAPE.into());
        }
        Ok(Self {
            scope: scope(v)?.to_owned(),
            kinds,
            limit: if stream { 1 } else { limit as usize },
            wait,
            after,
            older,
            stream,
            index: Arc::default(),
        })
    }
}

// Encrypted fixed-width fields prevent both counting and equality tests on
// hidden-only advances. A saved event identity detects a restored fork even
// if a replacement commit has already filled the old numeric position.
struct Cursors<'a> {
    key: LessSafeKey,
    controller: &'a str,
    view: [u8; 32],
    epoch: u64,
    journal: Journal,
    state: &'a State,
    index: std::sync::MutexGuard<'a, Index>,
}
impl<'a> Cursors<'a> {
    fn new(s: &'a Arc<State>, q: &'a Query) -> Result<Self> {
        let key = s.cursor_seal.as_ref().ok_or(UNAVAILABLE)?;
        let key =
            LessSafeKey::new(UnboundKey::new(&CHACHA20_POLY1305, &key.0).map_err(|_| UNAVAILABLE)?);
        let view = Sha256::digest(canonical(&(&q.scope, &q.kinds))?).into();
        let epoch = s
            .core_status()
            .and_then(|st| st["epoch"].as_u64())
            .unwrap_or(1);
        let journal = s.journals.get(&q.scope).cloned().unwrap_or(Journal {
            generation: epoch,
            ..Default::default()
        });
        let mut index = q.index.lock().map_err(|_| UNAVAILABLE)?;
        index.refresh(s, &q.scope, &journal)?;
        Ok(Self {
            key,
            controller: &s.trust.active()?.controller,
            view,
            epoch,
            journal,
            state: s,
            index,
        })
    }
    fn anchor(&self, pos: u64) -> Result<[u8; 32]> {
        let index = pos.checked_sub(self.journal.floor).ok_or(GAP)?;
        let id = if index == 0 {
            &self.journal.boundary
        } else {
            &self.state.journal[*self.index.rows.get(index as usize - 1).ok_or(GAP)?].id
        };
        Ok(Sha256::new()
            .chain_update(self.epoch.to_be_bytes())
            .chain_update(id)
            .finalize()
            .into())
    }
    fn seal(&self, pos: u64, pinned: Option<&str>) -> Result<String> {
        let mut nonce = [0; 12];
        getrandom::fill(&mut nonce).map_err(|_| UNAVAILABLE)?;
        let mut bytes = self.view.to_vec();
        bytes.extend(self.journal.generation.to_be_bytes());
        bytes.extend(pos.to_be_bytes());
        bytes.extend(self.anchor(pos)?);
        if let Some(cut) = pinned {
            bytes.extend(self.journal.floor.to_be_bytes());
            bytes.extend(cut.as_bytes());
        }
        self.key
            .seal_in_place_append_tag(
                Nonce::assume_unique_for_key(nonce),
                Aad::from(self.controller.as_bytes()),
                &mut bytes,
            )
            .map_err(|_| UNAVAILABLE)?;
        Ok(B64.encode([nonce.as_slice(), &bytes].concat()))
    }
    fn open(&self, token: &str, older: bool) -> Result<(u64, Option<String>)> {
        let mut raw = B64.decode(token).map_err(|_| INVALID)?;
        if raw.len() < 28 {
            return Err(INVALID.into());
        }
        let (nonce, body) = raw.split_at_mut(12);
        let bytes = self
            .key
            .open_in_place(
                Nonce::try_assume_unique_for_key(nonce).map_err(|_| INVALID)?,
                Aad::from(self.controller.as_bytes()),
                body,
            )
            .map_err(|_| INVALID)?;
        if bytes.len() < 80 {
            return Err(INVALID.into());
        }
        if bytes[..32] != self.view || (bytes.len() > 80) != older {
            return Err(CONFLICT.into());
        }
        let read = |i: usize| u64::from_be_bytes(bytes[i..i + 8].try_into().unwrap());
        let pos = read(40);
        if read(32) != self.journal.generation || bytes[48..80] != self.anchor(pos)? {
            return Err(GAP.into());
        }
        if !older {
            return Ok((pos, None));
        }
        if bytes.len() <= 88 || read(80) != self.journal.floor {
            return Err(GAP.into());
        }
        let through = std::str::from_utf8(&bytes[88..]).map_err(|_| INVALID)?;
        self.open(through, false)?;
        Ok((pos, Some(through.into())))
    }
}

// One reply for both the record and the adapter. Never reseal a cursor
// or reconstruct a gap after the decision.
pub(crate) type Reply<T = Value> = std::result::Result<T, Problem>;

#[derive(Clone, Debug)]
pub(crate) struct Problem {
    pub(crate) message: String,
    pub(crate) gap: Option<Value>,
}

impl Problem {
    fn new(message: String) -> Self {
        let gap = (message == GAP).then(|| json!({"from":"after-cursor","to":"retained-boundary"}));
        Self { message, gap }
    }

    // Only fixed public diagnostics may cross the MCP boundary.
    fn agent(why: String) -> Self {
        match why.as_str() {
            INVALID | CONFLICT | SHAPE | GAP | TOO_LARGE => Self::new(why),
            _ if why.starts_with("ACC-001:") => Self::new(why),
            _ => Self::new(UNAVAILABLE.into()),
        }
    }

    pub(crate) fn classification(&self) -> (&str, &'static str) {
        let (_, rule, reason) = http::ResponseBody::classification(&self.message);
        (rule, reason)
    }
}

fn permission(s: &mut State, batch: &mut Batch, now: Time, mut data: Value) -> Result<()> {
    data["permitted"] = json!(true);
    audit::event(s, batch, now, "access-decision", data)
}

// REC-001, REC-003. Record the exact result before releasing it. A wait
// or a wake with no delivery is not itself a read result.
fn record_read<T>(
    s: &mut State,
    batch: &mut Batch,
    now: Time,
    mut data: Value,
    reply: &Reply<T>,
) -> Result<()> {
    match reply {
        Ok(_) => {
            data["decision"] = json!("allow");
            data["outcome"] = json!("succeeded");
        }
        Err(problem) => {
            let (rule, reason) = problem.classification();
            data["reason"] = json!(reason);
            data["ruleId"] = json!(rule);
            if let Some(gap) = &problem.gap {
                data["permitted"] = json!(true);
                data["gap"] = gap.clone();
            } else {
                data["decision"] = json!("deny");
                if reason == "refused" {
                    data["refusalTier"] = json!(1);
                }
            }
        }
    }
    audit::event(s, batch, now, "feed-read", data)
}

fn client_read(who: &Principal, stream: bool) -> Value {
    json!({"interface":who.interface(),"client":who.client(),
        "exchange":if stream {"stream"} else {"history"},
        "ruleId":if stream {"IFC-075"} else {"IFC-074"}})
}

fn record_follow(shell: &crate::Shell, data: Value, replies: &[Reply]) -> Result<()> {
    let mut locked = shell.writer.lock().map_err(|_| UNAVAILABLE)?;
    if !locked.held_records.is_empty() || shell.outcome_unknown.is_cancelled() {
        return Err(UNAVAILABLE.into());
    }
    Writer::new(&mut locked, Publisher::Shell(shell)).commit_update(
        Update::FeedResults,
        None,
        |trial, _, _| {
            replies.iter().try_for_each(|reply| {
                record_read(
                    &mut trial.state,
                    &mut trial.feed,
                    Utc::now(),
                    data.clone(),
                    reply,
                )
            })
        },
    )
}

pub(crate) struct Scan {
    pub(crate) delivery: Reply,
    released: Vec<Released>,
}

impl Query {
    pub(crate) fn scan(
        &self,
        s: &Arc<State>,
        ctx: &Context,
        id: &Identity,
        route: Option<&str>,
        now: Time,
    ) -> Result<Scan> {
        let at = timestamp(now);
        let view = View::new(s, ctx, id, &at, &self.scope, route)?;
        let cursors = Cursors::new(s, self)?;
        let head = cursors.journal.head;
        let forward = self.after.is_some();
        let (bound, pinned) = if let Some(token) = &self.after {
            cursors.open(token, false)?
        } else if let Some(token) = &self.older {
            cursors.open(token, true)?
        } else {
            (head, None)
        };
        let offset = (bound - cursors.journal.floor) as usize;
        let mut events = vec![];
        let mut released = vec![];
        let mut size = 2048;
        let mut more = false;
        let mut end = head;
        let mut first = head;
        let rows: Box<dyn Iterator<Item = &usize> + '_> = if forward {
            Box::new(cursors.index.rows[offset..].iter())
        } else {
            Box::new(cursors.index.rows[..offset].iter().rev())
        };
        for &row in rows {
            let e = &s.journal[row];
            if !self.kinds.is_empty() && !self.kinds.contains(&e.kind) {
                continue;
            }
            let record = e.change["record"]
                .as_str()
                .and_then(|id| cursors.index.records.get(id).copied());
            let Some(event) = view.project(e, record) else {
                continue;
            };
            let bytes = canonical(&event)?;
            // The existence of a visible lookahead row is itself protected.
            released.push(Released {
                row,
                record,
                position: e.position,
                hash: digest(&bytes),
            });
            size += bytes.len() + 1;
            if events.len() == self.limit || size > BYTES {
                if events.is_empty() {
                    // Only this visible event is unservable. Keep it in the
                    // release fence and never advance past a later match.
                    let cursor = cursors.seal(e.position, None)?;
                    let mut gap = json!({"missing":"event","cursor":cursor});
                    if !forward {
                        // Backfill moves the other way and keeps its live cut.
                        let cut = pinned.as_deref().unwrap_or(&cursor);
                        gap["older"] = json!(cursors.seal(e.position - 1, Some(cut))?);
                    }
                    return Ok(Scan {
                        delivery: Err(Problem {
                            message: TOO_LARGE.into(),
                            gap: Some(gap),
                        }),
                        released,
                    });
                }
                if forward {
                    end = e.position - 1;
                }
                more = true;
                break;
            }
            first = e.position;
            events.push(event);
            if self.stream {
                // No lookahead or more flag on the wire.
                end = e.position;
                break;
            }
        }
        if !forward {
            events.reverse()
        }
        let through = match pinned {
            Some(t) => t,
            None => cursors.seal(end, None)?,
        };
        let mut value = json!({"events":events,"through":through,"more":more});
        if !forward && more {
            value["older"] = json!(cursors.seal(first - 1, Some(&through))?);
        }
        if !forward && cursors.journal.floor > 0 {
            value["gap"] = json!({"missing":"prefix"});
        }
        Ok(Scan {
            delivery: Ok(value),
            released,
        })
    }
}

#[derive(Clone)]
pub(super) struct Open {
    query: Query,
    pub(super) fence: Fence,
    _slot: Arc<tokio::sync::OwnedSemaphorePermit>,
}

pub(crate) fn slot(
    store: &mut Store,
    owner: &str,
) -> Result<Arc<tokio::sync::OwnedSemaphorePermit>> {
    store.readers.retain(|_, v| v.strong_count() > 0);
    let readers = store.readers.entry(owner.to_owned()).or_default();
    let group = readers.upgrade().unwrap_or_else(|| {
        let group = Arc::new(tokio::sync::Semaphore::new(4));
        *readers = Arc::downgrade(&group);
        group
    });
    group
        .try_acquire_owned()
        .map(Arc::new)
        .map_err(|_| "ACC-037: four active readers. Close a reader and try again.".into())
}

impl Writer<'_> {
    pub(super) fn feed_reply(
        &mut self,
        who: Option<&Principal>,
        stream: bool,
        now: Time,
        opened: Result<(Scan, Open)>,
    ) -> Result<(Reply, Option<Open>)> {
        let data = match who {
            Some(who) => client_read(who, stream),
            None => json!({"identityStatus":"not-established",
                "exchange":if stream {"stream"} else {"history"}}),
        };
        let (reply, open) = match opened {
            Ok((page, open)) => {
                if page.delivery.is_ok() && (stream || open.query.wait > 0) {
                    // The registered reader will decide the actual result.
                    self.update_with_feed(|s, batch| permission(s, batch, now, data))?;
                    return Ok((page.delivery, Some(open)));
                }
                open.fence.include(page.released)?;
                (page.delivery, Some(open))
            }
            Err(why) => (Err(Problem::new(why)), None),
        };
        self.update_with_feed(|s, batch| record_read(s, batch, now, data, &reply))?;
        Ok((reply, open))
    }

    pub(super) fn open_feed(
        &mut self,
        ctx: &Context,
        who: &Principal,
        input: &Value,
        parts: &axum::http::request::Parts,
        now: Time,
    ) -> Result<(Scan, Open)> {
        let stream = parts.uri.path() == "/client/stream";
        let state = self.store.snapshot()?;
        let id = dispatch::identity(&state, who)?;
        View::new(&state, ctx, &id, &timestamp(now), scope(input)?, None)?;
        let last = parts
            .headers
            .get("last-event-id")
            .map(|v| v.to_str().map_err(|_| INVALID))
            .transpose()?;
        let query = Query::parse(input, stream, last)?;
        if stream && parts.version != axum::http::Version::HTTP_2 {
            return Err(SHAPE.into());
        }
        let slot = slot(&mut self.store, who.client())?;
        let page = query.scan(&state, ctx, &id, None, now)?;
        let fence = Fence::new(&query.scope, &self.store);
        Ok((
            page,
            Open {
                query,
                fence,
                _slot: slot,
            },
        ))
    }
}

/// An Agent's own named Conduit is pinned for the life of this read.
/// Keep the grant check on every dispatch and on the final MCP response.
#[derive(Clone)]
pub(crate) struct Agent {
    identity: Identity,
    name: String,
    grant: String,
    query: Query,
    initial: Option<Reply>,
    fence: Fence,
    remaining: usize,
    _slot: Arc<tokio::sync::OwnedSemaphorePermit>,
}
impl Agent {
    pub(crate) fn open(
        shell: &crate::Shell,
        agent: &str,
        local: &str,
        input: &Value,
        listen: bool,
    ) -> Reply<Self> {
        let now = Utc::now();
        let unavailable = || Problem::new(UNAVAILABLE.into());
        let mut locked = shell.writer.lock().map_err(|_| unavailable())?;
        if !locked.held_records.is_empty() || shell.outcome_unknown.is_cancelled() {
            return Err(unavailable());
        }
        let state = locked.store.snapshot().map_err(Problem::agent)?;
        let identity = Identity::Object {
            id: agent.into(),
            client: None,
        };
        let mut data =
            json!({"caller":agent,"consumer":agent,"exchange":"history","ruleId":"IFC-078"});
        let result = (|| {
            if state.stop.is_some() {
                return Err("OPS-037: controller stopping".into());
            }
            let fleet = scope(input)?;
            let at = timestamp(now);
            let grant = View::new(&state, &shell.context, &identity, &at, fleet, Some(local))?
                .grant
                .ok_or(UNAVAILABLE)?
                .to_owned();
            data["conduit"] = json!(grant);
            data["target"] = json!(fleet);
            let query = Query::parse(input, false, None)?;
            let mut reader = Self {
                identity,
                name: local.into(),
                fence: Fence::new(&query.scope, &locked.store),
                remaining: STREAM_LIMIT,
                query,
                initial: None,
                grant,
                _slot: slot(&mut locked.store, agent)?,
            };
            let page =
                reader
                    .query
                    .scan(&state, &shell.context, &reader.identity, Some(local), now)?;
            if listen {
                let Ok(value) = &page.delivery else {
                    return Err(TOO_LARGE.into());
                };
                reader.query.after = value["through"].as_str().map(String::from);
            } else if reader.query.wait == 0 || !page.released.is_empty() {
                // Sealing the same position twice gives different cursors.
                // Fence, record and return this exact delivery.
                reader.fence.include(page.released)?;
                reader.initial = Some(page.delivery);
            }
            Ok::<_, String>(reader)
        })()
        .map_err(Problem::agent);
        drop(state);
        Writer::new(&mut locked, Publisher::Shell(shell))
            .update_with_feed(|s, batch| match &result {
                Ok(a) if !listen => match &a.initial {
                    Some(reply) => record_read(s, batch, now, data, reply),
                    None => permission(s, batch, now, data),
                },
                _ => record_read(s, batch, now, data, &result),
            })
            .map_err(Problem::agent)?;
        result
    }

    fn read_data(&self) -> Result<Value> {
        let Identity::Object { id, .. } = &self.identity else {
            return Err(UNAVAILABLE.into());
        };
        Ok(
            json!({"caller":id,"consumer":id,"ruleId":"IFC-078","exchange":"history",
            "conduit":self.grant,"target":self.query.scope}),
        )
    }
    pub(crate) fn check(&self, state: &State, ctx: &Context) -> Result<()> {
        let at = timestamp(Utc::now());
        if state.stop.is_some() {
            return Err("OPS-037: controller stopping".into());
        }
        let view = View::new(
            state,
            ctx,
            &self.identity,
            &at,
            &self.query.scope,
            Some(&self.name),
        )?;
        if view.grant != Some(&self.grant) {
            return Err("ACC-001: the original Fleet grant is closed".into());
        }
        self.fence.check_items(state, &view)
    }

    pub(crate) fn hint_end(&self) -> Option<&str> {
        (self.remaining == 0)
            .then_some(self.query.after.as_deref())
            .flatten()
    }

    pub(crate) fn track_hint(&self, bytes: axum::body::Bytes) -> Result<axum::body::Bytes> {
        self.fence.track(bytes)
    }

    pub(super) fn flushed(&self) {
        self.fence.flushed();
    }

    pub(crate) async fn read(&mut self, shell: &crate::Shell, hint: bool) -> Reply {
        if let Some(reply) = self.initial.take() {
            return reply;
        }
        let reply = self
            .wait(shell, hint)
            .await
            .unwrap_or_else(|why| Err(Problem::agent(why)));
        if !hint {
            record_follow(
                shell,
                self.read_data().map_err(Problem::agent)?,
                std::slice::from_ref(&reply),
            )
            .map_err(Problem::agent)?;
        }
        reply
    }

    async fn wait(&mut self, shell: &crate::Shell, hint: bool) -> Result<Reply> {
        if hint {
            self.fence.wait().await?;
            self.query.limit = self.remaining.min(LIMIT);
        }
        let mut changes = shell
            .writer
            .lock()
            .map_err(|_| UNAVAILABLE)?
            .store
            .publications
            .subscribe();
        let deadline = tokio::time::Instant::now()
            + std::time::Duration::from_secs(if hint { 1 } else { self.query.wait });
        loop {
            changes.borrow_and_update();
            let s = shell.state()?;
            self.check(&s, &shell.context)?;
            let mut p = self.query.scan(
                &s,
                &shell.context,
                &self.identity,
                Some(&self.name),
                Utc::now(),
            )?;
            if !p.released.is_empty() || tokio::time::Instant::now() >= deadline {
                if hint && let Ok(value) = &p.delivery {
                    let count = value["events"].as_array().ok_or(UNAVAILABLE)?.len();
                    self.remaining -= count;
                    // A hint carries no more flag. Its lookahead belongs to the next read.
                    p.released.truncate(count);
                    self.query.after = value["through"].as_str().map(String::from);
                }
                drop(s);
                self.fence.include(p.released)?;
                return Ok(p.delivery);
            }
            tokio::select! {
                c=changes.changed()=>c.map_err(|_|UNAVAILABLE)?,
                _=tokio::time::sleep_until(deadline.min(tokio::time::Instant::now()+std::time::Duration::from_millis(250)))=>()
            }
        }
    }
}
