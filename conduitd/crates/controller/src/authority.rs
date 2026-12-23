//! Client authority lives in the controller document. None of this document
//! is a client projection. In particular, Debug must not print spent evidence.
use crate::{Result, State};
use chrono::{DateTime, FixedOffset};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum Trust {
    #[default]
    Empty,
    Founding {
        first_start: Value,
        ceremony: Box<Ceremony>,
    },
    Active(Box<Authority>),
}

impl std::fmt::Debug for Trust {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Empty => "Empty",
            Self::Founding { .. } => "Founding",
            Self::Active(_) => "Active",
        })
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ceremony {
    pub id: String,
    pub generation: String,
    pub controller: String,
    pub root: String,
    pub enrollment: Device,
    pub admission: Option<Device>,
    pub expires: String,
    pub nonce: String,
    pub admission_nonce: String,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub public_key: String,
    pub program: [u8; 20],
    pub class: Class,
    pub possession: Value,
}

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Class {
    Software,
    HardwareClaimed,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Authority {
    pub record_source: String,
    pub controller: String,
    pub root: String,
    pub fence: u64,
    pub clients: BTreeMap<String, Client>,
    pub keys: BTreeMap<String, Key>,
    pub approvals: BTreeMap<String, Approval>,
    pub evidence: BTreeMap<String, Value>,
    // PND-017. Producer facts stay separate from projections, notices and
    // client credentials. Historical items retain their original readers.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub protected: BTreeMap<String, Vec<ProtectedItem>>,
    pub invitations: BTreeMap<String, Invitation>,
    pub pending: BTreeMap<String, Join>,
    pub codes: Codes,
    pub recovery: Option<Ceremony>,
    pub attempts: u8,
    // CNF-016. Unspent decisions, including already answered challenges.
    pub unfinished: BTreeMap<String, Participants>,
    // Notice facts have no proof, code or secret values.
    pub notices: Vec<Value>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Participants {
    pub clients: BTreeSet<String>,
    pub key: Option<String>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Codes {
    pub generation: String,
    pub verifiers: BTreeSet<String>,
    pub delivery: Delivery,
}

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Delivery {
    Unconfirmed,
    Delivered,
    Interrupted,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Client {
    pub evidence: String,
    pub interface: String,
    pub name: String,
    pub public_key: String,
    pub program: [u8; 20],
    pub admission: String,
    pub frozen: bool,
    pub removed: bool,
    // An in-flight request cannot survive a freeze followed by a thaw.
    pub generation: u64,
    pub last_use: Option<String>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Key {
    pub evidence: String,
    pub enrolled_at: String,
    pub interface: String,
    pub name: String,
    pub public_key: String,
    pub class: Class,
    pub owner: Option<String>,
    pub enrollment: String,
    pub revoked: Option<Revocation>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Revocation {
    pub at: String,
    pub reason: String,
    pub suspected_since: Option<String>,
}

/// An approval persists independently of a revocation or the record retention
/// window. Grants keep their own creation time, even after closure or retirement.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Approval {
    pub revision: String,
    pub signer: String,
    pub signed_at: String,
    pub paused: bool,
    pub founding: bool,
    pub changes: Vec<String>,
    pub grants: BTreeMap<String, String>,
}

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Purpose {
    EnrollClient,
    EnrollConfirmer,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Issuance {
    pub id: String,
    pub installation: String,
    pub requester: String,
    pub generation: u64,
    pub grant: String,
    pub approval: String,
    pub delivered: bool,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Invitation {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issuance: Option<Issuance>,
    pub subject: String,
    pub purpose: Purpose,
    pub expires: String,
    pub challenge: Option<Reservation>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reservation {
    pub nonce: String,
    pub program: [u8; 20],
    pub client_id: Option<String>,
    pub expires: String,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JoinedKey {
    pub id: String,
    pub public_key: String,
    pub evidence: Value,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Join {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirmer: Option<JoinedKey>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invitation: Option<Issuance>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub readers: BTreeMap<String, u64>,
    pub subject: String,
    pub purpose: Purpose,
    pub expires: String,
    pub program: [u8; 20],
    pub public_key: String,
    pub id: String,
    pub class: Class,
    pub evidence: Value,
    pub compared: bool,
}

pub fn live_interface(state: &State, id: &str) -> bool {
    state.objects.iter().any(|o| {
        o["id"] == id
            && o["kind"] == "Interface"
            && o.get("spec").is_none()
            && o["state"] != "retired"
    })
}

impl Trust {
    pub fn active(&self) -> Result<&Authority> {
        match self {
            Self::Active(a) => Ok(a),
            _ => Err("CNF-002: initialization has not committed. Resume at the console.".into()),
        }
    }

    pub fn active_mut(&mut self) -> Result<&mut Authority> {
        match self {
            Self::Active(a) => Ok(a),
            _ => Err("CNF-002: initialization has not committed. Resume at the console.".into()),
        }
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum ProtectedItem {
    Creation {
        submission: Value,
        members: Value,
    },
    Device {
        issuance: String,
        initiator: String,
        attempt: String,
        pinned_login: String,
        verification_page: String,
        code: String,
        current: bool,
    },
    Machine {
        item: Value,
        current: bool,
    },
}

impl Authority {
    pub fn bound(&self, point: &str) -> bool {
        self.clients.values().any(|c| c.public_key == point)
            || self.keys.values().any(|k| k.public_key == point)
    }

    pub fn client_status(&self, client: &Client) -> &'static str {
        if client.removed {
            "removed"
        } else if self
            .approvals
            .get(&client.admission)
            .is_none_or(|a| a.paused)
        {
            "paused"
        } else if client.frozen {
            "frozen"
        } else {
            "active"
        }
    }

    pub fn key_status(&self, key: &Key) -> &'static str {
        if key.revoked.is_some() {
            "revoked"
        } else if self.approvals.get(&key.enrollment).is_none_or(|a| a.paused) {
            "paused"
        } else {
            "active"
        }
    }

    pub fn valid_roots(&self) -> usize {
        self.keys
            .values()
            .filter(|key| key.interface == self.root && self.key_status(key) == "active")
            .count()
    }

    pub fn clients(&self, subject: &str) -> Vec<Value> {
        self.clients
            .iter()
            .filter(|(_, c)| !c.removed && c.interface == subject)
            .map(|(id, c)| {
                json!({"id":id,"name":c.name,"deviceKind":"device-p256",
                "state":self.client_status(c),"lastUse":c.last_use})
            })
            .collect()
    }

    pub fn confirmers(&self, subject: &str) -> Vec<Value> {
        self.keys
            .iter()
            .filter(|(_, k)| k.interface == subject)
            .map(|(id, k)| {
                json!({"id":id,"name":k.name,"kind":"device-p256",
                "status":self.key_status(k),"class":k.class})
            })
            .collect()
    }

    pub fn cut_client(&mut self, id: &str, remove: bool) -> Result<()> {
        let client = self
            .clients
            .get_mut(id)
            .filter(|c| !c.removed)
            .ok_or("CLT-004: unknown client")?;
        self.fence = self
            .fence
            .checked_add(1)
            .ok_or("CLT-004: exhausted client generation")?;
        client.generation = self.fence;
        client.removed = remove;
        client.frozen = true;
        self.unfinished.retain(|_, u| !u.clients.contains(id));
        Ok(())
    }

    pub fn revoke(&mut self, id: &str, revocation: Revocation) -> Result<()> {
        let key = self
            .keys
            .get_mut(id)
            .filter(|k| k.revoked.is_none())
            .ok_or("CNF-005: unknown or revoked key")?;
        key.revoked = Some(revocation);
        self.unfinished.retain(|_, u| u.key.as_deref() != Some(id));
        Ok(())
    }

    /// CNF-006. The signing instant, not an ID or an encoded date's lexical
    /// order, decides inclusion. The caller closes the returned grants in
    /// this same proposed State before committing.
    pub fn compromise(&mut self, id: &str, since: &str) -> Result<BTreeSet<String>> {
        let since = instant(since)?;
        let mut close = BTreeSet::new();
        for a in self.approvals.values_mut().filter(|a| a.signer == id) {
            if instant(&a.signed_at)? >= since {
                a.paused = true;
                if !a.founding {
                    close.extend(a.grants.keys().cloned());
                }
            }
        }
        self.unfinished.retain(|_, u| {
            let valid = |id: &String| self.approvals.get(id).is_some_and(|a| !a.paused);
            u.clients
                .iter()
                .all(|id| self.clients.get(id).is_some_and(|c| valid(&c.admission)))
                && u.key
                    .as_ref()
                    .is_none_or(|id| self.keys.get(id).is_some_and(|k| valid(&k.enrollment)))
        });
        Ok(close)
    }

    pub fn reviews(&self, subject: &str) -> Vec<Value> {
        let mut reviews = vec![];
        for (key_id, key) in self.keys.iter().filter(|(_, k)| k.interface == subject) {
            let Some(since) = key
                .revoked
                .as_ref()
                .and_then(|r| r.suspected_since.as_ref())
            else {
                continue;
            };
            let mut paused = vec![];
            let mut changes = vec![];
            let mut closed = vec![];
            let mut review = vec![];
            for (id, a) in self.approvals.iter().filter(|(_, a)| a.signer == *key_id) {
                if a.paused {
                    paused.push(json!({"approvalId":id,"revision":a.revision}));
                    changes.extend(a.changes.iter());
                }
                for (grant, created) in &a.grants {
                    let mut entry = json!({"id":grant,"createdAt":created,"approvalId":id,
                        "revision":a.revision,"signedAt":a.signed_at});
                    if a.paused && !a.founding {
                        entry["enforcementPending"] = json!(false);
                        closed.push(entry);
                    } else {
                        review.push(entry);
                    }
                }
            }
            reviews.push(
                json!({"keyId":key_id,"suspectedSince":since,"pausedApprovals":paused,
                "changes":changes,"closedGrants":closed,"reviewGrants":review}),
            );
        }
        reviews
    }
}

pub fn instant(at: &str) -> Result<DateTime<FixedOffset>> {
    DateTime::parse_from_rfc3339(at).map_err(|_| "CNF-006: expected a valid date-time".into())
}
