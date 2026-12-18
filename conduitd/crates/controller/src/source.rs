//! PRV-017. Only the embedding boundary owns a fetch in progress. Neither the
//! request nor a recovered State can supply a continuation or initiate a retry.
use crate::{
    Allocation, Context, Result, State, Transition, access, archives, decision, explain::Rejection,
    instances, packages, registration, requests,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

// OPS-023 after the readability, stop, authority and recording boundaries.
// Each phase offers all of its findings. Only the winner can contribute a
// diagnostic or a decision. Within a class preserve installation's first rule.
fn priority(reason: &str, rule: &str) -> u8 {
    match (reason, rule) {
        ("refused", _) => 0,
        ("invalid", "PKG-023") => 1,
        ("invalid", "LGN-012") => 3,
        ("invalid", _) => 2,
        ("conflict", "OPS-010" | "OPS-032" | "OPS-034") => 4,
        ("conflict", "LGN-012") => 5,
        ("conflict", "PKG-029") => 6,
        ("conflict", _) => 7,
        ("unavailable", "PKG-024") => 9,
        ("unavailable", _) => 8,
        _ => unreachable!("unknown install rejection"),
    }
}

pub(crate) fn choose(candidates: Vec<Rejection>) -> Option<Rejection> {
    candidates
        .into_iter()
        .min_by_key(|r| priority(r.reason, &r.rule))
}

pub(crate) fn schema_rule(invalid_fetch: bool) -> &'static str {
    std::iter::once("OPS-033")
        .chain(invalid_fetch.then_some("PKG-023"))
        .min_by_key(|rule| priority("invalid", rule))
        .unwrap()
}

#[derive(Default)]
pub enum Exchange {
    #[default]
    Offline,
    Decide(Option<Box<Plan>>),
    Resume(Box<Plan>, Delivery, Option<String>),
    Reviewed(std::sync::Arc<Reviewed>),
}

/// Private to one pending approval. The answer and dispatch check the same
/// bytes against the current catalog without repeating a provider call.
pub struct Reviewed {
    plan: Box<Plan>,
    input: archives::ArchiveInput,
}

impl Reviewed {
    pub fn bytes(&self) -> Option<&[u8]> {
        match &self.input.completion {
            archives::FetchCompletion::Complete { bytes } => Some(bytes),
            archives::FetchCompletion::Unavailable => None,
        }
    }

    pub(crate) fn evidence(
        &self,
        state: &State,
        request: &access::AccessRequest,
        key: Option<&str>,
        route: &Value,
        c: &Context,
    ) -> Result<Option<archives::ArchiveInput>> {
        if request.tool != self.plan.request.tool
            || request.arguments != self.plan.request.arguments
            || key != self.plan.key.as_deref()
            || route["caller"] != self.plan.pending.access["caller"]
            || route["conduit"] != self.plan.pending.access["conduit"]
            || route["client"] != self.plan.pending.access["client"]
            || state.epoch()? != self.plan.epoch
            || select(state, &route["arguments"], &route["caller"], c)?.as_ref()
                != Some(&self.plan.route)
        {
            return Ok(None);
        }
        Ok(Some(self.input.clone()))
    }
}

pub enum Delivery {
    Bytes(Vec<u8>),
    Provider(ProviderArchive),
    Failed,
    ExtensionRejected,
    MissingExtension,
    NotSent,
    Unknown,
}

// Keep the validated result together with its exact bytes until settlement.
// No independently supplied archive can be substituted for the recorded one.
pub struct ProviderArchive {
    bytes: Vec<u8>,
    output: Value,
}

impl Delivery {
    pub fn provider(output: Value) -> Self {
        match output["archive"]
            .as_str()
            .and_then(|s| STANDARD.decode(s).ok())
        {
            Some(bytes) => Self::Provider(ProviderArchive { bytes, output }),
            None => Self::Unknown,
        }
    }

    pub fn bytes(&self) -> Option<&[u8]> {
        match self {
            Self::Bytes(bytes) => Some(bytes),
            Self::Provider(archive) => Some(&archive.bytes),
            _ => None,
        }
    }
}

