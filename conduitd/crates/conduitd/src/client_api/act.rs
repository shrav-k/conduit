//! CNF-013 through CNF-017. The durable document contains the participants
//! that can void a decision and the completed invocation. Prompt, possession
//! of the final token and the signed answer live only for this writer lease.
use super::*;
use conduit_controller::Context;
use conduit_controller::confirmation::{self, Resolved, Verified};
use p256::elliptic_curve::subtle::ConstantTimeEq;

const NEED: &str = "CNF-001: obtain a fresh approval for these exact terms from an eligible key";
const REPEAT: &str = "OPS-032: a matching request is already pending or complete";

pub struct Confirmation<'a> {
    pub context: &'a Context,
    pub who: &'a Principal,
    pub operation: &'a Operation,
    pub key: Option<&'a str>,
}
pub struct Proof<'a> {
    pub challenge: &'a str,
    pub token: &'a str,
}
pub struct Execution {
    pub invocation: String,
    pub output: Value,
    pub codes: Option<PrivateCodes>,
}

#[derive(Default)]
pub(crate) struct Pending(BTreeMap<String, Arc<Issued>>);

pub(super) struct Issued {
    pub(super) request: Operation,
    pub(super) archive: Option<Arc<conduit_controller::source::Reviewed>>,
    pub(super) private_value: Option<p256::elliptic_curve::zeroize::Zeroizing<String>>,
    call: dispatch::Call,
    key: Option<String>,
    requester: Principal,
    issued_at: Time,
    target: Value,
    challenge_grant: String,
    identity_revision: String,
    challenge: Value,
    program_check: &'static str,
    token_hash: [u8; 32],
    match_number: String,
    // A restart discards both this lock and the challenge it protects.
    wrong_pick: std::sync::atomic::AtomicBool,
    expires: Time,
    answer: Option<(Answer, Time, Principal)>,
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Answer {
    challenge_id: String,
    act_hash: String,
    requester: String,
    expires: String,
    nonce: String,
    prompt_ref: String,
    decision: String,
    client: String,
    key_id: String,
    #[serde(
        default,
        deserialize_with = "selection",
        skip_serializing_if = "Option::is_none"
    )]
    pick: Option<String>,
    #[serde(skip_serializing)]
    signature: String,
}

// An explicit null must never verify as a signed answer with no pick.
fn selection<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<Option<String>, D::Error> {
    String::deserialize(d).map(Some)
}

fn display(act: &Value, expires: Time) -> Result<(String, String)> {
    let hash = digest(canonical(&json!(["act-v1", act]))?);
    // CNF-013 binds the complete resolution. Display grant terms without
    // the compiled schemas and package material used to evaluate them.
    let mut visible = act.clone();
    let grant_summary = |grant: &mut Value| {
        if let Some(fields) = grant.as_object_mut() {
            fields.retain(|key, _| {
                matches!(
                    key.as_str(),
                    "id" | "kind"
                        | "name"
                        | "revision"
                        | "consumer"
                        | "target"
                        | "operations"
                        | "limits"
                        | "operationLimits"
                        | "filters"
                        | "protocol"
                        | "expires"
                        | "open"
                        | "local_name"
                        | "restrictions"
                        | "constraints"
                        | "budget"
                )
            });
        }
    };
    let summarize = |act: &mut Value| {
        if let Some(grant) = act.pointer_mut("/constraints/opening") {
            grant_summary(grant);
        }
        if let Some(paths) = act.get_mut("conduits").and_then(Value::as_array_mut) {
            for path in paths {
                if let Some(grant) = path.get_mut("terms") {
                    grant_summary(grant);
                }
            }
        }
    };
    summarize(&mut visible);
    if let Some(parts) = visible.get_mut("parts").and_then(Value::as_array_mut) {
        for part in parts {
            summarize(part);
        }
    }
    if let Some(routes) = visible
        .pointer_mut("/constraints/creation/routes")
        .and_then(Value::as_object_mut)
    {
        for grant in routes.values_mut() {
            grant_summary(grant);
        }
    }
    let terms = String::from_utf8(canonical(&visible)?).map_err(|_| NEED)?;
    let prompt = format!(
        "{} {}. Expires {}. Resolved terms {}",
        act["operation"].as_str().ok_or(NEED)?,
        act["effects"][0].as_str().ok_or(NEED)?,
        timestamp(expires),
        terms
    );
    Ok((hash, prompt))
}

