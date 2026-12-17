//! IFC-064. Resolve operation calls through the controller's ordinary invoke
//! transition. A prompt takes only the resolved terms out of a discarded
//! proposal. A final request publishes intents only after the writer commits.
use super::*;
use conduit_controller::{
    Context, Input, Transition, access,
    confirmation::{Resolved, Review},
    step_reviewed,
};

const NEED: &str = "CNF-001: obtain current approval for this request";
const INVALID: &str = "OPS-023: expected a route, versioned export and closed operation inputs";

pub(super) struct Physical {
    homes: BTreeSet<String>,
    directory: std::path::PathBuf,
}
pub(super) fn physical(store: &Store) -> Result<Physical> {
    Ok(Physical {
        homes: homes(store)?,
        directory: store.directory.clone(),
    })
}
fn homes(store: &Store) -> Result<BTreeSet<String>> {
    let root = store.directory.join("objects");
    let why = "ACC-037: cannot establish which Resource homes exist";
    match std::fs::symlink_metadata(&root) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeSet::new()),
        Ok(m) if m.is_dir() => (),
        _ => return Err(why.into()),
    }
    std::fs::read_dir(root)
        .map_err(|_| why)?
        .map(|entry| {
            let name = entry.map_err(|_| why)?.file_name();
            name.into_string().map_err(|_| why.into())
        })
        .collect()
}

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

/// As on the MCP path, only the controller's authorized archive-unavailable
/// decision may request bytes. The unpublished trial never installs anything.
fn supply_archive(
    state: &State,
    ctx: &Context,
    input: &mut Input,
    physical: &Physical,
) -> Result<Option<Vec<u8>>> {
    use conduit_controller::archives::{ArchiveInput, FetchCompletion};
    let Input::Invoke { request, .. } = input else {
        return Ok(None);
    };
    if !request.tool.ends_with(".install.v1") || request.arguments.get("fetch").is_none() {
        return Ok(None);
    }
    let trial = conduit_controller::step_owned(state.clone(), input.clone(), ctx)?;
    if !trial
        .decisions
        .iter()
        .any(|d| d.action == "archive-unavailable")
    {
        return Ok(None);
    }
    drop(trial);
    let Input::Invoke {
        request, archive, ..
    } = input
    else {
        return Ok(None);
    };
    let args = &request.arguments;
    let invalid = "PKG-023: install needs a local archive";
    let path = url::Url::parse(args["fetch"].as_str().ok_or(invalid)?)
        .map_err(|_| invalid)?
        .to_file_path()
        .map_err(|_| invalid)?;
    let Ok(bytes) = std::fs::read(&path) else {
        return Ok(None);
    };
    let digest = args["digest"].as_str().ok_or(invalid)?;
    let catalog = physical
        .directory
        .join("archive-catalog")
        .join(digest.trim_start_matches("sha256:"));
    *archive = Some(ArchiveInput {
        name: "install.v1".into(),
        address: args["address"].as_str().ok_or(invalid)?.into(),
        version: args["version"].as_str().ok_or(invalid)?.into(),
        digest: digest.into(),
        directory: Some(
            url::Url::from_directory_path(catalog)
                .map_err(|_| invalid)?
                .to_string(),
        ),
        completion: FetchCompletion::Complete {
            bytes: bytes.clone(),
        },
    });
    Ok(Some(bytes))
}

pub(super) fn preview(
    state: &State,
    request: &Confirmation<'_>,
    now: Time,
    physical: &Physical,
    call: &Call,
) -> Result<Resolved> {
    let mut resolved = None;
    let mut input = input(state, request, now, None, call)?;
    supply_archive(state, request.context, &mut input, physical)?;
    let transition = step_reviewed(
        state.clone(),
        input,
        request.context,
        Some(Review {
            homes: &physical.homes,
            verify: &mut |_, plan| {
                resolved = Some(call.bind(plan));
                Ok(None)
            },
        }),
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
    t: Transition,
    now: Time,
) {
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
        let physical = physical(&self.store)?;
        let bytes = self.store.committed_bytes();
        let candidate = self.store.confirmations.proof(&request, proof.as_ref());
        let ctx = request.context;
        let running = receiver.is_some();
        let (reply, spent) = self.update_with_store(receiver, |trial, times, store| {
            let state = &mut trial.state;
            let mut input = input(state, &request, now, bytes, &call)?;
            let archive = supply_archive(state, ctx, &mut input, &physical)?;
            let mut checked = false;
            let review = Review {
                homes: &physical.homes,
                verify: &mut |s, plan| {
                    checked = true;
                    Ok(candidate.as_ref().and_then(|issued| {
                        issued
                            .at_dispatch(s, request.who, &call.bind(plan), now)
                            .ok()
                    }))
                },
            };
            let mut t = step_reviewed(std::mem::take(state), input, ctx, Some(review))?;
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
                    v["client_task"] = json!({"id":id,"owner":request.who.client(),"generation":0});
                }
                spent = v["approvalId"].as_str().map(str::to_owned);
            }
            if let Some(installed) = t.decisions.iter().find(|d| d.action == "install-archive") {
                let digest = installed.facts["digest"]
                    .as_str()
                    .ok_or("PKG-004: missing digest")?;
                store.keep_archive(
                    &t.state,
                    digest,
                    archive.as_deref().ok_or("PKG-024: missing archive")?,
                )?;
            }
            stage(trial, times, t, now);
            Ok((trial.reply.take(), spent))
        })?;
        if let Some(id) = spent {
            self.store.confirmations.forget(&id);
        }
        Ok(reply)
    }
}