#[derive(Clone, PartialEq)]
pub enum Route {
    Direct(url::Url),
    Provider {
        call: Value,
        launch: Option<String>,
        binding: Value,
    },
}

// Deliberately neither Debug nor serializable. This contains the original URL.
#[derive(Clone)]
pub struct Plan {
    request: access::AccessRequest,
    key: Option<String>,
    access: String,
    pending: Pending,
    epoch: u64,
    route: Route,
}

// Only the correlation needed to settle a lost call is durable. In particular,
// this is neither a second copy of retained content nor a resumable request.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pending {
    access: Value,
    provider: Option<Start>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Start {
    id: String,
    target: Value,
    operation: Value,
}

// A gap names the exact records removed by a successful REC-004 purge. Missing
// evidence without such a gap must never authorize using a reply.
fn recorded(s: &State, id: &str, valid: impl FnOnce(&Value) -> bool) -> bool {
    if let Some(record) = s.records.iter().rev().find(|r| r["id"] == id) {
        return valid(record);
    }
    s.record_gaps.iter().any(|gap| {
        gap["cause"] == "purged"
            && gap["records"]
                .as_array()
                .is_some_and(|removed| removed.iter().any(|r| r["id"] == id))
    })
}

pub(crate) fn scheme(fetch: &Value) -> Option<&str> {
    let uri = fluent_uri::Uri::parse(fetch.as_str()?).ok()?;
    if uri.authority().is_some_and(|a| a.userinfo().is_some()) {
        return None;
    }
    let scheme = uri.scheme().as_str();
    // Do not let URL normalization turn a relative file path into an absolute one.
    if scheme.eq_ignore_ascii_case("file") && !uri.path().as_str().starts_with('/') {
        return None;
    }
    if scheme.eq_ignore_ascii_case("https")
        && (uri.authority().is_none_or(|a| a.host().is_empty())
            || url::Url::parse(uri.as_str()).is_err())
    {
        return None;
    }
    Some(scheme)
}

fn launch(state: &State, o: &Value, op: &str, c: &Context) -> Option<String> {
    // Setup can outlive its Instance. Workload permission requires the
    // latest Instance to be running, reachable and clear of stop debt.
    let instance = instances::latest(state, &o["id"])?;
    instances::workload(state, &instance.key).ok()?;
    let selected = &o["resolved_implementations"][op];
    let (installed, _) = state.selected_package_item(o, selected)?;
    let (_, name) = selected["selection"].as_str()?.rsplit_once('#')?;
    let held = &o["held"]["contexts"][selected["scope"].as_str()?];
    let host = access::object_by_id(state, &o["machine"])?;
    // Use the same directory-anchored command that registration selected.
    let manifest = packages::expand_manifest(&installed.package.project, &mut vec![]).ok()?;
    if o["state"] != "ready"
        || o.get("runtime").is_some()
        || host["kind"] != "Machine"
        || host["first_start"] != true
        || crate::lifecycle::machine_unready(state, o).is_some()
        || registration::provider_host(o, host, &c.core_package).is_err()
        || held["implementations"][name] != selected["item"]
        || held["address"] != installed.package.address
        || manifest["implementations"][name] != selected["item"]
        || selected["item"]["plain"] == true
    {
        return None;
    }
    state.invocations.iter().find(|v| {
        v["id"] == instance.setup
            && v["object"] == o["id"]
            && v["secret_provider_run"] == "asked"
            && v.get("secret_provider_launch").unwrap_or(&v["id"]) == &instance.invocation
            && v["lastLaunch"]
                .get("supersededBy")
                .is_some_and(Value::is_null)
            && v["setup"]["item"]["selection"] == selected["selection"]
            && v["setup"]["item"]["item"] == selected["item"]
    })?;
    instance.invocation.as_str().map(str::to_owned)
}

