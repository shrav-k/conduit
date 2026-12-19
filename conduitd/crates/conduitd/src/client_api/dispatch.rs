//! IFC-064. Resolve operation calls through the controller's ordinary invoke
//! transition. A prompt takes only the resolved terms out of a discarded
//! proposal. A final request publishes intents only after the writer commits.
use super::*;
use conduit_controller::{
    Context, Input, Transition, access,
    confirmation::{Resolved, Review},
    source::{self, Exchange, Reviewed},
    step_reviewed_with_source,
};

const NEED: &str = "CNF-001: obtain current approval for this request";
const INVALID: &str = "OPS-023: expected a route, versioned export and closed operation inputs";

pub(super) fn identity(state: &State, who: &Principal) -> Result<access::Identity> {
    who.recheck(state)?;
    let c = &state.trust.active()?.clients[who.client()];
    Ok(access::Identity::Object {
        id: who.interface().into(),
        client: Some(access::Client {
            id: who.client().into(),
            name: c.name.clone(),
        }),
    })
}

pub(super) fn evidence(now: Time) -> Result<conduit_controller::Evidence> {
    serde_json::from_value(crate::evidence("invoke", &timestamp(now), 256)?)
        .map_err(|_| "REC-007: cannot allocate evidence".into())
}

#[derive(Default, Clone)]
pub(super) struct Call {
    pub correlation: Option<String>,
    pub capabilities: Option<Value>,
    pub login: Option<Value>,
}

impl Call {
    fn bind(&self, plan: &Resolved) -> Resolved {
        let mut bound = plan.clone();
        if let Some(login) = &self.login {
            bound.terms["constraints"]["signInLogin"] = login.clone();
        }
        if let Some(caps) = &self.capabilities {
            bound.terms["constraints"]["clientCapabilities"] = caps.clone();
        }
        bound
    }
}

fn input(
    state: &State,
    request: &Confirmation<'_>,
    now: Time,
    bytes: Option<u64>,
    call: &Call,
) -> Result<Input> {
    let op = request.operation;
    let Some((name, major)) = op.operation.rsplit_once(".v") else {
        return Err(INVALID.into());
    };
    if !conduit_controller::valid_machine_name(&op.route)
        || !name.split('.').all(conduit_controller::valid_machine_name)
        || major.is_empty()
        || major.starts_with('0')
        || !major.bytes().all(|b| b.is_ascii_digit())
        || !op.inputs.is_object()
        || op.inputs.get("_meta").is_some()
    {
        return Err(INVALID.into());
    }
    let mut evidence = evidence(now)?;
    evidence.state_bytes = bytes;
    Ok(Input::Invoke {
        request: access::AccessRequest {
            identity: identity(state, request.who)?,
            tool: format!("{}.{}", op.route, op.operation),
            arguments: op.inputs.clone(),
            serving: None,
            readable: true,
            authority_readable: true,
            client_capabilities: call.capabilities.clone(),
            sign_in_login: call.login.clone(),
            sign_in_return: None,
        },
        key: request.key.map(str::to_owned),
        archive: None,
        evidence,
    })
}

