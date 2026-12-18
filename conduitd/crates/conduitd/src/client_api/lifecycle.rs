//! Identity-specific checks at the effect boundary. The caller supplies the
//! resolved grant and (for signed acts) the decision point's approval, never
//! an HTTP input claiming either. Recompute membership and key counts here.
use super::*;
use conduit_controller::access::current_management_grant;

#[derive(Serialize)]
pub enum Change<'a> {
    Invite {
        #[serde(skip)]
        expires: Time,
    },
    Admit {
        join: &'a str,
        name: &'a str,
        public_key: &'a str,
    },
    Enroll {
        join: &'a str,
        name: &'a str,
        public_key: &'a str,
        owner: Option<&'a str>,
    },
    Remove {
        name: &'a str,
        client: &'a str,
        revoke: Option<&'a str>,
    },
    Freeze(&'a str),
    Thaw(&'a str),
    FreezeInterface,
    Revoke {
        key: &'a str,
        reason: &'a str,
        since: Option<&'a str>,
    },
    Renew,
}

impl Change<'_> {
    pub(super) fn operation(&self) -> &'static str {
        match self {
            Self::Invite { .. } => "invite-client.v1",
            Self::Admit { .. } => "admit-client.v1",
            Self::Enroll { .. } => "enroll-confirmer.v1",
            Self::Remove { .. } => "remove-client.v1",
            Self::Freeze(_) => "freeze-client.v1",
            Self::Thaw(_) => "unfreeze-client.v1",
            Self::FreezeInterface => "freeze-interface.v1",
            Self::Revoke { .. } => "revoke-confirmer.v1",
            Self::Renew => "renew-codes.v1",
        }
    }
}

pub struct Management<'a> {
    pub who: &'a Principal,
    pub subject: &'a str,
    pub grant: &'a str,
}

/// Constructed only by the signed-act decision point, with the actual
/// approving client. No Deserialize and no constructor on the client surface.
pub struct ApprovalAtUse<'a> {
    pub(super) signer: &'a Principal,
    pub(super) key: &'a str,
    pub(super) grant: &'a str,
    pub(super) act_hash: Option<&'a str>,
    pub(super) revision: &'a str,
    pub(super) decision: &'a str,
    pub(super) signed_at: Time,
    pub(super) expires: Time,
}

fn grant(state: &State, who: &Principal, id: &str, operation: &str) -> Result<()> {
    who.recheck(state)?;
    if !current_management_grant(state, who.interface(), id, operation) {
        return Err(
            "ACC-033: a current management grant listing this operation is required".into(),
        );
    }
    Ok(())
}

pub(super) const UNKNOWN_CLIENT: &str = "CLT-004: unknown client for this Interface";
pub(super) const DUPLICATE_NAME: &str = "CLT-001: conflict with an admitted name";
pub(super) const LAST_ROOT: &str =
    "CLT-003: last root client conflict. Admit another root client first or freeze instead.";

fn client<'a>(a: &'a Authority, subject: &str, id: &str) -> Result<&'a Client> {
    a.clients
        .get(id)
        .filter(|c| c.interface == subject && !c.removed)
        .ok_or_else(|| UNKNOWN_CLIENT.into())
}

fn key<'a>(a: &'a Authority, subject: &str, id: &str) -> Result<&'a Key> {
    a.keys
        .get(id)
        .filter(|k| k.interface == subject && k.revoked.is_none())
        .ok_or_else(|| "CNF-005: unknown or revoked key for this Interface".into())
}

const NEED: &str = "CNF-001: a current approval from a different eligible key is required";