pub(crate) fn select(
    state: &State,
    args: &Value,
    caller: &Value,
    c: &Context,
) -> Result<Option<Route>> {
    let Some(scheme) = scheme(&args["fetch"]) else {
        return Ok(None);
    };
    let capability = c.qualified("package-source.v1");
    const INCONSISTENT: &str = "Inconsistent package-source claims (PRV-013, PRV-016). Restore the provider registrations before installing.";
    let mut claimants = Vec::new();
    let mut error = None;
    for o in &state.objects {
        if o["kind"] != "Resource" || o.get("spec").is_some() || o["state"] == "retired" {
            continue;
        }
        if o.get("held").is_none() && o["first_start"] != true {
            error.get_or_insert_with(|| INCONSISTENT.to_owned());
            continue;
        }
        match registration::offers_source(o, &capability, &c.core_package) {
            Ok(false) => continue,
            Err(e) => {
                error.get_or_insert(e);
                continue;
            }
            Ok(true) => {}
        }
        let schemes = o["config"]["schemes"]
            .as_array()
            .map_or(&[][..], Vec::as_slice);
        if schemes.is_empty()
            || !access::object_by_id(state, &o["owner"]).is_some_and(|p| {
                p["kind"] == "Pool" && p["name"] == "core" && p.get("spec").is_none()
            })
        {
            error.get_or_insert_with(|| INCONSISTENT.to_owned());
        }
        let mut claims = false;
        for value in schemes {
            if let Some(name) = value.as_str().filter(|s| registration::valid_scheme(s)) {
                claims |= name.eq_ignore_ascii_case(scheme);
            } else {
                error.get_or_insert_with(|| INCONSISTENT.to_owned());
            }
        }
        if claims {
            claimants.push(o);
            if claimants.len() > 1 {
                error.get_or_insert_with(|| INCONSISTENT.to_owned());
            }
        }
    }
    if let Some(error) = error {
        return Err(error);
    }
    if let [o] = claimants.as_slice() {
        let op = c.qualified("fetch-package.v1");
        let inputs = json!({"address":args["address"],"version":args["version"],"digest":args["digest"],"fetch":args["fetch"]});
        let selected = &o["resolved_implementations"][&op];
        let held = &o["held"]["contexts"][selected["scope"].as_str().unwrap_or("")];
        return Ok(Some(Route::Provider {
            binding: json!([o["machine"], selected, held["version"], held["digest"]]),
            launch: launch(state, o, &op, c),
            call: json!({"provider":o["id"],"config":o["config"],"revision":o["revision"],"operation":op,
                "caller":caller,"inputs":inputs,"epoch":state.epoch()?}),
        }));
    }
    Ok(url::Url::parse(args["fetch"].as_str().unwrap())
        .ok()
        .filter(|url| matches!(url.scheme(), "https" | "file"))
        .map(Route::Direct))
}

impl Plan {
    pub fn route(&self) -> &Route {
        &self.route
    }

    pub fn current(&self, s: &State, c: &Context) -> bool {
        if s.epoch().ok() != Some(self.epoch)
            || !crate::stop::takes(s, &self.request, self.key.as_deref(), c)
            || s.source_requests.get(&self.access) != Some(&self.pending)
            || !recorded(s, &self.access, |r| {
                r["type"] == "access-decision" && r["data"] == self.pending.access
            })
            || self.pending.provider.as_ref().is_some_and(|p| {
                !recorded(s, &p.id, |r| {
                    let data = &r["data"];
                    r["type"] == "provider-call"
                        && data["started"] == true
                        && data["sourceRequest"] == self.access
                        && data["target"] == p.target
                        && data["operation"] == p.operation
                        && data["caller"] == self.pending.access["caller"]
                })
            })
        {
            return false;
        }
        let Ok(v) = access::evaluate_keyed(
            s,
            &access::PublicationView::new(s, c),
            &self.request,
            c,
            true,
            self.key.as_deref(),
        ) else {
            return false;
        };
        v.reason.is_none()
            && v.route["caller"] == self.pending.access["caller"]
            && v.route["conduit"] == self.pending.access["conduit"]
            && v.route["operation"] == c.qualified("install.v1")
            && !installed(s, &v.route["arguments"])
            && select(s, &v.route["arguments"], &self.pending.access["caller"], c)
                .ok()
                .flatten()
                .as_ref()
                == Some(&self.route)
    }

