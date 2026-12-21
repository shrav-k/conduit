//! REC-009. Producers stage references, not snapshots of requests or results.
//! Only the document writer assigns positions, after record enrichment.
use crate::{Result, State, access, instances};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;

mod view;
pub use view::View;

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Seal(pub [u8; 32]);
impl std::fmt::Debug for Seal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Seal")
    }
}

#[derive(Default, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Journal {
    pub generation: u64,
    pub head: u64,
    pub floor: u64,
    // Identity of the prefix even at a retained boundary.
    pub boundary: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub scope: String,
    pub position: u64,
    pub id: String,
    pub kind: String,
    pub change: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    record: Option<String>,
}

/// Ordered proposals for one transition. Discarding a trial also discards
/// its facts. Only finalized entries belong to the reloadable State.
#[derive(Clone, Debug, Default)]
pub struct Batch {
    facts: Vec<Fact>,
}

impl Batch {
    /// A client continuation or replayed settlement can precede the step
    /// in the same document write.
    pub fn prepend(&mut self, mut earlier: Self) {
        if !earlier.facts.is_empty() {
            earlier.facts.append(&mut self.facts);
            *self = earlier;
        }
    }
}

#[derive(Clone, Debug)]
struct Fact {
    scopes: BTreeSet<String>,
    kind: &'static str,
    change: Value,
    record: Option<String>,
}

// Use only resolved IDs. In particular a Machine can have several placements.
fn affected(s: &State, ids: &[&Value]) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for id in ids {
        let Some(o) =
            access::object_by_id(s, id).filter(|o| o.get("spec").is_none() && o["id"].is_string())
        else {
            continue;
        };
        match o["kind"].as_str() {
            Some("Fleet") => {
                out.insert(o["id"].as_str().unwrap().into());
            }
            Some("Agent" | "Hook") => add_owner(s, o, &mut out),
            Some("Machine") => {
                for agent in s.objects.iter().filter(|a| {
                    a["kind"] == "Agent"
                        && a["state"] != "retired"
                        && crate::machines::placed_on(a, o)
                }) {
                    add_owner(s, agent, &mut out)
                }
            }
            _ => (),
        }
    }
    out
}
fn add_owner(s: &State, agent: &Value, out: &mut BTreeSet<String>) {
    if let Some(fleet) = access::object_by_id(s, &agent["owner"])
        .filter(|o| o["kind"] == "Fleet" && o.get("spec").is_none())
        && let Some(id) = fleet["id"].as_str()
    {
        out.insert(id.to_owned());
    }
}

pub(crate) fn record(s: &State, batch: &mut Batch, r: &Value) {
    let d = &r["data"];
    if r["type"] == "feed-read" || matches!(d["exchange"].as_str(), Some("stream" | "history")) {
        return;
    }
    let mut scopes = affected(
        s,
        &[
            &r["subject"],
            &d["target"],
            &d["object"],
            &d["consumer"],
            &d["caller"],
            &d["fleet"],
        ],
    );
    // A late receipt or teardown can follow removal of the original Agent.
    if let Some(row) = instances::by_id(s, &d["instance"])
        && r["subject"] == row.key.object
        && let Some(fleet) = row.fleet()
    {
        scopes.insert(fleet.to_owned());
    }
    batch.facts.push(Fact {
        scopes,
        kind: "record",
        record: r["id"].as_str().map(String::from),
        change: Value::Null,
    });
}

pub(crate) fn pending(s: &State, batch: &mut Batch, action: &Value, fleet: &Value, answered: bool) {
    let mut scopes = affected(s, &[fleet]);
    for subject in action["subject"].as_array().into_iter().flatten() {
        scopes.extend(affected(s, &[&subject["id"]]));
    }
    batch.facts.push(Fact {
        scopes,
        kind: if answered {
            "pending-answered"
        } else {
            "pending-added"
        },
        change: json!({"action":action["id"]}),
        record: None,
    });
}

pub(crate) fn machine(s: &State, batch: &mut Batch, id: &str, source: &str, at: &str) {
    let scopes = affected(s, &[&json!(id)]);
    batch.facts.push(Fact {
        scopes,
        kind: "machine-status",
        change: json!({"machine":id,"source":source,"time":at}),
        record: None,
    });
}

pub(crate) fn instance(batch: &mut Batch, row: &instances::Row) {
    batch.facts.push(Fact {
        scopes: row.fleet().into_iter().map(String::from).collect(),
        kind: "instance-state",
        change: json!({"object":row.key.object,"instance":row.key.instance,
            "state":row.visible(row.disconnected)}),
        record: None,
    });
}