impl Management<'_> {
    pub(super) fn check<'s>(&self, state: &'s State, operation: &str) -> Result<&'s Authority> {
        let a = state.trust.active()?;
        if matches!(
            operation,
            "admit-client.v1"
                | "enroll-confirmer.v1"
                | "renew-codes.v1"
                | "admit-machine.v1"
                | "refuse-machine.v1"
                | "resume-approval.v1"
                | "transfer-root.v1"
        ) && self.who.interface != a.root
        {
            return Err("ACC-032: only root may request this operation".into());
        }
        grant(state, self.who, self.grant, operation)?;
        if !live_interface(state, self.subject) {
            return Err("CLT-001: expected a live Interface".into());
        }
        // Root is every charge's default steward until designation is available.
        if self.who.interface != self.subject
            && (self.who.interface != a.root || operation == "invite-client.v1")
        {
            return Err("CLT-009: this Interface cannot manage the subject".into());
        }
        Ok(a)
    }

    pub fn list_clients(&self, state: &State) -> Result<Value> {
        let a = self.check(state, "list-clients.v1")?;
        Ok(json!({"clients":a.clients(self.subject)}))
    }

    pub fn list_confirmers(&self, state: &State) -> Result<Value> {
        let a = self.check(state, "list-confirmers.v1")?;
        let mut result = json!({"confirmers":a.confirmers(self.subject)});
        if self.who.interface == a.root {
            result["reviews"] = json!(a.reviews(self.subject))
        }
        Ok(result)
    }

    /// Identity facts to include in the resolved act. This also binds the
    /// reservation and measured program, which are absent from operation inputs.
    pub fn terms(&self, state: &State, change: &Change<'_>, now: Time) -> Result<Value> {
        let a = self.check(state, change.operation())?;
        let mut terms = json!({"operation":change.operation(),"subject":self.subject,
            "controller":a.controller,"interface":self.who.interface,"requester":self.who.client,
            "grant":self.grant,"change":change});
        match change {
            Change::Invite { expires } => {
                terms["invitation"] = invitation::terms(state, self, *expires, now)?;
            }
            Change::Admit {
                join,
                name,
                public_key,
            }
            | Change::Enroll {
                join,
                name,
                public_key,
                ..
            } => {
                let j = a
                    .pending
                    .get(*join)
                    .ok_or("CLT-010: an unused verified join is required")?;
                let client_join = matches!(change, Change::Admit { .. });
                // A root client confirms the compared point by naming the
                // exact public key from its protected read in the signed act.
                let read = j.readers.get(self.who.client())
                    == Some(&a.clients[self.who.client()].generation);
                if j.invitation
                    .as_ref()
                    .is_some_and(|origin| !invitation::current(a, origin))
                    || (!j.compared && !read)
                    || now >= instant(&j.expires)?
                    || j.subject != self.subject
                    || j.public_key != *public_key
                    || (j.purpose == Purpose::EnrollClient) != client_join
                {
                    return Err(
                        "CLT-010: compare the matching device-p256 fingerprint on a fresh join"
                            .into(),
                    );
                }
                if !conduit_controller::valid_machine_name(name) {
                    return Err("IFC-064: invalid name".into());
                }
                join::Binding {
                    controller: &a.controller,
                    subject: self.subject,
                    client: client_join.then_some(j.id.as_str()),
                    program: Some(&j.program),
                    point: public_key,
                    class: j.class,
                }
                .check(&j.evidence)?;
                if a.bound(public_key) {
                    return Err("CNF-003: conflict with an already bound key".into());
                }
                if client_join
                    && a.clients
                        .values()
                        .any(|c| c.interface == self.subject && !c.removed && c.name == *name)
                {
                    return Err(DUPLICATE_NAME.into());
                }
                if (!client_join || j.confirmer.is_some())
                    && a.keys.values().any(|k| {
                        k.interface == self.subject && k.revoked.is_none() && k.name == *name
                    })
                {
                    return Err("CNF-003: conflict with an enrolled name".into());
                }
                if let Change::Enroll {
                    owner: Some(id), ..
                } = change
                {
                    client(a, self.subject, id)?;
                }
                if let Some(key) = &j.confirmer {
                    if !client_join
                        || self.subject != a.root
                        || a.bound(&key.public_key)
                        || key.public_key == j.public_key
                        || key.id == j.id
                        || key.evidence["challenge"]["nonce"] != j.evidence["challenge"]["nonce"]
                        || key.evidence["challenge"]["expires"]
                            != j.evidence["challenge"]["expires"]
                    {
                        return Err(join::AGAIN.into());
                    }
                    join::Binding {
                        controller: &a.controller,
                        subject: self.subject,
                        client: None,
                        program: Some(&j.program),
                        point: &key.public_key,
                        class: Class::HardwareClaimed,
                    }
                    .check(&key.evidence)?;
                    terms["confirmer"] = json!({"id":key.id,"owner":j.id,"publicKey":key.public_key,
                        "class":Class::HardwareClaimed,"evidence":digest(canonical(&key.evidence)?)});
                }
                terms["verified"] = json!({"id":j.id,"class":j.class,"cdhash":j.program,
                    "kind":"device-p256","channel":"local","step":"device-p256-fingerprint",
                    "evidence":digest(canonical(&j.evidence)?)});
            }
            Change::Remove {
                client: id,
                name,
                revoke,
            } => {
                let c = a
                    .clients
                    .iter()
                    .find(|(_, c)| c.interface == self.subject && !c.removed && c.name == *name)
                    .ok_or("CLT-003: unknown client name")?;
                if c.0 != *id {
                    return Err("CLT-003: conflict between client ID and name".into());
                }
                if self.subject == a.root
                    && a.clients
                        .values()
                        .filter(|c| c.interface == a.root && !c.removed)
                        .count()
                        == 1
                {
                    return Err(LAST_ROOT.into());
                }
                if let Some(k) = revoke {
                    grant(state, self.who, self.grant, "revoke-confirmer.v1")?;
                    key(a, self.subject, k)?;
                }
            }
            Change::Freeze(id) | Change::Thaw(id) => {
                client(a, self.subject, id)?;
            }
            Change::FreezeInterface if self.who.interface != a.root => {
                return Err("CLT-009: only root or the steward may freeze a charge".into());
            }
            Change::Revoke {
                key: id,
                reason,
                since,
            } => {
                key(a, self.subject, id)?;
                if !matches!(*reason, "loss" | "routine" | "compromise")
                    || since.is_some() && *reason != "compromise"
                {
                    return Err("IFC-064: invalid revocation reason or time".into());
                }
                if let Some(since) = since {
                    instant(since)?;
                }
            }
            Change::Renew => {
                if self.subject != a.root {
                    return Err("ACC-032: only root can renew its codes".into());
                }
                terms["generation"] = json!(a.codes.generation);
            }
            _ => {}
        }
        Ok(terms)
    }

    pub(super) fn requirement(
        &self,
        state: &State,
        change: &Change<'_>,
    ) -> Result<conduit_controller::confirmation::Requirement> {
        use conduit_controller::confirmation::{Effect, Requirement};
        let a = state.trust.active()?;
        let subject = self.subject;
        let requester = self.who.client();
        let revoking = match change {
            Change::Revoke { key, .. }
            | Change::Remove {
                revoke: Some(key), ..
            } => Some(*key),
            _ => None,
        };
        let own_device = revoking.is_some_and(|id| {
            subject != a.root
                && a.keys
                    .get(id)
                    .is_some_and(|k| k.owner.as_deref() == Some(requester))
        });
        let required = match change {
            Change::Freeze(id) => {
                *id != requester
                    && self.who.interface == subject
                    && a.clients
                        .iter()
                        .filter(|(_, c)| c.interface == subject && a.client_status(c) == "active")
                        .all(|(other, _)| other == requester || other == id)
            }
            Change::FreezeInterface => false,
            Change::Remove { client, revoke, .. } => {
                *client != requester || revoke.is_some() && !own_device
            }
            Change::Revoke { reason, .. } => *reason != "routine" || !own_device,
            _ => true,
        };
        if let Some(target) = revoking
            && subject == a.root
            && a.key_status(key(a, subject, target)?) == "active"
            && a.valid_roots() == 1
        {
            return Err("CNF-005: conflict with the last valid root key".into());
        }
        Requirement::default().with(
            if subject == a.root && (revoking.is_some() || matches!(change, Change::Enroll { .. })
                || matches!(change,Change::Admit{join,..} if a.pending.get(*join).is_some_and(|j|j.confirmer.is_some())))
            {
                Effect::RootKey
            } else if required {
                Effect::Signed
            } else {
                Effect::Ordinary
            },
        )
    }

    pub(super) fn authorize(
        &self,
        state: &State,
        change: &Change<'_>,
        signed: Option<&ApprovalAtUse<'_>>,
        now: Time,
    ) -> Result<()> {
        let requirement = self.requirement(state, change)?;
        let Some(s) = signed else {
            return if requirement.signed() {
                Err(NEED.into())
            } else {
                Ok(())
            };
        };
        let a = state.trust.active()?;
        let subject = self.subject;
        let revoking = match change {
            Change::Revoke { key, .. }
            | Change::Remove {
                revoke: Some(key), ..
            } => Some(*key),
            _ => None,
        };
        grant(state, s.signer, s.grant, change.operation())?;
        if matches!(
            change,
            Change::Remove {
                revoke: Some(_),
                ..
            }
        ) {
            grant(state, s.signer, s.grant, "revoke-confirmer.v1")?;
        }
        if matches!(change, Change::Invite { .. })
            && (s.signer.interface() != a.root
                || invitation::root_grant(state, self, now)?["id"] != s.grant)
        {
            return Err(NEED.into());
        }
        let signer = key(a, s.signer.interface(), s.key).map_err(|_| NEED)?;
        let hardware = requirement.hardware();
        let lost = match change {
            Change::Freeze(id) | Change::Thaw(id) | Change::Remove { client: id, .. } => Some(*id),
            _ => None,
        };
        if a.key_status(signer) != "active"
            || revoking == Some(s.key)
            || lost.is_some() && signer.owner.as_deref() == lost
            || signer.interface != a.root
                && (signer.interface != subject
                    || matches!(
                        change,
                        Change::Enroll { .. } | Change::Admit { .. } | Change::Invite { .. }
                    ))
            || hardware && signer.class == Class::Software
            || s.signed_at > now
            || s.expires <= now
            || s.revision != digest(canonical(&self.terms(state, change, now)?)?)
            || a.unfinished.get(s.decision).is_none_or(|u| {
                u.key.as_deref() != Some(s.key)
                    || !u.clients.contains(self.who.client())
                    || !u.clients.contains(s.signer.client())
            })
            || a.approvals.contains_key(s.decision)
        {
            return Err(NEED.into());
        }
        Ok(())
    }
}

