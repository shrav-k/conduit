//! IFC-064 row 14 and IFC-068. The store keeps a redemption verifier.
//! Losing the writer before private delivery requires a new signed issue.
use super::*;
use conduit_controller::access::{current_management_grant, unexpired};
use p256::elliptic_curve::zeroize::Zeroizing;

const DENIED: &str = "PND-017: this evidence is unavailable. No repair is safe to disclose.";

// Check the authenticated Interface before asking the controller for any
// protected items. The controller checks the client independently.
pub(super) fn admission_reader<'a>(
    authority: &Authority,
    who: &'a Principal,
    issuance: Option<&str>,
) -> Result<&'a str> {
    let root = who.interface() == authority.root;
    if !root || issuance.is_some() {
        return Err(DENIED.into());
    }
    Ok(who.client())
}

// The producer pins both the login declaration reference and its resolved
// verification page at issuance. Never resolve an old reference in a new
// installation or inherit the readers of a neighboring item.
pub(super) fn action(
    state: &State,
    who: &Principal,
    id: &str,
    issuance: Option<&str>,
    now: Time,
) -> Result<Value> {
    who.recheck(state)?;
    let a = state.trust.active()?;
    if let Some(entry) = state.pending_actions.get(id)
        && entry["action"]["kind"] == "admission"
    {
        let reader = admission_reader(a, who, issuance)?;
        return conduit_controller::admission::evidence(state, id, reader, &timestamp(now))
            .ok_or_else(|| DENIED.into());
    }
    let root = who.interface() == a.root;
    let mut items = vec![];
    for entry in a.protected.get(id).ok_or(DENIED)? {
        match entry {
            ProtectedItem::Device {
                issuance: issued,
                initiator,
                attempt,
                pinned_login,
                verification_page,
                code,
                current,
            } if (root || initiator == who.interface())
                && issuance.is_none_or(|target| target == issued) =>
            {
                items.push(json!({"current":current,"issuanceId":issued,"verificationPage":verification_page,
                    "item":{"kind":"code","where":pinned_login,"proves":attempt,"value":code}}));
            }
            ProtectedItem::Machine { item, current } if root && issuance.is_none() => {
                items.push(json!({"current":current,"item":item}));
            }
            _ => (),
        }
    }
    if items.is_empty() {
        return Err(DENIED.into());
    }
    Ok(json!({"items":items}))
}
const GRANT: &str = "ACC-033: root needs a current management grant for client invitations";
const OP: &str = "invite-client.v1";

pub(super) fn root_grant<'s>(state: &'s State, m: &Management<'_>, now: Time) -> Result<&'s Value> {
    let a = state.trust.active()?;
    let at = timestamp(now);
    state
        .objects
        .iter()
        .filter(|o| o["kind"] == "Conduit")
        .filter(|g| {
            g["id"].as_str().is_some_and(|id| {
                (m.who.interface() != a.root || id == m.grant)
                    && current_management_grant(state, &a.root, id, OP)
            }) && unexpired(g, &at)
        })
        .min_by_key(|g| g["id"].as_str())
        .ok_or_else(|| GRANT.into())
}

fn predecessor<'a>(a: &'a Authority, subject: &str) -> Result<Option<&'a str>> {
    let mut ids = a
        .invitations
        .values()
        .filter(|i| i.subject == subject)
        .filter_map(|i| i.issuance.as_ref().map(|binding| binding.id.as_str()))
        .chain(
            a.pending
                .values()
                .filter(|j| j.subject == subject)
                .filter_map(|j| j.invitation.as_ref().map(|o| o.id.as_str())),
        );
    let old = ids.next();
    if ids.next().is_some() {
        return Err("ACC-037: inconsistent outstanding invitations".into());
    }
    Ok(old)
}

pub(super) fn terms(state: &State, m: &Management<'_>, expires: Time, now: Time) -> Result<Value> {
    let a = state.trust.active()?;
    if now >= expires {
        return Err("CNF-001: obtain a fresh invitation approval".into());
    }
    let root = root_grant(state, m, now)?;
    Ok(
        json!({"interfaceId":m.subject,"purpose":Purpose::EnrollClient,"expires":timestamp(expires),
        "previousInvitationId":predecessor(a,m.subject)?,"root":a.root,"rootGrant":root["id"]}),
    )
}

pub(super) struct Handoff {
    id: String,
    previous: Option<String>,
    code: Zeroizing<String>,
    expires: Time,
}

#[derive(Default)]
pub(crate) struct Handoffs(BTreeMap<String, Handoff>);

