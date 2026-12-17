//! Only the explicit fields below may reach a display. All identifiers stay strings.
use crate::{
    Authority, Handle, Local, Read,
    catalog::Catalog,
    identity::{Partition, Selected, Target},
    results,
};
use conduit_client::{
    exchange::{Detail, Inbox, Page},
    operation::{ClientList, DelayState, State},
};
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Serialize)]
#[serde(tag = "view", content = "data", rename_all = "kebab-case")]
pub enum View {
    Objects {
        objects: Vec<ObjectRow>,
        delays: Vec<Delay>,
    },
    Inspection {
        id: String,
        revision: String,
        state: Option<String>,
        delays: Vec<Delay>,
    },
    Issues(Vec<Issue>),
    Store {
        bytes: String,
        threshold: String,
        warning: bool,
    },
    Clients(Vec<ClientRow>),
    Inbox(Vec<Action>),
    Detail {
        id: String,
        kind: String,
        expiry: String,
        state: &'static str,
    },
    Records {
        records: Vec<Record>,
        gaps: Vec<Gap>,
        complete: bool,
        next: Option<Handle>,
    },
    Lookup {
        invocation: String,
        attempt: String,
        outcome: Option<&'static str>,
    },
}

#[derive(Serialize)]
pub struct ClientRow {
    pub id: String,
    pub name: String,
    pub state: &'static str,
}

#[derive(Serialize)]
pub struct Action {
    pub id: String,
    pub handle: Handle,
}

#[derive(Serialize)]
pub struct ObjectRow {
    pub kind: String,
    pub name: String,
    pub id: String,
    pub revision: Option<String>,
    pub template: bool,
    pub state: Option<String>,
    pub owner: Option<String>,
    pub machine: Option<String>,
    pub running: Option<String>,
    pub isolation: Option<String>,
    pub selection: Option<Handle>,
}

#[derive(Serialize)]
pub struct Delay {
    pub id: String,
    pub kind: String,
    pub subjects: Vec<String>,
    pub expiry: String,
    pub state: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Issue {
    pub identifier: String,
    pub closed: bool,
    pub updated_at: String,
}

#[derive(Serialize)]
pub struct Record {
    pub source: String,
    pub id: String,
    pub time: String,
    pub invocation: Option<String>,
    pub attempt: Option<String>,
    pub interface: Option<String>,
    pub requester: Option<String>,
    pub approver: Option<String>,
    pub rule: Option<String>,
    pub outcome: Option<String>,
    pub reason: Option<String>,
}

#[derive(Serialize)]
pub struct Gap {
    pub source: String,
    pub ids: Vec<String>,
    pub cause: String,
}

fn text(v: &Value) -> Option<String> {
    v.as_str().map(str::to_owned)
}
fn label(v: &str) -> String {
    if v.len() <= 64
        && v.bytes()
            .all(|c| c.is_ascii_lowercase() || c == b'-' || c.is_ascii_digit())
    {
        v.into()
    } else {
        "unavailable".into()
    }
}

fn delays(source: &Value) -> Result<Vec<Delay>, Local> {
    let Some(pending) = source.get("pending") else {
        return Ok(Vec::new());
    };
    pending
        .as_array()
        .ok_or(Local::Uncertain)?
        .iter()
        .filter(|p| p.get("state").is_some() && p.get("evidence").is_none())
        .map(|p| {
            Ok(Delay {
                id: text(&p["id"]).ok_or(Local::Uncertain)?,
                kind: label(p["kind"].as_str().ok_or(Local::Uncertain)?),
                subjects: p["subject"]
                    .as_array()
                    .ok_or(Local::Uncertain)?
                    .iter()
                    .map(|s| text(&s["id"]).ok_or(Local::Uncertain))
                    .collect::<Result<_, _>>()?,
                expiry: text(&p["expiry"]).ok_or(Local::Uncertain)?,
                state: text(&p["state"]).ok_or(Local::Uncertain)?,
            })
        })
        .collect()
}

impl Partition {
    pub(crate) fn generated(
        &mut self,
        authority: &Authority,
        read: Read,
        selected: Option<&Handle>,
        body: Value,
    ) -> Result<View, Local> {
        if !Catalog::pinned()?.reads[&read].output.is_valid(&body) {
            return Err(Local::Uncertain);
        }
        let string = |v: &Value| text(v).ok_or(Local::Uncertain);
        let issue = |v: &Value| {
            Ok(Issue {
                identifier: string(&v["identifier"])?,
                closed: v["closed"].as_bool().ok_or(Local::Uncertain)?,
                updated_at: string(&v["updatedAt"])?,
            })
        };
        Ok(match read {
            Read::Issues => View::Issues(
                body["issues"]
                    .as_array()
                    .ok_or(Local::Uncertain)?
                    .iter()
                    .map(issue)
                    .collect::<Result<_, Local>>()?,
            ),
            Read::Issue => View::Issues(vec![issue(&body["issue"])?]),
            Read::StoreSize => View::Store {
                bytes: body["stateBytes"].to_string(),
                threshold: body["warningAtBytes"].to_string(),
                warning: body["warning"] == true,
            },
            Read::Inspect => {
                let target = &self
                    .selections
                    .get(selected.ok_or(Local::Stale)?)
                    .ok_or(Local::Stale)?
                    .target;
                authority.current(target)?;
                if body["id"] != target.id || body["revision"] != target.revision {
                    return Err(Local::Stale);
                }
                View::Inspection {
                    id: target.id.clone(),
                    revision: target.revision.clone(),
                    state: text(&body["status"]["state"]),
                    delays: delays(&body["status"])?,
                }
            }
            Read::List => {
                let mut selections = BTreeMap::new();
                let mut objects = Vec::new();
                let mut names = BTreeSet::new();
                let mut ids = BTreeSet::new();
                for v in body["objects"].as_array().ok_or(Local::Uncertain)? {
                    let kind = string(&v["kind"])?;
                    let name = string(&v["name"])?;
                    let id = string(&v["id"])?;
                    let revision = text(&v["revision"]);
                    let template = v["template"] == true;
                    let mut selection = None;
                    if !ids.insert(id.clone())
                        || !names.insert((kind.clone(), name.clone(), template))
                    {
                        return Err(Local::Stale);
                    }
                    if !template && let Some(revision) = &revision {
                        let target = Target {
                            kind: kind.clone(),
                            name: name.clone(),
                            id: id.clone(),
                            revision: revision.clone(),
                        };
                        if authority.current(&target).is_ok() {
                            let handle = Handle::fresh()?;
                            selections.insert(
                                handle.clone(),
                                Selected {
                                    target,
                                    owner: text(&v["owner"]["kind"]).zip(text(&v["owner"]["id"])),
                                },
                            );
                            selection = Some(handle);
                        }
                    }
                    objects.push(ObjectRow {
                        kind,
                        name,
                        id,
                        revision,
                        template,
                        state: text(&v["state"]),
                        owner: text(&v["owner"]["id"]),
                        machine: text(&v["machine"]["id"]),
                        running: text(&v["running"]["status"]),
                        isolation: text(&v["isolation"]),
                        selection,
                    });
                }
                let delays = delays(&body)?;
                self.selections = selections;
                View::Objects { objects, delays }
            }
        })
    }