    pub fn current_at(&self, s: &State, c: &Context, time: &str) -> bool {
        self.current(s, c)
            && (!matches!(s.trust, crate::authority::Trust::Active(_))
                || access::object_by_id(s, &self.pending.access["conduit"])
                    .is_some_and(|path| access::unexpired(path, time)))
    }
}

// The shell supplies fresh allocation evidence. Only the original request can
// consume this reply, even if a second install asks for the same digest.
pub(super) fn resume(input: crate::Input, exchange: &Exchange) -> Result<crate::Input> {
    let Exchange::Resume(plan, ..) = exchange else {
        return Ok(input);
    };
    let crate::Input::Invoke {
        evidence,
        archive: None,
        ..
    } = input
    else {
        return Err("A package source reply requires its install request (PRV-017).".into());
    };
    Ok(crate::Input::Invoke {
        evidence,
        request: plan.request.clone(),
        key: plan.key.clone(),
        archive: None,
    })
}

pub(crate) fn installed(s: &State, args: &Value) -> bool {
    s.installed_packages
        .iter()
        .map(|p| &p.package)
        .chain(&s.preinstalled_snapshots)
        .any(|p| {
            p.address == args["address"]
                && packages::version_equal(&p.version, args["version"].as_str().unwrap_or(""))
        })
}

pub(crate) fn begin(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    request: &access::AccessRequest,
    key: Option<String>,
    route: Route,
) -> Result<Box<Plan>> {
    let access = t
        .records
        .iter_mut()
        .rev()
        .find(|r| r["type"] == "access-decision")
        .ok_or("Missing installation decision (REC-007)")?;
    access["data"]["fetching"] = json!(true);
    let id = access["id"].as_str().unwrap().to_owned();
    let mut pending = Pending {
        access: access["data"].clone(),
        provider: None,
    };
    *t.state
        .records
        .iter_mut()
        .rev()
        .find(|r| r["id"] == id)
        .unwrap() = access.clone();
    if let Route::Provider {
        call,
        launch: Some(_),
        ..
    } = &route
    {
        requests::record(
            t,
            a,
            c,
            "provider-call",
            json!({"sourceRequest":id,"caller":call["caller"],"target":call["provider"],
            "operation":call["operation"],"arguments":call["inputs"],"started":true}),
        )?;
        pending.provider = Some(Start {
            id: t.records.last().unwrap()["id"].as_str().unwrap().to_owned(),
            target: call["provider"].clone(),
            operation: call["operation"].clone(),
        });
    }
    t.state.source_requests.insert(id.clone(), pending.clone());
    t.decisions.push(decision(
        "fetch-package",
        &["PRV-017", "IFC-055", "REC-001"],
        &[],
        json!({"sourceRequest":id}),
        vec![],
    ));
    t.reply = json!({"fetching":true});
    Ok(Box::new(Plan {
        request: request.clone(),
        key,
        access: id,
        pending,
        epoch: t.state.epoch()?,
        route,
    }))
}