impl Issued {
    fn id(&self) -> &str {
        self.challenge["challengeId"].as_str().expect("issued ID")
    }

    fn verify<'a>(
        &'a self,
        plan: &Resolved,
        state: &State,
        who: &'a Principal,
        answer: &'a Answer,
        signed_at: Time,
        now: Time,
    ) -> Result<ApprovalAtUse<'a>> {
        who.recheck(state)?;
        let a = state.trust.active()?;
        self.requester.recheck(state)?;
        let requester = self.requester.client();
        let recipient = if self.request.operation == "invite-client.v1" {
            &a.root
        } else {
            self.requester.interface()
        };
        let participant = a.unfinished.get(self.id()).ok_or(NEED)?;
        if now >= self.expires
            || signed_at > now
            || signed_at < self.issued_at
            || recipient != who.interface()
            || (!self.request.guest()
                && self.request.operation != "invite-client.v1"
                && who.client() != requester)
            || self.challenge["requester"] != requester
            || answer.client != who.client()
            || !participant.clients.contains(requester)
            || answer.challenge_id != self.id()
            || !matches!(answer.decision.as_str(), "approve" | "deny")
        {
            return Err(NEED.into());
        }
        if self.request.guest()
            && answer.decision == "approve"
            && !conduit_controller::admission::reviewed(
                state,
                self.request.inputs["action"].as_str().ok_or(NEED)?,
                who.client(),
                &plan.terms["constraints"]["actionRevision"],
            )
        {
            return Err(NEED.into());
        }
        let data = serde_json::to_value(answer).map_err(|_| NEED)?;
        for field in ["actHash", "requester", "expires", "nonce", "promptRef"] {
            if data[field] != self.challenge[field] {
                return Err(NEED.into());
            }
        }
        let key = a.keys.get(&answer.key_id).ok_or(NEED)?;
        if key.interface != who.interface() || a.key_status(key) != "active" {
            return Err(NEED.into());
        }
        verify(
            &key.public_key,
            &canonical(&json!(["answer-v1", data]))?,
            &answer.signature,
        )
        .map_err(|_| NEED)?;
        let requirement = plan.requirement;
        let (hash, prompt) = display(&plan.terms, self.expires)?;
        if hash != answer.act_hash
            || self.challenge["prompt"] != prompt
            || self.challenge["requiredKeyClass"] != requirement.required_class()
            || self.challenge["destroysData"] != requirement.destroys_data()
            || requirement.hardware() && key.class == Class::Software
        {
            return Err(NEED.into());
        }
        // IFC-069 and CNF-015. A malformed or unsigned answer cannot lock
        // another device. Only the requester can dismiss a locked challenge.
        let cross = self.request.guest() && who.client() != requester;
        if self.wrong_pick.load(std::sync::atomic::Ordering::Relaxed)
            && (cross || answer.decision != "deny")
        {
            return Err(NEED.into());
        }
        if cross && answer.decision == "approve" {
            let pick = answer.pick.as_ref().ok_or(NEED)?;
            if pick != &self.match_number {
                self.wrong_pick
                    .store(true, std::sync::atomic::Ordering::Relaxed);
                return Err(NEED.into());
            }
        } else if answer.pick.is_some() {
            return Err(NEED.into());
        }
        Ok(ApprovalAtUse {
            signer: who,
            key: &answer.key_id,
            grant: self.challenge_grant.as_str(),
            decision: self.id(),
            act_hash: Some(&answer.act_hash),
            revision: &self.identity_revision,
            signed_at,
            expires: self.expires,
        })
    }
}

fn note(plan: &Resolved, id: &str, phase: &str, now: Time, check: &str) -> Value {
    let v = &plan.terms;
    json!({"time":timestamp(now),"interface":v["interface"],"caller":v["caller"],
        "client":v["client"],"requester":v["client"],"subject":v["targets"].as_array().and_then(|t|t.last()).map(|t|&t["id"]),
        "target":v["targets"][0]["id"],"exchange":v["exchange"],"operation":v["operation"],"grant":v["conduits"][0]["id"],
        "revision":v["conduits"][0]["revision"],"approvalId":id,"rule":"CNF-017",
        "channel":"local","checked":["effective-user",check,"request-v1"],"phase":phase})
}

