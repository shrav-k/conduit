//! SEC-007, SEC-026. Only the opaque input binding reaches the act.
//! A committed invocation has neither arguments nor a retained private result.
use super::*;
use conduit_controller::{
    Context,
    confirmation::{self, Effect, Requirement, Resolved},
    requests,
};
use p256::elliptic_curve::subtle::ConstantTimeEq;
use p256::elliptic_curve::zeroize::{Zeroize, Zeroizing};

/// Own the private argument as it moves through intent, call and wire forms.
/// Drop runs on every error, worker cancellation and normal completion.
#[derive(Clone)]
pub(crate) struct Guarded(pub(crate) Value);
impl std::ops::Deref for Guarded {
    type Target = Value;
    fn deref(&self) -> &Value {
        &self.0
    }
}
impl Drop for Guarded {
    fn drop(&mut self) {
        for path in ["/call/params/arguments/value", "/params/arguments/value"] {
            if let Some(Value::String(s)) = self.0.pointer_mut(path) {
                s.zeroize()
            }
        }
    }
}
use std::sync::Mutex;

const REQUIRED: &str = "CNF-001: each delivery requires new confirmation";
const INVALID: &str = "IFC-068: use a named secret Resource and the closed exchange fields";
const DENIED: &str = "SEC-007: only an admitted root client may request private delivery";
const MISSING: &str = "CON-024: the store program is unavailable on this Machine";
const RECEIPT: &str = "The old value was replaced. There is no undo. Each listed Instance keeps the old value until it ends.";

pub(super) fn is_exchange(op: &Operation) -> bool {
    op.route.is_empty() && matches!(op.operation.as_str(), "secret-read" | "secret-write")
}

fn parse(exchange: &str, mut args: Value) -> Result<(Operation, Option<Zeroizing<String>>)> {
    let value = match args.as_object_mut().ok_or(INVALID)?.remove("value") {
        Some(Value::String(s)) => Some(Zeroizing::new(s)),
        Some(_) => return Err(INVALID.into()),
        None => None,
    };
    let name = args["secretRef"]["name"].as_str().ok_or(INVALID)?;
    if !matches!(exchange, "secret-read" | "secret-write")
        || (exchange == "secret-write") != value.is_some()
        || args.as_object().is_none_or(|m| m.len() != 1)
        || args["secretRef"].as_object().is_none_or(|m| m.len() != 2)
        || args["secretRef"]["kind"] != "Resource"
        || !conduit_controller::valid_machine_name(name)
    {
        return Err(INVALID.into());
    }
    Ok((
        Operation {
            route: String::new(),
            operation: exchange.into(),
            inputs: args,
        },
        value,
    ))
}

fn target<'a>(s: &'a State, ctx: &Context, op: &Operation) -> Result<&'a Value> {
    let mut found = s.objects.iter().filter(|o| {
        o["kind"] == "Resource"
            && o["state"] == "ready"
            && o["name"] == op.inputs["secretRef"]["name"]
            && o.get("runtime").is_none()
    });
    let o = found.next().ok_or(MISSING)?;
    if found.next().is_some()
        || !o["revision"].is_string() && !o["revision"].is_number()
        || !o["config"].is_object()
        || !o["resolved_implementations"][format!("{}#get-secret.v1", ctx.core_package)].is_object()
    {
        return Err(MISSING.into());
    }
    Ok(o)
}

pub(super) fn resolve(state: &State, request: &Confirmation<'_>) -> Result<Resolved> {
    let Confirmation {
        context: ctx,
        who,
        operation: op,
        key,
    } = request;
    who.recheck(state)?;
    let a = state.trust.active()?;
    if a.root != who.interface() {
        return Err(DENIED.into());
    }
    if key.is_some() || !is_exchange(op) {
        return Err(INVALID.into());
    }
    let o = target(state, ctx, op)?;
    let write = op.operation == "secret-write";
    let name = if write {
        "set-secret.v1"
    } else {
        "get-secret.v1"
    };
    let qualified = format!("{}#{name}", ctx.core_package);
    let imp = &o["resolved_implementations"][&qualified];
    if !imp.is_object() {
        return Err(MISSING.into());
    }
    let requirement = Requirement::default().with(if write {
        Effect::SecretReplacement
    } else {
        Effect::Signed
    })?;
    let effect = if write {
        "Replace the secret value. There is no undo."
    } else {
        "Read the secret once for this root client."
    };
    let identity = json!({"id":o["id"],"revision":o["revision"],"kind":"Resource","name":o["name"],"type":o["type"]});
    let terms = json!({"installation":a.controller,"exchange":op.operation,"operation":qualified,"client":who.client(),
        "interface":who.interface(),"caller":who.interface(),"inputs":op.inputs,"targets":[identity],"conduits":[],
        "constraints":{"identity":identity,"machine":o["machine"],"store":o["type"],"locator":o["config"],
            "implementation":digest(canonical(imp)?)},"parts":[],"effects":[effect],"destroysData":requirement.destroys_data(),
        "requiredKeyClass":requirement.required_class()});
    Ok(Resolved { terms, requirement })
}