impl<'a> Writer<'a> {
    pub(super) fn install_turn(
        &mut self,
        operation: &Operation,
        now: &mut Time,
    ) -> Result<Option<crate::archive_io::Turn<'a>>> {
        let turn = match operation.operation.as_str() {
            "install.v1" => self.outside(|shell, _| Ok(shell.installs.enter(&operation.inputs)))?,
            "purge.v1" => {
                self.outside(|shell, _| {
                    shell.installs.wait_for_pending();
                    Ok(())
                })?;
                None
            }
            _ => return Ok(None),
        };
        if matches!(self.locked, Lock::Serving { .. }) {
            *now = Utc::now();
        }
        Ok(turn)
    }

    /// A challenge may need the package to describe its marked operations.
    /// Commit the access decision and provider start before dropping the lock.
    /// Only the private pending challenge can retain the resulting evidence.
    pub(super) fn prepare_archive(
        &mut self,
        request: &Confirmation<'_>,
        now: &mut Time,
        call: &Call,
    ) -> Result<Option<Arc<Reviewed>>> {
        if request.operation.operation != "install.v1"
            || !matches!(self.locked, Lock::Serving { .. })
        {
            return Ok(None);
        }
        let ctx = request.context;
        let state = self.store.snapshot()?;
        let input = input(&state, request, *now, self.store.committed_bytes(), call)?;
        let mut decision = Exchange::Decide(None);
        let mut trial = (*state).clone();
        self.store.observe_resource_data(&mut trial);
        let first = conduit_controller::step_with_source(trial, input, ctx, &mut decision)?;
        let Exchange::Decide(Some(plan)) = decision else {
            return Ok(None);
        };
        drop(state);
        self.update_with_store(None, |trial, times, _| {
            stage(trial, times, first, *now);
            Ok(())
        })?;
        let reply = self
            .outside(|shell, executor| {
                shell.fetch_archive(plan, &request.operation.inputs, executor)
            })?
            .ok_or("PRV-017: no serving executor for this source")?;
        *now = Utc::now();
        self.update_with_store(None, |trial, _, _| {
            source::finish_preview(trial, &evidence(*now)?, ctx, reply)
        })
        .map(|archive| Some(Arc::new(archive)))
    }
}

fn exchange(archive: &Option<Arc<Reviewed>>) -> Exchange {
    archive
        .clone()
        .map_or(Exchange::Offline, Exchange::Reviewed)
}

pub(super) fn preview(
    state: &State,
    request: &Confirmation<'_>,
    now: Time,
    directory: &std::path::Path,
    archive: &Option<Arc<Reviewed>>,
    call: &Call,
) -> Result<Resolved> {
    let mut resolved = None;
    let input = input(state, request, now, None, call)?;
    let mut trial = state.clone();
    Store::observe_resource_data_at(directory, &mut trial);
    let transition = step_reviewed_with_source(
        trial,
        input,
        request.context,
        Some(Review {
            unmatched_proof: false,
            verify: &mut |_, plan| {
                resolved = Some(call.bind(plan));
                Ok(None)
            },
        }),
        &mut exchange(archive),
    )?;
    resolved.ok_or_else(|| {
        let reply = &transition.reply;
        let rule = reply
            .pointer("/structuredContent/diagnostics/0/ruleId")
            .or_else(|| reply.pointer("/error/data/diagnostics/0/ruleId"))
            .and_then(Value::as_str);
        match rule {
            Some(id) => format!("{id}: no authorized challenge for these terms"),
            None if transition
                .decisions
                .iter()
                .any(|d| d.action == "answer-repeat") =>
            {
                "OPS-032: resolve the prior invocation before asking again".into()
            }
            None => NEED.into(),
        }
    })
}

pub(super) fn meta<'a>(reply: &'a Value, ctx: &Context, field: &str) -> &'a Value {
    let name = format!("{}{field}", ctx.meta_prefix);
    reply["_meta"]
        .get(&name)
        .unwrap_or(&reply["error"]["data"][name])
}

pub(super) fn stage(
    trial: &mut Transition,
    times: &mut BTreeMap<String, String>,
    mut t: Transition,
    now: Time,
) {
    t.feed.prepend(std::mem::take(&mut trial.feed));
    *trial = t;
    let state = &trial.state;
    for v in &state.invocations {
        if crate::retained_results(v).next().is_some()
            && let Some(id) = v["id"].as_str()
        {
            times.entry(id.into()).or_insert_with(|| timestamp(now));
        }
    }
}