fn revoke(state: &mut State, id: &str, reason: &str, since: Option<&str>, now: Time) -> Result<()> {
    let a = state.trust.active_mut()?;
    let suspected_since = if reason == "compromise" {
        let k = a.keys.get(id).ok_or("CNF-005: unknown key")?;
        let when = since.unwrap_or(&k.enrolled_at);
        Some(when.to_owned())
    } else {
        None
    };
    a.revoke(
        id,
        Revocation {
            at: timestamp(now),
            reason: reason.into(),
            suspected_since: suspected_since.clone(),
        },
    )?;
    if let Some(since) = suspected_since {
        let close = a.compromise(id, &since)?;
        for o in &mut state.objects {
            if o["kind"] == "Conduit" && o["id"].as_str().is_some_and(|v| close.contains(v)) {
                o["open"] = json!(false);
                o["state"] = json!("registered");
            }
        }
    }
    Ok(())
}

pub(super) fn apply(
    state: &mut State,
    m: Management<'_>,
    change: Change<'_>,
    approval: Option<ApprovalAtUse<'_>>,
    now: Time,
    draws: &mut Draws,
) -> Result<(Value, Option<PrivateCodes>, Option<invitation::Handoff>)> {
    let terms = m.terms(state, &change, now)?;
    m.authorize(state, &change, approval.as_ref(), now)?;
    let subject = m.subject;
    let name = state
        .objects
        .iter()
        .find(|o| o["id"] == subject)
        .ok_or(NEED)?["name"]
        .clone();
    let interface = json!({"kind":"Interface","id":subject,"name":name});
    let record = draws.fresh(state)?;
    let a = state.trust.active_mut()?;
    let mut notice = json!({
        "id":record, "operation":change.operation(), "interface":m.who.interface,
        "subject":subject, "client":m.who.client, "grant":m.grant,
        "time":timestamp(now), "channel":"local",
        "checked":["effective-user","cdhash","request-v1"]
    });
    let decision = if let Some(s) = &approval {
        if !state.allocated_ids.contains(s.decision) {
            return Err(NEED.into());
        }
        let changes = if matches!(
            change,
            Change::Admit { .. } | Change::Enroll { .. } | Change::Renew
        ) {
            vec![record.clone()]
        } else {
            vec![]
        };
        a.approvals.insert(
            s.decision.into(),
            Approval {
                revision: s.act_hash.unwrap_or(s.revision).into(),
                signer: s.key.into(),
                signed_at: timestamp(s.signed_at),
                paused: false,
                founding: false,
                changes,
                grants: BTreeMap::new(),
            },
        );
        a.unfinished.remove(s.decision);
        notice["signer"] = json!({
            "keyId":s.key, "class":a.keys[s.key].class,
            "client":s.signer.client, "approvalId":s.decision,"grant":s.grant
        });
        Some(s.decision)
    } else {
        None
    };
    let mut private = None;
    let mut handoff = None;
    let result = match change {
        Change::Invite { expires } => {
            let (receipt, pending) =
                invitation::issue(state, &m, decision.ok_or(NEED)?, expires, draws)?;
            handoff = Some(pending);
            receipt
        }
        Change::Admit { join, name, .. } | Change::Enroll { join, name, .. } => {
            let j = a.pending.remove(join).ok_or(NEED)?;
            let signed = decision.ok_or(NEED)?.to_owned();
            notice["enrollment"] = json!(join);
            notice["step"] = terms["verified"]["step"].clone();
            notice["idBound"] = json!(j.id);
            a.evidence.insert(join.into(), j.evidence);
            if let Change::Enroll { owner, .. } = change {
                a.keys.insert(
                    j.id.clone(),
                    Key {
                        evidence: join.into(),
                        enrolled_at: timestamp(now),
                        interface: subject.into(),
                        name: name.into(),
                        public_key: j.public_key,
                        owner: owner.map(str::to_owned),
                        enrollment: signed,
                        class: j.class,
                        revoked: None,
                    },
                );
                json!({
                    "interface":interface,
                    "confirmer":{"id":j.id, "name":name, "kind":"device-p256",
                        "status":"active","class":j.class}
                })
            } else {
                if let Some(key) = j.confirmer {
                    notice["confirmerId"] = json!(key.id);
                    a.evidence.insert(key.id.clone(), key.evidence);
                    a.keys.insert(
                        key.id.clone(),
                        Key {
                            evidence: key.id,
                            enrolled_at: timestamp(now),
                            interface: subject.into(),
                            name: name.into(),
                            public_key: key.public_key,
                            owner: Some(j.id.clone()),
                            enrollment: signed.clone(),
                            class: Class::HardwareClaimed,
                            revoked: None,
                        },
                    );
                }
                a.clients.insert(
                    j.id.clone(),
                    Client {
                        evidence: join.into(),
                        interface: subject.into(),
                        name: name.into(),
                        public_key: j.public_key,
                        program: j.program,
                        admission: signed,
                        frozen: false,
                        removed: false,
                        last_use: None,
                        generation: a.fence,
                    },
                );
                json!({"client":{"id":j.id,"name":name,"interface":interface}})
            }
        }
        Change::Remove {
            client,
            name,
            revoke: other,
        } => {
            a.cut_client(client, true)?;
            notice["removed"] = json!(client);
            if let Some(k) = other {
                revoke(state, k, "routine", None, now)?;
                notice["revoked"] = json!({"keyId":k,"revokedAt":timestamp(now)});
            }
            json!({"client":{"id":client,"name":name,"interface":interface}})
        }
        Change::Thaw(_) | Change::Freeze(_) | Change::FreezeInterface => {
            let ids = match change {
                Change::Thaw(id) | Change::Freeze(id) => vec![id.to_owned()],
                _ => a
                    .clients
                    .iter()
                    .filter(|(_, c)| c.interface == subject && !c.removed)
                    .map(|(k, _)| k.clone())
                    .collect(),
            };
            let mut affected = vec![];
            for id in ids {
                if matches!(change, Change::Thaw(_)) {
                    a.clients.get_mut(&id).ok_or(NEED)?.frozen = false
                } else {
                    a.cut_client(&id, false)?
                }
                affected.push(json!({
                "id":id,
                "state":a.client_status(&a.clients[&id])}));
            }
            notice["clients"] = json!(affected);
            json!({"clients":affected})
        }
        Change::Revoke { key, reason, since } => {
            revoke(state, key, reason, since, now)?;
            notice["revoked"] = json!({
                "keyId":key,
                "reason":reason,
                "revokedAt":timestamp(now)});
            json!({"keyId":key,"revokedAt":timestamp(now)})
        }
        Change::Renew => {
            let generation = draws.fresh(state)?;
            let a = state.trust.active_mut()?;
            let (codes, batch) = recovery::issue(&a.controller, &generation, draws)?;
            a.codes = codes;
            a.recovery = None;
            notice["generation"] = json!(generation);
            private = Some(batch);
            json!({"generation":generation})
        }
    };
    let a = state.trust.active_mut()?;
    notice["onlyRootKey"] = json!(a.valid_roots() == 1);
    a.notices.push(notice);
    Ok((result, private, handoff))
}

impl Writer<'_> {
    /// Apply the transition only after re-resolving the complete identity
    /// change under the writer. The private batch is never a retained output.
    #[cfg(test)]
    pub(super) fn change(
        &mut self,
        m: Management<'_>,
        change: Change<'_>,
        approval: Option<ApprovalAtUse<'_>>,
        now: Time,
    ) -> Result<(Value, Option<PrivateCodes>)> {
        self.update(|state| {
            apply(state, m, change, approval, now, &mut Draws::Live).map(|(v, b, _)| (v, b))
        })
    }
}