impl Confirmation<'_> {
    fn resolve(
        &self,
        state: &State,
        now: Time,
        issued_at: Time,
        directory: &std::path::Path,
        archive: &Option<Arc<conduit_controller::source::Reviewed>>,
        call: &dispatch::Call,
    ) -> Result<Resolved> {
        if private::is_exchange(self.operation) {
            return private::resolve(state, self);
        }
        if self.operation.route.is_empty() && self.operation.operation == "task" {
            return task::resolve(state, self, now);
        }
        if !self.operation.identity() {
            return dispatch::preview(state, self, now, directory, archive, call);
        }
        let plan = self
            .operation
            .plan_at(state, self.context, self.who, now, issued_at)?;
        if plan.prior(state, self.key)?.is_some() {
            return Err(REPEAT.into());
        }
        let (requirement, terms) = plan.resolve(state, self.key, now)?;
        Ok(Resolved { requirement, terms })
    }
}

impl Pending {
    pub(super) fn for_task(&self, task: &str) -> Vec<String> {
        self.0
            .iter()
            .filter(|(_, p)| {
                p.request.operation == "task"
                    && p.request.route.is_empty()
                    && p.request.inputs["taskId"] == task
            })
            .map(|(id, _)| id.clone())
            .collect()
    }
    pub(super) fn proof(
        &self,
        request: &Confirmation<'_>,
        proof: Option<&Proof<'_>>,
    ) -> Option<Arc<Issued>> {
        let proof = proof?;
        self.0
            .get(proof.challenge)
            .filter(|p| {
                p.request == *request.operation
                    && p.key.as_deref() == request.key
                    && bool::from(p.token_hash.ct_eq(&Sha256::digest(proof.token)))
            })
            .cloned()
    }
    pub(super) fn issued(&self, id: &str) -> Result<&Issued> {
        self.0.get(id).map(AsRef::as_ref).ok_or_else(|| NEED.into())
    }
    pub(super) fn seal(
        &mut self,
        id: &str,
        input: p256::elliptic_curve::zeroize::Zeroizing<String>,
    ) -> Result<()> {
        let issued = self.0.get_mut(id).and_then(Arc::get_mut).ok_or(NEED)?;
        issued.private_value = Some(input);
        Ok(())
    }
    pub(super) fn forget(&mut self, id: &str) {
        self.0.remove(id);
    }
}

impl Issued {
    pub(super) fn at_dispatch(
        &self,
        state: &State,
        who: &Principal,
        plan: &Resolved,
        now: Time,
    ) -> Result<Verified> {
        let (answer, at, signer) = self.answer.as_ref().ok_or(NEED)?;
        who.recheck(state)?;
        if who.client() != self.requester.client() {
            return Err(NEED.into());
        }
        self.verify(plan, state, signer, answer, *at, now)?;
        Ok(Verified {
            approving_client: signer.client().into(),
            live: None,
            program_check: self.program_check,
            id: self.id().into(),
            key: answer.key_id.clone(),
            revision: answer.act_hash.clone(),
            signed_at: timestamp(*at),
        })
    }
}