    pub(crate) fn inbox(&mut self, body: Inbox) -> Result<View, Local> {
        let mut actions = Vec::new();
        let mut index = BTreeMap::new();
        let mut seen = BTreeSet::new();
        for item in body.actions {
            let id = item.as_str().to_owned();
            if seen.insert(id.clone()) {
                let handle = Handle::fresh()?;
                index.insert(handle.clone(), id.clone());
                actions.push(Action { id, handle });
            }
        }
        self.actions = index;
        Ok(View::Inbox(actions))
    }

    pub(crate) fn detail(&self, handle: &Handle, body: Detail) -> Result<View, Local> {
        if self.actions.get(handle).map(String::as_str) != Some(body.id.as_str()) {
            return Err(Local::Stale);
        }
        Ok(View::Detail {
            id: body.id.as_str().into(),
            kind: label(body.kind.as_str()),
            expiry: body.expiry.as_str().into(),
            state: match body.state {
                DelayState::Pending => "pending",
                DelayState::AwaitingEnrollment => "awaiting-enrollment",
            },
        })
    }

    pub(crate) fn records(&mut self, page: &Page, next: Option<Handle>) -> View {
        self.gap |= !page.gaps.is_empty();
        let records = page
            .records
            .iter()
            .map(|r| {
                let get = |k: &str| r.data.get(k).and_then(text);
                Record {
                    source: r.source.clone(),
                    id: r.id.as_str().into(),
                    time: r.time.as_str().into(),
                    invocation: get("invocation"),
                    attempt: r
                        .data
                        .get("attempt")
                        .and_then(Value::as_u64)
                        .filter(|a| *a > 0)
                        .map(|a| a.to_string()),
                    interface: get("interface"),
                    requester: get("requester"),
                    approver: get("approver"),
                    rule: r.data.get("ruleId").and_then(results::rule),
                    outcome: get("outcome")
                        .filter(|o| matches!(o.as_str(), "succeeded" | "failed" | "unknown")),
                    reason: get("reason").filter(|o| {
                        matches!(
                            o.as_str(),
                            "invalid" | "refused" | "unavailable" | "conflict"
                        )
                    }),
                }
            })
            .collect();
        let gaps = page
            .gaps
            .iter()
            .map(|g| Gap {
                source: g.source.clone(),
                ids: g.ids.iter().map(|id| id.as_str().into()).collect(),
                cause: label(g.cause.as_str()),
            })
            .collect();
        View::Records {
            records,
            gaps,
            complete: page.complete && !self.gap && next.is_none(),
            next,
        }
    }
}

pub(crate) fn clients(body: ClientList) -> View {
    View::Clients(
        body.clients
            .into_iter()
            .map(|row| ClientRow {
                id: row.id.as_str().into(),
                name: row.name.as_str().into(),
                state: match row.state {
                    State::Active => "active",
                    State::Frozen => "frozen",
                    State::Paused => "paused",
                },
            })
            .collect(),
    )
}