pub(crate) fn end(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    exchange: &Exchange,
) -> Result<Option<archives::ArchiveInput>> {
    let Exchange::Resume(plan, delivery, directory) = exchange else {
        return Ok(None);
    };
    if !t.state.source_requests.contains_key(&plan.access) {
        return Err("The package source request is absent or already ended (PRV-017, IMP-007). Discard this reply.".into());
    }
    let args = &plan.request.arguments;
    let current = plan.current_at(&t.state, c, &a.evidence.time);
    let delivery = if current
        && !matches!(plan.route, Route::Provider { launch: None, .. } if delivery.bytes().is_some())
    {
        delivery
    } else {
        &Delivery::Unknown
    };
    if let Route::Provider {
        call,
        launch: Some(_),
        ..
    } = &plan.route
    {
        let mut data = json!({"sourceRequest":plan.access,"target":call["provider"],"operation":call["operation"],"caller":call["caller"],"finished":true});
        match delivery {
            Delivery::Provider(archive) => {
                data["outcome"] = json!("succeeded");
                data["outputs"] = archive.output.clone();
            }
            // Portable evidence supplies the archive itself.
            Delivery::Bytes(bytes) => {
                data["outcome"] = json!("succeeded");
                data["outputs"] = json!({"archive":STANDARD.encode(bytes)});
            }
            Delivery::Unknown => {
                data["outcome"] = json!("unknown");
                if !current {
                    data["ruleId"] = json!("PRV-017");
                }
            }
            Delivery::Failed | Delivery::ExtensionRejected => {
                data["outcome"] = json!("failed");
                if matches!(delivery, Delivery::ExtensionRejected) {
                    data["extensionRevision"] = json!("v0");
                }
            }
            Delivery::MissingExtension | Delivery::NotSent => {
                data["reason"] = json!("unavailable");
                data["ruleId"] = json!("PKG-024");
                if matches!(delivery, Delivery::MissingExtension) {
                    data["ruleId"] = json!("IFC-037");
                    data["missingExtension"] =
                        json!(format!("{}implementation-interface", c.meta_prefix));
                }
            }
        }
        requests::record(t, a, c, "provider-call", data)?;
    }
    Ok(Some(archives::ArchiveInput {
        name: "install.v1".into(),
        address: args["address"].as_str().unwrap().into(),
        version: args["version"].as_str().unwrap().into(),
        digest: args["digest"].as_str().unwrap().into(),
        directory: directory.clone(),
        completion: match delivery.bytes() {
            Some(bytes) => archives::FetchCompletion::Complete {
                bytes: bytes.to_vec(),
            },
            None => archives::FetchCompletion::Unavailable,
        },
    }))
}

/// A challenge is a preview, not an installation. Commit only the source
/// ending. The proposed catalog and the signature check remain unpublished.
pub fn finish_preview(
    t: &mut Transition,
    evidence: &crate::Evidence,
    c: &Context,
    exchange: Exchange,
) -> Result<Reviewed> {
    let mut a = Allocation {
        evidence,
        cursor: 0,
    };
    let input = end(t, &mut a, c, &exchange)?;
    let (Exchange::Resume(plan, ..), Some(input)) = (exchange, input) else {
        return Err("PRV-017: missing source delivery for install preview".into());
    };
    t.state.source_requests.remove(&plan.access);
    Ok(Reviewed { plan, input })
}

pub(crate) fn link_end(t: &mut Transition, exchange: &Exchange) {
    match exchange {
        Exchange::Resume(plan, ..) => link(t, &json!(plan.access)),
        Exchange::Reviewed(preview) => link(t, &json!(preview.plan.access)),
        _ => {}
    }
}

pub(crate) fn link(t: &mut Transition, id: &Value) {
    if let Some(end) = t
        .records
        .iter_mut()
        .rev()
        .find(|r| r["type"] == "request-ended")
    {
        t.state.source_requests.remove(id.as_str().unwrap());
        end["data"]["sourceRequest"] = id.clone();
        *t.state
            .records
            .iter_mut()
            .rev()
            .find(|r| r["id"] == end["id"])
            .unwrap() = end.clone();
    }
}

// Neither a lost reply nor a record retry authorizes another read.
pub(crate) fn recover(t: &mut Transition, a: &mut Allocation<'_>, c: &Context) -> Result<()> {
    for (
        id,
        Pending {
            mut access,
            provider,
        },
    ) in std::mem::take(&mut t.state.source_requests)
    {
        if let Some(start) = provider {
            requests::record(
                t,
                a,
                c,
                "provider-call",
                json!({
                    "sourceRequest":id, "target":start.target, "operation":start.operation,
                    "caller":access["caller"], "finished":true, "outcome":"unknown","ruleId":"IMP-007"
                }),
            )?;
        }
        access.as_object_mut().unwrap().remove("fetching");
        access["sourceRequest"] = json!(id);
        access["reason"] = json!("unavailable");
        access["ruleId"] = json!("REC-007");
        access["dispatched"] = json!(false);
        requests::record(t, a, c, "request-ended", access)?;
    }
    Ok(())
}