pub(super) struct Job {
    who: Principal,
    operation: Operation,
    invocation: String,
    dispatch: Option<Intent>,
    plan: Resolved,
    value: Option<Zeroizing<String>>,
}
#[derive(Clone)]
pub(super) struct Once(Arc<Mutex<Option<Job>>>);
impl Once {
    pub(super) fn take(&self) -> Result<Job> {
        self.0
            .lock()
            .map_err(|_| MISSING)?
            .take()
            .ok_or_else(|| REQUIRED.into())
    }
}

impl Writer<'_> {
    pub(super) fn ask_private(
        &mut self,
        ctx: &Context,
        who: &Principal,
        mut args: Value,
        now: Time,
    ) -> Result<Value> {
        let exchange = args
            .as_object_mut()
            .ok_or(INVALID)?
            .remove("exchange")
            .ok_or(INVALID)?;
        let (mut op, value) = parse(exchange.as_str().ok_or(INVALID)?, args)?;
        if value.is_some() {
            op.inputs["binding"] = json!(random()?);
        }
        let challenge = self.ask(
            Confirmation {
                context: ctx,
                who,
                operation: &op,
                key: None,
            },
            now,
        )?;
        if let Some(value) = value {
            self.store.confirmations.seal(
                challenge["challenge"]["challengeId"]
                    .as_str()
                    .ok_or(REQUIRED)?,
                value,
            )?;
        }
        Ok(challenge)
    }

    pub(super) fn authorize_private(
        &mut self,
        ctx: &Context,
        who: &Principal,
        exchange: &str,
        args: Value,
        proof: Option<Proof<'_>>,
        now: Time,
    ) -> Result<Once> {
        let (mut operation, value) = parse(exchange, args)?;
        let state = self.store.snapshot()?;
        who.recheck(&state)?;
        if state.trust.active()?.root != who.interface() {
            return Err(DENIED.into());
        }
        let id = proof.as_ref().ok_or(REQUIRED)?.challenge;
        let pending = self.store.confirmations.issued(id)?;
        if let Some(input) = &value {
            let expected = pending.private_value.as_ref().ok_or(REQUIRED)?;
            if !bool::from(input.as_bytes().ct_eq(expected.as_bytes())) {
                return Err(REQUIRED.into());
            }
            operation.inputs["binding"] = pending.request.inputs["binding"].clone();
        }
        let request = Confirmation {
            context: ctx,
            who,
            operation: &operation,
            key: None,
        };
        let issued = self
            .store
            .confirmations
            .proof(&request, proof.as_ref())
            .ok_or(REQUIRED)?;
        drop(state);
        let mut issued_work = Vec::new();
        let (invocation,plan)=self.update_with_store(Some(&mut issued_work), |trial, _, _|{
            let s = &mut trial.state;
            let plan=resolve(s,&request)?;
            let verified=issued.at_dispatch(s,who,&plan,now)?;
            let key=verified.key.clone();
            let invocation=fresh(s)?;
            let facts=confirmation::spend(s,&plan,verified,&json!(invocation),&timestamp(now))?;
            let a=s.trust.active()?;
            let client=&a.clients[who.client()];
            let v=json!({"id":invocation,"sender":who.interface(),"caller":who.interface(),
                "client":{"id":who.client(),"name":client.name},"target":plan.terms["targets"][0]["id"],
                "revision":plan.terms["targets"][0]["revision"],"operation":plan.terms["operation"],
                "attempt":1,"state":"in-progress","approvalId":facts["approvalId"],"approvalRecord":facts,"keyId":key,"private_exchange":true});
            requests::private_event(s,&mut trial.feed,ctx,&dispatch::evidence(now)?,&v,"invocation-dispatched")?;
            // Only the reference crosses publication. Keep the private value
            // in the one-use holder, never in the general delivery queue.
            trial.external_intents.push(json!({"kind":"dispatch","invocation":invocation,"attempt":1}));
            s.invocations.push(v);
            Ok((invocation,plan))
        })?;
        self.store.confirmations.forget(id);
        Ok(Once(Arc::new(Mutex::new(Some(Job {
            who: who.clone(),
            operation,
            invocation,
            dispatch: issued_work.pop(),
            plan,
            value,
        })))))
    }
}

/// Recheck the Resource and both authorizations at each bounded release.
/// The operation stores only the reference and an opaque replacement binding.
pub(super) fn check_dispatch(
    s: &State,
    ctx: &Context,
    who: &Principal,
    operation: &Operation,
    invocation: &str,
    phase: &str,
) -> Result<(usize, Value)> {
    let check = resolve(
        s,
        &Confirmation {
            context: ctx,
            who,
            operation,
            key: None,
        },
    )?;
    if s.stop.is_some() {
        return Err(REQUIRED.into());
    }
    let i = s
        .invocations
        .iter()
        .position(|v| v["id"] == invocation && v["state"] == phase)
        .ok_or(REQUIRED)?;
    let v = &s.invocations[i];
    let a = s.trust.active()?;
    let key = v["keyId"]
        .as_str()
        .and_then(|id| a.keys.get(id))
        .ok_or(REQUIRED)?;
    if a.key_status(key) != "active"
        || v["approvalId"]
            .as_str()
            .and_then(|id| a.approvals.get(id))
            .is_none_or(|p| p.paused)
    {
        return Err(REQUIRED.into());
    }
    Ok((i, check.terms))
}

