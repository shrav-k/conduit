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
    pub(super) private_value: Option<p256::elliptic_curve::zeroize::Zeroizing<String>>,
    call: dispatch::Call,
    key: Option<String>,
    requester: Principal,
    issued_at: Time,
    target: Value,
    challenge_grant: String,
    identity_revision: String,
    challenge: Value,
    token_hash: [u8; 32],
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
    #[serde(skip_serializing)]
    signature: String,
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
    if let Some(grant) = visible.pointer_mut("/constraints/opening") {
        grant_summary(grant);
    }
    if let Some(paths) = visible["conduits"].as_array_mut() {
        for path in paths {
            if let Some(grant) = path.get_mut("terms") {
                grant_summary(grant);
            }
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
            || (self.request.operation != "invite-client.v1" && who.client() != requester)
            || self.challenge["requester"] != requester
            || answer.client != who.client()
            || !participant.clients.contains(requester)
            || answer.challenge_id != self.id()
            || !matches!(answer.decision.as_str(), "approve" | "deny")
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

fn note(plan: &Resolved, id: &str, phase: &str, now: Time) -> Value {
    let v = &plan.terms;
    json!({"time":timestamp(now),"interface":v["interface"],"caller":v["caller"],
        "client":v["client"],"requester":v["client"],"subject":v["targets"].as_array().and_then(|t|t.last()).map(|t|&t["id"]),
        "target":v["targets"][0]["id"],"exchange":v["exchange"],"operation":v["operation"],"grant":v["conduits"][0]["id"],
        "revision":v["conduits"][0]["revision"],"approvalId":id,"rule":"CNF-017",
        "channel":"local","checked":["effective-user",Peer::program_check(),"request-v1"],"phase":phase})
}

impl Confirmation<'_> {
    fn resolve(
        &self,
        state: &State,
        now: Time,
        issued_at: Time,
        homes: &dispatch::Physical,
        call: &dispatch::Call,
    ) -> Result<Resolved> {
        if private::is_exchange(self.operation) {
            return private::resolve(state, self);
        }
        if self.operation.route.is_empty() && self.operation.operation == "task" {
            return task::resolve(state, self, now);
        }
        if !self.operation.identity() {
            return dispatch::preview(state, self, now, homes, call);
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
        let (answer, at, _) = self.answer.as_ref().ok_or(NEED)?;
        self.verify(plan, state, who, answer, *at, now)?;
        Ok(Verified {
            program_check: Peer::program_check(),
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
        let Confirmation {
            who,
            operation,
            key,
            ..
        } = request;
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
        let homes = dispatch::physical(&self.store)?;
        let mut pending = std::mem::take(&mut self.store.confirmations);
        let result = self.update(|state| {
            let a = state.trust.active_mut()?;
            pending
                .0
                .retain(|id, c| now < c.expires && a.unfinished.contains_key(id));
            // The private half of a challenge never survives reopening.
            a.unfinished.retain(|id, _| pending.0.contains_key(id));
            let id = fresh(state)?;
            let plan = request.resolve(state, now, now, &homes, &call)?;
            let act = &plan.terms;
            let target = &act["targets"][0]["id"];
            if key.is_some()
                && let Some(old) = pending.0.values().find(|p| {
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
            if let Some(end) = act
                .pointer("/constraints/identity/invitation/expires")
                .and_then(Value::as_str)
            {
                expires = expires.min(instant(end)?.with_timezone(&Utc));
            }
            let (hash, prompt) = display(act, expires)?;
            let challenge = json!({"challengeId":id,"actHash":hash,"requester":who.client(),
                "expires":timestamp(expires),"nonce":random()?,"promptRef":random()?,
                "prompt":prompt,"destroysData":requirement.destroys_data(),
                "requiredKeyClass":requirement.required_class()});
            if canonical(&challenge)?.len() > 32768 {
                return Err("IFC-070: the complete prompt exceeds the device limit".into());
            }
            let token = random()?;
            let pick = loop {
                let draw = getrandom::u32().map_err(|_| "IFC-070: no match number available")?;
                if draw < u32::MAX - u32::MAX % 1000 {
                    break format!("{:03}", draw % 1000);
                }
            };
            let issued = Issued {
                request: operation.clone(),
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
                token_hash: Sha256::digest(&token).into(),
                expires,
                answer: None,
            };
            let record = note(&plan, &id, "requested", now);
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
        });
        self.store.confirmations = pending;
        let (issued, response) = result?;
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
            || (issued.request.operation != "invite-client.v1"
                && issued.challenge["requester"] != who.client())
        {
            return Err(NEED.into());
        }
        task::check_input(&self.store, context, who, &issued.request, now)?;
        let homes = dispatch::physical(&self.store)?;
        self.update(|state| {
            let plan = Confirmation {
                context,
                who: &issued.requester,
                operation: &issued.request,
                key: issued.key.as_deref(),
            }
            .resolve(state, now, issued.issued_at, &homes, &issued.call)?;
            let approval = issued.verify(&plan, state, who, &answer, now, now)?;
            let mut record = note(&plan, issued.id(), "answered", now);
            record["approvalRecord"] = confirmation::signed_record(
                state,
                &plan.terms,
                issued.id(),
                &answer.key_id,
                &answer.decision,
                Peer::program_check(),
            )?;
            record["client"] = json!(who.client());
            record["interface"] = json!(who.interface());
            record["decision"] = json!(answer.decision);
            // No state changes before verifying the complete answer.
            let participants = state
                .trust
                .active_mut()?
                .unfinished
                .get_mut(issued.id())
                .ok_or(NEED)?;
            participants.clients.insert(who.client().into());
            participants.key = Some(answer.key_id.clone());
            if issued.request.identity() {
                let plan = issued.request.plan_at(
                    state,
                    context,
                    &issued.requester,
                    now,
                    issued.issued_at,
                )?;
                plan.management.authorize(
                    state,
                    plan.change.as_ref().ok_or(NEED)?,
                    Some(&approval),
                    now,
                )?;
            }
            let a = state.trust.active_mut()?;
            if answer.decision == "deny" {
                a.unfinished.remove(issued.id());
            }
            a.notices.push(record);
            Ok(())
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
        let Confirmation {
            context,
            who,
            operation,
            key,
        } = request;
        let issued = proof
            .as_ref()
            .and_then(|p| self.store.confirmations.0.get(p.challenge))
            .cloned();
        let (execution, spent, delivery) = self.update_with_times(|state, output_times| {
            let issued_at = issued.as_ref().map_or(now, |i| i.issued_at);
            let plan = operation.plan_at(state, context, who, now, issued_at)?;
            if let Some(old) = plan.prior(state, key)?.cloned() {
                audit::identity(state,who,&old,now,true)?;
                return Ok((
                    Execution {
                        invocation: old["id"].as_str().ok_or(NEED)?.to_owned(),
                        output: old["retained"]["outputs"].clone(),
                        codes: None,
                    },
                    false, None,
                ));
            }
            // After a valid repeat, check the actual subject before deciding
            // whether the active set or the requested change needs a signer.
            if let Some(change) = &plan.change {
                plan.management.terms(state, change, now)?;
            }
            let approval = if let Some(proof) = &proof {
                let issued = issued.as_ref().ok_or(NEED)?;
                if !bool::from(issued.token_hash.ct_eq(&Sha256::digest(proof.token)))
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
                let facts = confirmation::signed_record(state, &resolved.terms, verified.decision, verified.key, "approve", Peer::program_check())?;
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
            invocation["subject"]=json!(plan.management.subject);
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
            let id = fresh(state)?;
            invocation["id"] = json!(id);
            let (output, codes, delivery) = if let Some(change) = change {
                let result = lifecycle::apply(state, m, change, approval, now)?;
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
            output_times.insert(id.clone(), timestamp(now));
            audit::identity(state,who,&invocation,now,false)?;
            state.invocations.push(invocation);
            Ok((
                Execution {
                    invocation: id,
                    output,
                    codes,
                },
                proof.is_some(), delivery,
            ))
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