impl Writer<'_> {
    pub fn ask(&mut self, request: Confirmation<'_>, now: Time) -> Result<Value> {
        self.ask_with(request, now, dispatch::Call::default())
    }
    pub(super) fn ask_with(
        &mut self,
        request: Confirmation<'_>,
        now: Time,
        call: dispatch::Call,
    ) -> Result<Value> {
        let Confirmation { who, operation, .. } = request;
        task::check_input(&self.store, request.context, who, operation, now)?;
        // A comparison failure is terminal. Only a currently authorized
        // reader of this join can end it, never an ID guess or a bad route.
        if operation.operation == "admit-client.v1" {
            let state = self.store.snapshot()?;
            let plan = operation.plan(&state, request.context, who, now)?;
            let a = state.trust.active()?;
            if let Some(Change::Admit {
                join, public_key, ..
            }) = plan.change
                && let Some(j) = a.pending.get(join)
                && j.purpose == Purpose::EnrollClient
                && j.subject == plan.management.subject
                && j.readers.get(who.client()) == Some(&a.clients[who.client()].generation)
                && j.public_key != public_key
            {
                let id = join.to_owned();
                drop(state);
                self.update(|state| {
                    state.trust.active_mut()?.pending.remove(&id);
                    Ok(())
                })?;
                return Err(join::AGAIN.into());
            }
        }
        let mut now = now;
        let _turn = self.install_turn(operation, &mut now)?;
        let archive = self.prepare_archive(&request, &mut now, &call)?;
        let directory = self.store.directory.clone();
        let mut pending = std::mem::take(&mut self.store.confirmations);
        let result = self.update(|state| {
            let a = state.trust.active_mut()?;
            pending
                .0
                .retain(|id, c| now < c.expires && a.unfinished.contains_key(id));
            // The private half of a challenge never survives reopening.
            a.unfinished.retain(|id, _| pending.0.contains_key(id));
            let plan = request.resolve(state, now, now, &directory, &archive, &call)?;
            pending.issue(state, &request, &plan, now, call, &mut Draws::Live)
        });
        self.store.confirmations = pending;
        let (mut issued, response) = result?;
        issued.archive = archive;
        self.store
            .confirmations
            .0
            .insert(issued.id().into(), Arc::new(issued));
        Ok(response)
    }

    pub fn answer(
        &mut self,
        context: &Context,
        who: &Principal,
        value: Value,
        now: Time,
    ) -> Result<Value> {
        let answer: Answer =
            serde_json::from_value(value).map_err(|_| "IFC-070: invalid answer fields")?;
        if !matches!(answer.decision.as_str(), "approve" | "deny") {
            return Err("IFC-070: invalid answer decision".into());
        }
        let issued = self
            .store
            .confirmations
            .0
            .get(&answer.challenge_id)
            .cloned()
            .ok_or(NEED)?;
        if issued.answer.is_some()
            || (!issued.request.guest()
                && issued.request.operation != "invite-client.v1"
                && issued.challenge["requester"] != who.client())
        {
            return Err(NEED.into());
        }
        task::check_input(&self.store, context, who, &issued.request, now)?;
        let directory = self.store.directory.clone();
        self.update(|state| {
            let plan = Confirmation {
                context,
                who: &issued.requester,
                operation: &issued.request,
                key: issued.key.as_deref(),
            }
            .resolve(
                state,
                now,
                issued.issued_at,
                &directory,
                &issued.archive,
                &issued.call,
            )?;
            issued.accept(state, context, who, &plan, &answer, now)
        })?;
        let pending = &mut self.store.confirmations.0;
        if answer.decision == "approve" {
            drop(issued);
            let slot = pending.get_mut(&answer.challenge_id).ok_or(NEED)?;
            Arc::get_mut(slot).ok_or(NEED)?.answer = Some((answer, now, who.clone()));
        } else {
            pending.remove(issued.id());
        }
        Ok(json!({"acknowledged":true}))
    }

    pub fn execute(
        &mut self,
        request: Confirmation<'_>,
        proof: Option<Proof<'_>>,
        correlation: Option<&str>,
        now: Time,
    ) -> Result<Execution> {
        let issued = proof
            .as_ref()
            .and_then(|p| self.store.confirmations.0.get(p.challenge))
            .cloned();
        let (execution, spent, delivery) =
            self.update_with_store(None, |trial, output_times, _| {
                let prior_count = trial.state.invocations.len();
                let result = request.execute(
                    (&mut trial.state, &mut trial.feed),
                    proof.as_ref(),
                    issued.as_deref(),
                    correlation,
                    now,
                    &mut Draws::Live,
                )?;
                if trial.state.invocations.len() > prior_count {
                    output_times.insert(result.0.invocation.clone(), timestamp(now));
                }
                Ok(result)
            })?;
        if let Some(handoff) = delivery {
            self.store.handoffs.publish(handoff, now);
        }
        if spent && let Some(p) = proof {
            self.store.confirmations.0.remove(p.challenge);
        }
        Ok(execution)
    }
}