impl Handoffs {
    pub(super) fn publish(&mut self, mut delivery: Handoff, now: Time) {
        self.0.retain(|_, v| v.expires > now);
        if let Some(id) = delivery.previous.take() {
            self.0.remove(&id);
        }
        self.0.insert(delivery.id.clone(), delivery);
    }
}

pub(super) fn issue(
    state: &mut State,
    m: &Management<'_>,
    approval: &str,
    expires: Time,
    draws: &mut Draws,
) -> Result<(Value, Handoff)> {
    let id = draws.fresh(state)?;
    let code = Zeroizing::new(draws.nonce()?);
    let a = state.trust.active_mut()?;
    let previous = predecessor(a, m.subject)?.map(str::to_owned);
    if let Some(old) = &previous {
        a.invitations
            .retain(|_, i| i.issuance.as_ref().is_none_or(|o| o.id != *old));
        a.pending
            .retain(|_, j| j.invitation.as_ref().is_none_or(|o| o.id != *old));
    }
    let binding = Issuance {
        id: id.clone(),
        installation: a.controller.clone(),
        requester: m.who.client().into(),
        generation: a.clients[m.who.client()].generation,
        grant: m.grant.into(),
        approval: approval.into(),
        delivered: false,
    };
    let delivery = install(a, binding, m.subject, expires, code, previous)?;
    Ok((
        json!({"invitationId":id,"interfaceId":m.subject,"expires":timestamp(expires)}),
        delivery,
    ))
}

fn install(
    a: &mut Authority,
    binding: Issuance,
    subject: &str,
    expires: Time,
    code: Zeroizing<String>,
    previous: Option<String>,
) -> Result<Handoff> {
    let id = binding.id.clone();
    if a.invitations
        .insert(
            digest(code.as_bytes()),
            Invitation {
                subject: subject.into(),
                purpose: Purpose::EnrollClient,
                expires: timestamp(expires),
                challenge: None,
                issuance: Some(binding),
            },
        )
        .is_some()
    {
        return Err("CLT-010: duplicate invitation verifier".into());
    }
    Ok(Handoff {
        id,
        code,
        expires,
        previous,
    })
}

/// Stage only the verifier with the published Interface. The writer releases
/// the private half after commit and drops it on every uncertain outcome.
pub(super) fn created(
    state: &mut State,
    who: &Principal,
    approval: &str,
    reply: &Value,
    draws: &mut Draws,
) -> Result<Vec<Handoff>> {
    let mut deliveries = vec![];
    for item in reply["invitations"].as_array().into_iter().flatten() {
        let subject = item["interface"].as_str().ok_or(DENIED)?;
        let id = item["reference"].as_str().ok_or(DENIED)?;
        let expires = instant(item["expiry"].as_str().ok_or(DENIED)?)?.with_timezone(&Utc);
        let proposal = state
            .pending_actions
            .get(reply["proposalId"].as_str().ok_or(DENIED)?)
            .ok_or(DENIED)?;
        let answer = &proposal["action"]["answer"];
        if answer["approvalId"] != approval
            || answer["client"] != who.client()
            || !live_interface(state, subject)
            || !state.allocated_ids.insert(id.into())
        {
            return Err(DENIED.into());
        }
        let a = state.trust.active_mut()?;
        let binding = Issuance {
            id: id.into(),
            installation: a.controller.clone(),
            requester: who.client().into(),
            generation: a.clients[who.client()].generation,
            grant: answer["route"].as_str().ok_or(DENIED)?.into(),
            approval: approval.into(),
            delivered: false,
        };
        deliveries.push(install(
            a,
            binding,
            subject,
            expires,
            Zeroizing::new(draws.nonce()?),
            None,
        )?);
    }
    Ok(deliveries)
}

fn creation_recipient(state: &State, who: &Principal, origin: &Issuance, i: &Invitation) -> bool {
    live_interface(state, &i.subject)
        && state.pending_actions.values().any(|p| {
            let answer = &p["action"]["answer"];
            p["action"]["kind"] == "creation"
                && answer["value"] == "applied"
                && answer["approvalId"] == origin.approval
                && answer["actor"] == who.interface()
                && answer["client"] == who.client()
                && answer["route"] == origin.grant
                && p["invitations"].as_array().is_some_and(|items| {
                    items
                        .iter()
                        .any(|v| v["interface"] == i.subject && v["reference"] == origin.id)
                })
        })
        && state.objects.iter().any(|p| {
            p["id"] == origin.grant
                && p["consumer"].get("id").unwrap_or(&p["consumer"]) == who.interface()
                && p["open"] == true
                && p["state"] == "ready"
                && conduit_controller::grants::includes(
                    p,
                    &format!("{}#approve-creation.v1", conduit_controller::grants::CORE),
                )
        })
}