impl Job {
    pub(super) fn delivery(&self) -> Result<reads::Read> {
        reads::Read::secret(
            self.operation.clone(),
            self.invocation.clone(),
            &self.plan.terms,
        )
    }
    fn current(&self, s: &State, ctx: &Context) -> Result<usize> {
        let (i, terms) = check_dispatch(
            s,
            ctx,
            &self.who,
            &self.operation,
            &self.invocation,
            "in-progress",
        )?;
        if terms != self.plan.terms {
            return Err(REQUIRED.into());
        }
        Ok(i)
    }

    pub(super) fn committed(
        &mut self,
        store: &Store,
        ctx: &Context,
        installation: std::sync::Weak<crate::Shell>,
    ) -> Result<crate::runner::PrivateCall<'_>> {
        use crate::runner::{PrivateAction, PrivateCall};
        let state = store.snapshot()?;
        let i = self.current(&state, ctx)?;
        let v = &state.invocations[i];
        let issued = self.dispatch.take().ok_or(REQUIRED)?;
        if issued.descriptor["invocation"] != v["id"]
            || issued.descriptor["attempt"] != v["attempt"]
        {
            return Err(REQUIRED.into());
        }
        let action = if self.operation.operation == "secret-write" {
            PrivateAction::Replace(self.value.take().ok_or(REQUIRED)?)
        } else {
            PrivateAction::Read
        };
        Ok(PrivateCall {
            installation,
            epoch: store.epoch(),
            requester: self.who.client().parse().map_err(|_| REQUIRED)?,
            exchange: v["approvalId"]
                .as_str()
                .ok_or(REQUIRED)?
                .parse()
                .map_err(|_| REQUIRED)?,
            root: v["caller"].clone(),
            invocation: self.invocation.parse().map_err(|_| REQUIRED)?,
            resource: target(&state, ctx, &self.operation)?.clone(),
            action,
            authorized: Box::new(|s, ctx| self.current(s, ctx).is_ok()),
        })
    }

    pub(super) fn finish(
        self,
        w: &mut Writer<'_>,
        ctx: &Context,
        execution: crate::runner::PrivateAnswer,
        holders: Vec<String>,
        now: Time,
    ) -> Result<http::ResponseBody> {
        use crate::runner::PrivateAnswer::*;
        let write = self.operation.operation == "secret-write";
        // Carry the decider's evidence unchanged to both the public problem
        // and the terminal record. A failed delivery need not have run.
        let (outcome, problem) = match &execution {
            Read(_) if !write => ("succeeded", None),
            Replaced if write => ("succeeded", None),
            Failed => ("failed", Some(("SEC-006", "The store confirmed failure."))),
            ClientCredential => (
                "failed",
                Some((
                    "CLT-002",
                    "Remove the client credential and use an external Interface.",
                )),
            ),
            Unavailable => (
                "failed",
                Some((
                    "CON-024",
                    "The store program or pipe was unavailable. Delivery was not sent, no effect.",
                )),
            ),
            Stale => (
                "failed",
                Some((
                    "CNF-001",
                    "Approval is no longer current. Delivery was not sent, no effect.",
                )),
            ),
            Stopped => (
                "failed",
                Some((
                    "OPS-037",
                    "The controller is stopping. Delivery was not sent, no effect.",
                )),
            ),
            ExtensionRejected { .. } => (
                "failed",
                Some((
                    "IFC-008",
                    "The store rejected the protocol extension. Delivery was not sent, no effect.",
                )),
            ),
            _ => (
                "unknown",
                Some((
                    "OPS-027",
                    "Delivery is uncertain. Resolve the original invocation before another attempt.",
                )),
            ),
        };
        let reader = w.update_with_feed(|s, batch| {
            let authorized = self.current(s, ctx).is_ok();
            let v = s
                .invocations
                .iter_mut()
                .find(|v| v["id"] == self.invocation && v["state"] == "in-progress")
                .ok_or(REQUIRED)?;
            v["state"] = json!(outcome);
            if let Some((rule, _)) = problem {
                v["ruleId"] = json!(rule);
            }
            let event = v.clone();
            requests::private_event(
                s,
                batch,
                ctx,
                &dispatch::evidence(now)?,
                &event,
                "invocation-ended",
            )?;
            Ok(authorized)
        })?;
        // The record above keeps the deciding rule. A reader who lost
        // authority learns only that new confirmation is required.
        if !reader {
            return Err(REQUIRED.into());
        }
        let output = match execution {
            Read(mut s) if !write => {
                let mut body = json!({});
                body["value"] = Value::String(std::mem::take(&mut *s));
                body
            }
            Replaced if write => json!({"message":RECEIPT,"instances":holders}),
            _ => Value::Null,
        };
        Ok(http::ResponseBody::private(
            problem,
            outcome,
            self.invocation,
            output,
        ))
    }
}