impl Pending {
    pub(super) fn issue(
        &self,
        state: &mut State,
        request: &Confirmation<'_>,
        plan: &Resolved,
        now: Time,
        call: dispatch::Call,
        draws: &mut Draws,
    ) -> Result<(Issued, Value)> {
        let Confirmation {
            who,
            operation,
            key,
            ..
        } = *request;
        let id = draws.fresh(state)?;
        let act = &plan.terms;
        let target = &act["targets"][0]["id"];
        if key.is_some()
            && let Some(old) = self.0.values().find(|p| {
                p.key.as_deref() == key
                    && p.target == *target
                    && p.requester.interface() == who.interface()
            })
        {
            return Err(if old.request == *operation {
                REPEAT
            } else {
                "OPS-010: idempotency key in use for different inputs"
            }
            .into());
        }
        let requirement = plan.requirement;
        if !requirement.signed() {
            return Err("CNF-001: this act needs no signature".into());
        }
        let mut expires = now + Duration::seconds(60);
        if operation.guest() {
            let id = operation.inputs["action"].as_str().ok_or(NEED)?;
            let entry = state
                .pending_actions
                .get(id)
                .filter(|e| e["action"]["kind"] == "admission")
                .ok_or(NEED)?;
            if entry["action"].get("answer").is_none() {
                expires = expires.min(
                    instant(entry["action"]["expiry"].as_str().ok_or(NEED)?)?.with_timezone(&Utc),
                );
                if operation.operation == "admit-machine.v1"
                    && let Some(until) = entry["proof"]["challenge"]["expiry"].as_str()
                {
                    expires = expires.min(instant(until)?.with_timezone(&Utc));
                }
                if expires <= now {
                    return Err(NEED.into());
                }
            }
        }
        if let Some(end) = act
            .pointer("/constraints/identity/invitation/expires")
            .and_then(Value::as_str)
        {
            expires = expires.min(instant(end)?.with_timezone(&Utc));
        }
        if let Some(end) = act
            .pointer("/constraints/creation/review/proposedTerms/expiry")
            .and_then(Value::as_str)
        {
            expires = expires.min(instant(end)?.with_timezone(&Utc));
        }
        let (hash, prompt) = display(act, expires)?;
        let challenge = json!({"challengeId":id,"actHash":hash,"requester":who.client(),
                "expires":timestamp(expires),"nonce":draws.nonce()?,"promptRef":draws.nonce()?,
                "prompt":prompt,"destroysData":requirement.destroys_data(),
                "requiredKeyClass":requirement.required_class()});
        if canonical(&challenge)?.len() > 32768 {
            return Err("IFC-070: the complete prompt exceeds the device limit".into());
        }
        let token = draws.nonce()?;
        let pick = draws.number()?;
        let issued = Issued {
            request: operation.clone(),
            archive: None,
            private_value: None,
            call,
            key: key.map(str::to_owned),
            requester: who.clone(),
            issued_at: now,
            target: target.clone(),
            challenge_grant: if private::is_exchange(operation) {
                String::new()
            } else {
                act["conduits"]
                    .as_array()
                    .and_then(|paths| paths.last())
                    .ok_or(NEED)?["id"]
                    .as_str()
                    .ok_or(NEED)?
                    .into()
            },
            identity_revision: digest(canonical(&act["constraints"]["identity"])?),
            challenge: challenge.clone(),
            program_check: draws.program_check(),
            token_hash: Sha256::digest(&token).into(),
            match_number: pick.clone(),
            wrong_pick: Default::default(),
            expires,
            answer: None,
        };
        let record = note(plan, &id, "requested", now, draws.program_check());
        let a = state.trust.active_mut()?;
        a.unfinished.insert(
            id.clone(),
            Participants {
                clients: BTreeSet::from([who.client().into()]),
                key: None,
            },
        );
        a.notices.push(record);
        Ok((
            issued,
            json!({"challenge":challenge,"requestToken":token,"matchNumber":pick}),
        ))
    }
}

impl Issued {
    fn accept(
        &self,
        state: &mut State,
        context: &Context,
        who: &Principal,
        plan: &Resolved,
        answer: &Answer,
        now: Time,
    ) -> Result<()> {
        let approval = self.verify(plan, state, who, answer, now, now)?;
        let mut record = note(plan, self.id(), "answered", now, self.program_check);
        record["approvalRecord"] = confirmation::signed_record(
            state,
            &plan.terms,
            self.id(),
            &answer.key_id,
            &answer.decision,
            self.program_check,
        )?;
        record["client"] = json!(who.client());
        record["interface"] = json!(who.interface());
        record["decision"] = json!(answer.decision);
        // No state changes before verifying the complete answer.
        let participants = state
            .trust
            .active_mut()?
            .unfinished
            .get_mut(self.id())
            .ok_or(NEED)?;
        participants.clients.insert(who.client().into());
        participants.key = Some(answer.key_id.clone());
        if self.request.identity() {
            let plan =
                self.request
                    .plan_at(state, context, &self.requester, now, self.issued_at)?;
            plan.management.authorize(
                state,
                plan.change.as_ref().ok_or(NEED)?,
                Some(&approval),
                now,
            )?;
        }
        let a = state.trust.active_mut()?;
        if answer.decision == "deny" {
            a.unfinished.remove(self.id());
        }
        a.notices.push(record);
        Ok(())
    }