fn derived(s: &State, r: &Value, scopes: &BTreeSet<String>) -> Option<Fact> {
    if !matches!(
        r["type"].as_str(),
        Some("invocation-dispatched" | "invocation-ended")
    ) {
        return None;
    }
    let d = &r["data"];
    let v = s
        .invocations
        .iter()
        .rev()
        .find(|v| v["id"].is_string() && v["id"] == d["invocation"])?;

    let mut scopes = scopes.clone();
    let started = r["type"] == "invocation-dispatched";

    let (kind, change) = if !started
        && v["operation"].as_str()?.ends_with("#set-up.v1")
        && access::object_by_id(s, &v["object"])
            .and_then(|o| crate::pending::setup_action(s, o, v["operation"].as_str()?))
            .is_some_and(|a| a["id"] == v["id"])
    {
        scopes.extend(affected(s, &[&v["object"]]));
        ("pending-added", json!({"action":v["id"]}))
    } else if v["contract"]["spec"]["startsModelWork"] == true
        && let Some(target) = access::object_by_id(s, &v["target"]).filter(|o| o["kind"] == "Agent")
    {
        scopes.extend(affected(s, &[&target["id"]]));
        let mut change = json!({"agent":target["id"],"invocation":v["id"],"attempt":d.get("attempt").unwrap_or(&v["attempt"]),"time":r["time"]});
        if started {
            ("turn-started", change)
        } else {
            change["state"] = d.get("outcome").or_else(|| d.get("reason"))?.clone();
            if v["retained"]["outputs"].is_object() || v["retained"]["content"].is_array() {
                change["output"] = json!({"invocation":v["id"],"attempt":change["attempt"]});
            }
            ("turn-ended", change)
        }
    } else {
        return None;
    };
    Some(Fact {
        kind,
        change,
        scopes,
        record: Some(r["id"].as_str()?.into()),
    })
}

fn append(s: &mut State, mut fact: Fact, id: String, generation: u64) -> Result<()> {
    // A lapse can be reported outside the Resource's Pool. Retain the original
    // audience even if the addition was in an earlier step of this same write.
    if fact.kind == "pending-answered" {
        for e in &s.journal {
            if e.kind == "pending-added" && e.change["action"] == fact.change["action"] {
                fact.scopes.insert(e.scope.clone());
            }
        }
    }
    if fact.scopes.is_empty() {
        fact.scopes.insert(String::new());
    }
    for scope in fact.scopes {
        let journal = s.journals.entry(scope.clone()).or_insert_with(|| Journal {
            generation,
            ..Journal::default()
        });
        journal.head = journal
            .head
            .checked_add(1)
            .ok_or("REC-009: journal position exhausted")?;
        s.journal.push(Entry {
            scope,
            position: journal.head,
            id: id.clone(),
            kind: fact.kind.into(),
            change: fact.change.clone(),
            record: fact.record.clone(),
        });
    }
    Ok(())
}

/// The caller supplies entropy and the installation's durable epoch. Never
/// allocate an event in the live snapshot, even on a failed or ambiguous write.
pub fn finalize(
    s: &mut State,
    batch: Batch,
    generation: u64,
    mut fresh: impl FnMut() -> String,
) -> Result<()> {
    let mut emitted = BTreeSet::new();
    for mut fact in batch.facts {
        if let Some(id) = &fact.record {
            // A proposed dispatch can be withdrawn before the transaction.
            let Some(r) = s.records.iter().rev().find(|r| r["id"] == *id) else {
                continue;
            };
            if !emitted.insert(id.clone()) {
                continue;
            }
            let d = &r["data"];
            fact.scopes
                .extend(affected(s, &[&d["fleet"], &d["object"], &d["target"]]));
            fact.change = json!({"record":id,"source":r["source"],"time":r["time"]});
            let other = derived(s, r, &fact.scopes);
            append(s, fact, fresh(), generation)?;
            if let Some(other) = other {
                append(s, other, fresh(), generation)?;
            }
        } else {
            append(s, fact, fresh(), generation)?;
        }
    }
    Ok(())
}

/// REC-006. A late record can be in the middle of a journal. Trim through
/// the last removed reference so no cursor can bridge a hole silently.
pub(crate) fn purge(s: &mut State, removed: &[Value]) {
    let removed: BTreeSet<_> = removed.iter().filter_map(|v| v["id"].as_str()).collect();
    for e in &s.journal {
        if e.record.as_deref().is_some_and(|id| removed.contains(id))
            && let Some(j) = s.journals.get_mut(&e.scope)
        {
            j.floor = e.position;
            j.boundary = e.id.clone();
        }
    }
    s.journal
        .retain(|e| e.position > s.journals.get(&e.scope).map_or(u64::MAX, |j| j.floor));
}

pub(crate) fn withdraw(batch: &mut Batch, records: &[Value]) {
    batch.facts.retain(|fact| {
        !fact
            .record
            .as_ref()
            .is_some_and(|id| records.iter().any(|r| r["id"] == *id))
    });
}

#[cfg(test)]
mod tests;