pub(super) fn current(a: &Authority, origin: &Issuance) -> bool {
    origin.installation == a.controller
        && a.approvals.get(&origin.approval).is_some_and(|p| !p.paused)
}

fn delivery(
    state: &State,
    who: &Principal,
    id: &str,
    now: Time,
    i: &Invitation,
    delivered: bool,
) -> Result<()> {
    who.recheck(state)?;
    let a = state.trust.active()?;
    let origin = i.issuance.as_ref().ok_or(DENIED)?;
    if origin.id != id
        || !current(a, origin)
        || origin.delivered != delivered
        || origin.requester != who.client()
        || origin.generation != a.clients[who.client()].generation
        || i.purpose != Purpose::EnrollClient
        || i.challenge.is_some()
        || now >= instant(&i.expires)?
        || !(i.subject == who.interface()
            && current_management_grant(state, &i.subject, &origin.grant, OP)
            || creation_recipient(state, who, origin, i))
        || !state
            .objects
            .iter()
            .any(|o| o["id"] == origin.grant && unexpired(o, &timestamp(now)))
    {
        return Err(DENIED.into());
    }

    Ok(())
}

/// Check a queued reply against the same issuance and active grant.
/// Never fetch the one-time value again.
pub(super) fn releasing(state: &State, who: &Principal, id: &str, now: Time) -> Result<()> {
    let i = state
        .trust
        .active()?
        .invitations
        .values()
        .find(|i| i.issuance.as_ref().is_some_and(|origin| origin.id == id))
        .ok_or(DENIED)?;
    delivery(state, who, id, now, i, true)
}

pub(super) fn releasing_enrollment(
    state: &State,
    who: &Principal,
    id: &str,
    now: Time,
) -> Result<()> {
    who.recheck(state)?;
    let a = state.trust.active()?;
    if a.root != who.interface() {
        return Err(DENIED.into());
    }
    if a.evidence.contains_key(id) {
        return Ok(());
    }
    let j = a.pending.get(id).ok_or(DENIED)?;
    if now >= instant(&j.expires)?
        || j.invitation
            .as_ref()
            .is_some_and(|origin| !current(a, origin))
    {
        return Err(DENIED.into());
    }
    Ok(())
}

pub(super) fn read_record(a: &mut Authority, who: &Principal, now: Time, outcome: &str) {
    a.notices.push(
        json!({"rule":"PND-017","exchange":"evidence","outcome":outcome,"interface":who.interface(),
        "client":who.client(),"time":timestamp(now)}),
    );
}

pub(super) fn deliver(
    state: &mut State,
    who: &Principal,
    id: &str,
    now: Time,
    verifier: &str,
) -> Result<()> {
    who.recheck(state)?;
    let a = state.trust.active()?;
    let i = a.invitations.get(verifier).ok_or(DENIED)?;
    delivery(state, who, id, now, i, false)?;
    let a = state.trust.active_mut()?;
    a.invitations
        .get_mut(verifier)
        .and_then(|i| i.issuance.as_mut())
        .ok_or(DENIED)?
        .delivered = true;
    read_record(a, who, now, "succeeded");
    Ok(())
}

impl Handoff {
    #[cfg(any(test, feature = "portable"))]
    pub(super) fn take(
        self,
        state: &mut State,
        who: &Principal,
        now: Time,
    ) -> Result<Zeroizing<String>> {
        deliver(state, who, &self.id, now, &digest(self.code.as_bytes()))?;
        Ok(self.code)
    }
}