    #[cfg(any(test, feature = "portable"))]
    pub(super) fn approve(
        &mut self,
        state: &mut State,
        context: &Context,
        who: &Principal,
        plan: &Resolved,
        value: Value,
        now: Time,
    ) -> Result<()> {
        let answer: Answer = serde_json::from_value(value).map_err(|_| NEED)?;
        if answer.decision != "approve" || self.answer.is_some() {
            return Err(NEED.into());
        }
        self.accept(state, context, who, plan, &answer, now)?;
        self.answer = Some((answer, now, who.clone()));
        Ok(())
    }
}

impl Confirmation<'_> {
    pub(super) fn execute(
        &self,
        (state, batch): (&mut State, &mut Batch),
        proof: Option<&Proof<'_>>,
        issued: Option<&Issued>,
        correlation: Option<&str>,
        now: Time,
        draws: &mut Draws,
    ) -> Result<(Execution, bool, Option<invitation::Handoff>)> {
        let Confirmation {
            context,
            who,
            operation,
            key,
        } = *self;
        let issued_at = issued.map_or(now, |i| i.issued_at);
        let plan = operation.plan_at(state, context, who, now, issued_at)?;
        if let Some(old) = plan.prior(state, key)?.cloned() {
            audit::identity(state, batch, who, &old, now, true, draws)?;
            return Ok((
                Execution {
                    invocation: old["id"].as_str().ok_or(NEED)?.to_owned(),
                    output: old["retained"]["outputs"].clone(),
                    codes: None,
                },
                false,
                None,
            ));
        }
        // After a valid repeat, check the actual subject before deciding
        // whether the active set or the requested change needs a signer.
        if let Some(change) = &plan.change {
            plan.management.terms(state, change, now)?;
        }
        let approval = if let Some(proof) = proof {
            let issued = issued.ok_or(NEED)?;
            if issued.id() != proof.challenge
                || !bool::from(issued.token_hash.ct_eq(&Sha256::digest(proof.token)))
                || issued.key.as_deref() != key
                || issued.requester.client() != who.client()
                || issued.request != *operation
            {
                return Err(NEED.into());
            }
            let (answer, at, signer) = issued.answer.as_ref().ok_or(NEED)?;
            let (requirement, terms) = plan.resolve(state, key, now)?;
            let resolved = Resolved { requirement, terms };
            let verified = issued.verify(&resolved, state, signer, answer, *at, now)?;
            let facts = confirmation::signed_record(
                state,
                &resolved.terms,
                verified.decision,
                verified.key,
                "approve",
                draws.program_check(),
            )?;
            Some((verified, facts))
        } else {
            if plan.requirement.signed()
                || plan
                    .change
                    .as_ref()
                    .map(|c| plan.management.requirement(state, c))
                    .transpose()?
                    .is_some_and(|r| r.signed())
            {
                return Err(NEED.into());
            }
            None
        };
        let mut invocation = json!({"key":key,"sender":who.interface(),"caller":who.interface(),
                "client":who.client(),"target":plan.target["id"],"conduit":plan.management.grant,
                "operation":plan.qualified,"digest":plan.digest,"attempt":1,"state":"succeeded",
                "revision":plan.target["revision"],"contract":plan.contract,"correlation":correlation});
        invocation["subject"] = json!(plan.management.subject);
        let approval = approval.map(|(verified, facts)| {
            invocation["approvalId"] = facts["approvalId"].clone();
            invocation["approvalRecord"] = facts;
            verified
        });
        let subject = plan.management.subject.to_owned();
        let grant = plan.management.grant.to_owned();
        let m = Management {
            who,
            subject: &subject,
            grant: &grant,
        };
        let change = plan.change;
        let id = draws.fresh(state)?;
        invocation["id"] = json!(id);
        let (output, codes, delivery) = if let Some(change) = change {
            let result = lifecycle::apply(state, m, change, approval, now, draws)?;
            let record = state.trust.active_mut()?.notices.last_mut().ok_or(NEED)?;
            record["invocation"] = json!(id);
            record["mode"] = json!(if proof.is_some() {
                "signature"
            } else {
                "one-click"
            });
            result
        } else {
            let output = if operation.operation == "list-clients.v1" {
                m.list_clients(state)?
            } else {
                m.list_confirmers(state)?
            };
            (output, None, None)
        };
        invocation["retained"] = json!({"outputs":output});

        audit::identity(state, batch, who, &invocation, now, false, draws)?;
        state.invocations.push(invocation);
        Ok((
            Execution {
                invocation: id,
                output,
                codes,
            },
            proof.is_some(),
            delivery,
        ))
    }
}