impl Writer<'_> {
    #[cfg(test)]
    pub(super) fn invoke(
        &mut self,
        request: Confirmation<'_>,
        proof: Option<Proof<'_>>,
        correlation: Option<&str>,
        now: Time,
        receiver: Option<&mut Vec<Intent>>,
    ) -> Result<Value> {
        self.call(
            request,
            proof,
            Call {
                correlation: correlation.map(str::to_owned),
                ..Default::default()
            },
            now,
            receiver,
        )
    }

    pub(super) fn call(
        &mut self,
        request: Confirmation<'_>,
        proof: Option<Proof<'_>>,
        call: Call,
        now: Time,
        receiver: Option<&mut Vec<Intent>>,
    ) -> Result<Value> {
        let mut now = now;
        let _turn = self.install_turn(request.operation, &mut now)?;
        let candidate = self.store.confirmations.proof(&request, proof.as_ref());
        let archive = match &candidate {
            Some(issued) => issued.archive.clone(),
            None => self.prepare_archive(&request, &mut now, &call)?,
        };
        let bytes = self.store.committed_bytes();
        let ctx = request.context;
        let running = receiver.is_some();
        let (reply, spent, deliveries) =
            self.update_with_store(receiver, |trial, times, store| {
                let state = &mut trial.state;
                let input = input(state, &request, now, bytes, &call)?;
                let mut checked = false;
                let review = Review {
                    unmatched_proof: proof.is_some() && candidate.is_none(),
                    verify: &mut |s, plan| {
                        checked = true;
                        let mut verified = candidate.as_ref().and_then(|issued| {
                            issued
                                .at_dispatch(s, request.who, &call.bind(plan), now)
                                .ok()
                        });
                        if request.operation.operation == "admit-machine.v1"
                            && let Some(proof) = &mut verified
                            && let Some(id) = plan.terms["inputs"]["action"].as_str()
                            && let Some(reader) = &store.guest_reader
                            && let Some(challenge) =
                                HostChallenge::for_dispatch(s, id, &timestamp(now))
                        {
                            proof.live = reader.read(&challenge);
                        }
                        Ok(verified)
                    },
                };
                store.observe_resource_data(state);
                let mut t = step_reviewed_with_source(
                    std::mem::take(state),
                    input,
                    ctx,
                    Some(review),
                    &mut exchange(&archive),
                )?;
                if t.external_intents
                    .iter()
                    .any(|v| v.get("secretBindings").is_some())
                {
                    return Err(
                        "SEC-016: a private implementation channel is required for this dispatch"
                            .into(),
                    );
                }
                let repeat = t.decisions.iter().any(|d| d.action == "answer-repeat");
                let pending = t.reply["pending"] == true;
                if proof.is_some()
                    && !checked
                    && !repeat
                    && (pending || meta(&t.reply, ctx, "outcome").is_string())
                {
                    return Err(NEED.into());
                }
                if !running && pending {
                    return Err("IFC-064: this request needs a running implementation".into());
                }
                let id = if pending {
                    &t.reply["invocation"]
                } else {
                    meta(&t.reply, ctx, "invocation")
                };
                let mut spent = None;
                if !repeat
                    && !meta(&t.reply, ctx, "reason").is_string()
                    && let Some(v) = t.state.invocations.iter_mut().find(|v| v["id"] == *id)
                {
                    if let Some(saved) = call.correlation {
                        v["correlation"] = json!(saved)
                    }
                    if pending {
                        v["client_task"] =
                            json!({"id":id,"owner":request.who.client(),"generation":0});
                    }
                    spent = v["approvalId"].as_str().map(str::to_owned);
                }
                if let Some(installed) = t.decisions.iter().find(|d| d.action == "install-archive")
                {
                    let digest = installed.facts["digest"]
                        .as_str()
                        .ok_or("PKG-004: missing digest")?;
                    store.keep_archive(
                        &t.state,
                        digest,
                        archive
                            .as_deref()
                            .and_then(Reviewed::bytes)
                            .ok_or("PKG-024: missing archive")?,
                    )?;
                }
                let deliveries = if request.operation.operation == "approve-creation.v1"
                    && let Some(id) = &spent
                {
                    invitation::created(
                        &mut t.state,
                        request.who,
                        id,
                        &t.reply["structuredContent"],
                        &mut Draws::Live,
                    )?
                } else {
                    vec![]
                };
                stage(trial, times, t, now);
                Ok((trial.reply.take(), spent, deliveries))
            })?;
        for delivery in deliveries {
            self.store.handoffs.publish(delivery, now);
        }
        if let Some(id) = spent {
            self.store.confirmations.forget(&id);
        }
        Ok(reply)
    }
}