impl Writer<'_> {
    fn take_invitation(&mut self, who: &Principal, id: &str, now: Time) -> Result<Value> {
        // Preflight only the verifier. Consume the private half after the
        // delivery decision commits, while still holding the same writer.
        let verifier = self
            .store
            .handoffs
            .0
            .get(id)
            .map(|h| digest(h.code.as_bytes()))
            .ok_or(DENIED)?;
        self.update(|state| deliver(state, who, id, now, &verifier))?;

        let mut delivery = self.store.handoffs.0.remove(id).ok_or(DENIED)?;
        let mut out = json!({});
        out["invitation"] = Value::String(std::mem::take(&mut *delivery.code));
        Ok(out)
    }

    pub(super) fn private_evidence(
        &mut self,
        who: &Principal,
        input: &Value,
        now: Time,
    ) -> Result<Value> {
        let invalid = "IFC-068: expected one evidence reference";
        if let Some(action_id) = input.get("action") {
            let id = action_id
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or(invalid)?;
            let issuance = input
                .get("issuanceId")
                .map(|v| v.as_str().filter(|s| !s.is_empty()).ok_or(invalid))
                .transpose()?;
            if input.as_object().ok_or(invalid)?.len() != 1 + usize::from(issuance.is_some()) {
                return Err(invalid.into());
            }
            return self.update_with_feed(|state, batch| {
                read_action(state, batch, who, id, issuance, now)
            })?;
        }
        let fields = input.as_object().filter(|m| m.len() == 1).ok_or(invalid)?;
        let (kind, v) = fields.iter().next().ok_or(invalid)?;
        let id = v.as_str().filter(|id| !id.is_empty()).ok_or(invalid)?;
        let result = match kind.as_str() {
            "invitationId" => self.take_invitation(who, id, now),
            "enrollment" => self.enrollment_evidence(who, id, now),
            _ => Err(invalid.into()),
        };
        if result.as_ref().err().map(String::as_str) == Some(DENIED) {
            self.update(|state| {
                who.recheck(state)?;
                read_record(state.trust.active_mut()?, who, now, "refused");
                Ok(())
            })?;
        }
        result
    }

    fn enrollment_evidence(&mut self, who: &Principal, id: &str, now: Time) -> Result<Value> {
        let state = self.store.snapshot()?;
        who.recheck(&state)?;
        let a = state.trust.active()?;
        if who.interface() != a.root {
            return Err(DENIED.into());
        }
        let spent = if a.evidence.contains_key(id) {
            Some(self.evidence(who, id)?)
        } else {
            None
        };
        drop(state);
        self.update(|state| {
            let result = if let Some(receipt) = spent {
                receipt
            } else {
                pending_evidence(state, who, id, now)?
            };
            let a = state.trust.active_mut()?;
            read_record(a, who, now, "succeeded");
            a.notices.last_mut().ok_or(DENIED)?["enrollment"] = json!(id);
            Ok(result)
        })
    }
}

pub(super) fn pending_evidence(
    state: &mut State,
    who: &Principal,
    id: &str,
    now: Time,
) -> Result<Value> {
    releasing_enrollment(state, who, id, now)?;
    let a = state.trust.active_mut()?;
    let j = a.pending.get_mut(id).ok_or(DENIED)?;
    let point = B64.decode(&j.public_key).map_err(|_| DENIED)?;
    let fingerprint = digest(point);
    let mut facts = json!({"interfaceId":j.subject,"kind":"device-p256","publicKey":j.public_key});
    if j.purpose == Purpose::EnrollClient {
        facts["clientId"] = json!(j.id);
        if let Some(key) = &j.confirmer {
            facts["confirmer"] = json!({"kind":"device-p256","publicKey":key.public_key,"class":Class::HardwareClaimed});
        }
    }
    j.readers
        .insert(who.client().into(), a.clients[who.client()].generation);
    Ok(json!({"items":[
        {"current":true,"item":{"kind":"fact","where":"enrollment","proves":id,"value":facts}},
        {"current":true,"item":{"kind":"fingerprint","where":"enrollment","proves":id,"value":&fingerprint[..8]}}
    ]}))
}

/// Audit in the writer transaction. An ordinary denial is a result so its
/// record can commit without disclosing any evidence.
pub(super) fn read_action(
    state: &mut State,
    batch: &mut Batch,
    who: &Principal,
    id: &str,
    issuance: Option<&str>,
    now: Time,
) -> Result<Result<Value>> {
    who.recheck(state)?;
    conduit_controller::admission::expire_with_feed(state, batch, &timestamp(now));
    let result = action(state, who, id, issuance, now);
    let machine = state
        .pending_actions
        .get(id)
        .is_some_and(|e| e["action"]["kind"] == "admission");
    if machine && result.is_ok() {
        conduit_controller::admission::mark_reviewed(state, id, who.client())?;
    }
    let a = state.trust.active_mut()?;
    read_record(
        a,
        who,
        now,
        if result.is_ok() {
            "succeeded"
        } else {
            "refused"
        },
    );
    let known = machine || a.protected.contains_key(id);
    let notice = a.notices.last_mut().ok_or(DENIED)?;
    notice["actionRead"] = json!(true);
    if known {
        notice["pendingAction"] = json!(id);
    }
    Ok(result)
}
