use crate::{Allocation, Context, Result, State, Transition, access, decision, pending, sign_in};
use serde_json::{Value, json};

/// This input is reserved for the machine role. It is never a manifest binding.
pub const DIRECTORY: &str = "AGENT_LOGIN_DIRECTORY";

/// Identity outlives the open grant. In particular a late end, retirement or a
/// hold must never look up a successor by its name.
pub(crate) fn id(agent: &Value) -> Option<&Value> {
    (agent["kind"] == "Agent" && agent.get("spec").is_none())
        .then(|| agent["login_link"].get("resource"))?
}

pub(crate) fn resource<'a>(state: &'a State, agent: &Value) -> Option<&'a Value> {
    access::object_by_id(state, id(agent)?)
}

/// LGN-013: a Type's `login` is the local name of one Conduit (`name.v1`).
/// The loader admits nothing else, so any other value is a broken embedding
/// input: an error, never a Conduit reason (crate docs).
pub(crate) fn check_declared_name(scope: &str, ty: &Value) -> Result<()> {
    let Some(login) = ty["spec"].get("login") else {
        return Ok(());
    };
    let name = login.as_str().unwrap_or_default();
    let mut chars = name.chars();
    if name.len() <= 63
        && chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        return Ok(());
    }
    Err(format!(
        "{scope}: Type {} states a login that is not a local Conduit name (LGN-013). Read submitted documents through the loader.",
        ty["metadata"]["name"].as_str().unwrap_or("?")
    ))
}

/// The local login name recorded on a resolved Agent, checked rather than
/// assumed, since an unchecked conversion would turn a broken input into a panic.
pub(crate) fn declared_name(agent: &Value) -> Result<&str> {
    agent["login_name"]
        .as_str()
        .ok_or_else(|| "an Agent's login is not a local Conduit name (LGN-013)".to_owned())
}

pub(crate) fn readable_and_writable(path: &Value) -> bool {
    path["protocol"] == "filesystem"
        && crate::grants::entries(path).is_ok_and(|entries| {
            ["read", "write"]
                .iter()
                .all(|op| entries.iter().any(|entry| entry.name == *op))
        })
}

pub(crate) fn bind(agent: &mut Value, path: &Value, resource: &Value) {
    agent["login_link"] = json!({"name":path["local_name"],"resource":resource["id"],
        "conduit":path["id"],"revision":path["revision"],"machine":access::id(&agent["machine"])});
}

/// Check the historical binding without opening it. A closed or removed
/// Conduit stays closed. An absent binding is never an unguarded fallback.
pub fn validate_store(state: &State) -> Result<()> {
    for agent in state
        .objects
        .iter()
        .filter(|o| o["kind"] == "Agent" && o.get("spec").is_none())
    {
        let name = agent.get("login_name");
        let link = &agent["login_link"];
        let invalid = "LGN-013: invalid stored login binding. Open a store with intact Agent and Conduit identities.";
        if agent.get("login_resource_place").is_some()
            || (agent.get("held").is_some()
                && crate::registration::held_login(agent)?.as_ref() != name)
        {
            return Err(invalid.into());
        }
        if name.is_none() && agent.get("login_link").is_none() {
            continue;
        }
        let target = resource(state, agent).ok_or(invalid)?;
        if !link["name"].is_string()
            || name != link.get("name")
            || !link["conduit"].is_string()
            || link["revision"].is_null()
            || target["kind"] != "Resource"
            || !link["machine"].is_string()
            || &link["machine"] != access::id(&agent["machine"])
            || &link["machine"] != access::id(&target["machine"])
            || access::object_by_id(state, &link["conduit"])
                .is_some_and(|p| !matches_link(agent, p))
        {
            return Err(invalid.into());
        }
    }
    Ok(())
}

fn matches_link(agent: &Value, path: &Value) -> bool {
    let link = &agent["login_link"];
    path["kind"] == "Conduit"
        && path["revision"] == link["revision"]
        && path["local_name"] == link["name"]
        && access::id(&path["consumer"]) == &agent["id"]
        && access::id(&path["target"]) == &link["resource"]
        && readable_and_writable(path)
}

/// LIF-043 and LIF-046: retirement marks the Agent retired before it asks for
/// the run its retire hook needs. Only that retirement, still in progress and
/// before shutdown is confirmed, may use the held login. Setup, model work and
/// any other invocation stay denied.
fn retiring(state: &State, agent: &Value, retirement: Option<&str>) -> bool {
    let Some(retirement) = retirement else {
        return false;
    };
    agent["retirement"] == retirement
        && agent["shutdown"] != "confirmed"
        && state.invocations.iter().any(|v| {
            v["id"] == retirement
                && v["state"] == "in-progress"
                && v["cancelled"] != true
                && v["retirement_of"] == agent["id"]
                && v["retirement"]["unregister"] != true
                && matches!(
                    v["retirement"]["phase"].as_str(),
                    Some("inspect-instance" | "read-secrets" | "run")
                )
        })
}

/// Placement and runtime facts a later open cannot repair. Setup checks only
/// these before its declarations, which report a closed or missing grant
/// themselves (CON-004, LIF-044).
fn compatible(
    state: &State,
    agent: &Value,
    resource: &Value,
) -> std::result::Result<(), &'static str> {
    let link = &agent["login_link"];
    if state.objects.iter().any(|m| {
        m["kind"] == "Machine" && m.get("host").is_some() && crate::machines::placed_on(agent, m)
    }) {
        return Err("the Agent is placed on a guest without login mount support");
    }
    if !link["machine"].is_string()
        || access::id(&agent["machine"]) != &link["machine"]
        || access::id(&resource["machine"]) != &link["machine"]
    {
        return Err("the Agent and the Resource have different placements");
    }
    Ok(())
}

fn eligible(
    state: &State,
    agent: &Value,
    retirement: Option<&str>,
) -> std::result::Result<(), &'static str> {
    let link = &agent["login_link"];
    if access::object_by_id(state, &agent["id"]).is_none_or(|current| {
        current["login_link"] != *link
            || (current["state"] == "retired" && !retiring(state, current, retirement))
    }) {
        return Err("the Agent no longer holds this login grant");
    }
    let resource = resource(state, agent).ok_or("the login Resource is absent")?;
    compatible(state, agent, resource)?;
    if resource["kind"] != "Resource" || resource["state"] == "retired" {
        return Err("the login Resource is no longer eligible");
    }
    let path =
        access::object_by_id(state, &link["conduit"]).ok_or("the login Conduit has closed")?;
    if !access::open(path) || !matches_link(agent, path) {
        return Err("the held login Conduit is not open for read and write");
    }
    if ["read", "write"]
        .iter()
        .any(|op| crate::grants::restriction(path, op).is_some())
    {
        return Err("the login grant requires an unavailable restriction check (ACC-014)");
    }
    Ok(())
}

/// The runner binds this request to its reservation before resolving either
/// home. Public input has no directory, volume, or Instance selector.
#[derive(Clone, Debug, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct Mount {
    pub agent: String,
    pub resource: String,
    pub machine: String,
    pub conduit: String,
    pub revision: Value,
    pub instance: String,
}

/// `invocation` is the run's own invocation. It matters only for a retiring
/// Agent, whose retire hook run is permitted under [`retiring`].
pub fn mount(
    state: &State,
    subject: &str,
    instance: &str,
    requested: Option<&Value>,
    invocation: &str,
) -> Result<Option<Mount>> {
    let agent = access::object_by_id(state, &json!(subject));
    if agent.and_then(|o| o.get("login_link")) != requested {
        return Err(
            "LGN-013: missing or stale login mount. Repeat setup with the declared Conduit.".into(),
        );
    }
    let Some(agent) = agent else { return Ok(None) };
    if agent.get("login_link").is_none() {
        return Ok(None);
    }
    eligible(state, agent, Some(invocation)).map_err(|why| {
        format!("INST-009: no login mount because {why}. Check the Agent's login Conduit.")
    })?;
    let link = &agent["login_link"];
    let field = |key: &str| {
        link[key]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| format!("LGN-013: missing login {key}"))
    };
    Ok(Some(Mount {
        agent: subject.into(),
        resource: field("resource")?,
        machine: field("machine")?,
        conduit: field("conduit")?,
        revision: link["revision"].clone(),
        instance: instance.into(),
    }))
}

/// `retirement` names the in-progress retirement asking for its hook run, if
/// any. Every other caller passes `None`.
pub(crate) fn run_diagnostic(
    state: &State,
    agent: &Value,
    retirement: Option<&str>,
) -> Option<Value> {
    agent.get("login_name")?;
    let why = eligible(state, agent, retirement).err()?;
    Some(home_diagnostic(state, agent, why))
}

/// Setup's check before its declarations. A missing Resource or a closed grant
/// is left to the declaration that names it and to [`run_diagnostic`].
pub(crate) fn placement_diagnostic(state: &State, agent: &Value) -> Option<Value> {
    agent.get("login_name")?;
    let why = compatible(state, agent, resource(state, agent)?).err()?;
    Some(home_diagnostic(state, agent, why))
}

fn home_diagnostic(state: &State, agent: &Value, why: &str) -> Value {
    let target = resource(state, agent)
        .map(label)
        .unwrap_or_else(|| "the missing login Resource".into());
    json!({"ruleId":"INST-009","level":"error","message":{"text":format!(
        "Cannot supply the home of {target} because {why}. Check placement and open the declared login Conduit before setup."
    )}})
}

pub(crate) fn label(object: &Value) -> String {
    format!(
        "{}/{} ({})",
        object["kind"].as_str().unwrap_or("Object"),
        object["name"].as_str().unwrap_or_default(),
        object["id"].as_str().unwrap_or_default()
    )
}

pub(crate) struct WorkHold {
    pub(crate) rule: &'static str,
    pub(crate) message: String,
    pub(crate) actions: Vec<Value>,
}

pub(crate) fn hold_work(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    agent: &Value,
    route: &Value,
    access_record: &str,
) -> Result<Option<WorkHold>> {
    if agent.get("login_name").is_some()
        && let Err(why) = eligible(&t.state, agent, None)
    {
        return Ok(Some(WorkHold {
            rule: "LGN-013",
            message: format!(
                "Model work is unavailable because {why}. Check the Agent's declared login Conduit before trying again."
            ),
            actions: Vec::new(),
        }));
    }
    let Some(resource) = resource(&t.state, agent).cloned() else {
        return Ok(None);
    };
    let held = sign_in::request_is_held(&t.state, &resource, &Value::Null);
    let undone = sign_in::request_is_held_for_sign_in_undone(&t.state, &resource["id"]);
    let time = &a.evidence.time;
    let running = pending::login_notice(&t.state, &resource)
        .filter(|entry| entry["action"]["answer"]["value"] != "acknowledged")
        .and_then(|notice| {
            t.state
                .invocations
                .iter()
                .find(|v| {
                    // The dispatch check after discovery must not count this
                    // same attempt as the other turn on a lapsed login.
                    v["state"] == "in-progress"
                        && v["id"] != route["invocation"]
                        && v.get("guard_wait").is_none()
                        && v["contract"]["spec"]["startsModelWork"] == true
                        && id(&v["held_target"]) == Some(&resource["id"])
                })
                .map(|running| (notice.clone(), running.clone()))
        });
    if !held && !undone && running.is_none() {
        return Ok(None);
    }
    let rule = if !held && undone {
        "LGN-005"
    } else {
        "LGN-003"
    };
    let resource_label = label(&resource);
    let mut causes = Vec::new();
    let mut actions = Vec::new();
    if held {
        if let sign_in::ExpectedAccount::Set { pointer, account } =
            sign_in::expected_account(&resource, c)?
        {
            let raised = pending::raise_sign_in(
                &mut t.state,
                &mut t.feed,
                &resource,
                account,
                &pointer,
                pending::SignInRequest::Held {
                    access_record_id: access_record,
                    operation: route["operation"].as_str().unwrap_or_default(),
                },
                a,
            )?;
            if let Some(action) = raised {
                cite_action(t, &resource, &action["id"], "raise-login-sign-in-action");
            }
        }
        causes.push(format!("The Agent's login Resource {resource_label} awaits sign-in to its expected account, so the request was not dispatched. Send it again once root's sign-in.v1 for that Resource has signed it in."));
    }
    if undone {
        let prefix = if rule == "LGN-005" {
            ""
        } else {
            "Under LGN-005, "
        };
        causes.push(format!("{prefix}sign-in-undone is false for the Agent's login Resource {resource_label}, so the request was not dispatched. Send it again once an account check within sign-in.v1 or setup finds the expected account or none."));
    }
    if held || undone {
        actions.extend(
            pending::unanswered_sign_in(&t.state, &resource, time)
                .map(|action| action["id"].clone()),
        );
    }
    if let Some((entry, running)) = running {
        let notice = if let Some(id) = pending::unanswered_login_notice(&t.state, &resource, time) {
            id.clone()
        } else {
            let id = pending::store_login_notice(&mut t.state, &mut t.feed, &resource, entry, a)?;
            cite_action(t, &resource, &id, "renew-login-notice");
            id
        };
        let mut call = "a call of an Agent of it".to_owned();
        if let Some(agent) = access::object_by_id(&t.state, &running["target"])
            && access::may_inspect(&t.state, &route["caller"], agent, c)?
        {
            call = format!(
                "invocation {} of Agent/{}",
                running["id"].as_str().unwrap_or_default(),
                agent["name"].as_str().unwrap_or_default()
            );
        }
        let notice_label = notice.as_str().unwrap_or_default();
        let prefix = if rule == "LGN-003" {
            "A call"
        } else {
            "Under LGN-003, a call"
        };
        causes.push(format!("{prefix} on the login Resource {resource_label} reported its login lapsed, so its Agents' calls that start model work run one at a time, and {call} is in progress. The request was not dispatched. Send it again once that call ends. Root lifts this by answering notice {notice_label} acknowledged."));
        actions.push(notice);
    }
    let tool = route["tool"].as_str().ok_or("held request has no tool")?;
    t.decisions.push(decision(
        "hold-login-resource-work",
        &["LGN-003", "LGN-005", "OPS-023", "IFC-025"],
        &[],
        json!({"object":resource["id"]}),
        vec![],
    ));
    Ok(Some(WorkHold {
        rule,
        message: format!(
            "{tool} reports unavailable under {rule}: {}",
            causes.join(" ")
        ),
        actions,
    }))
}

pub(crate) fn report_lapse(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    agent: &Value,
    resource: &Value,
    invocation: &Value,
    trigger: &sign_in::Trigger,
) -> Result<(String, Vec<Value>)> {
    let resource_label = label(resource);
    let prefix = match trigger {
        sign_in::Trigger::LapsedLogin => "The implementation reports a missing or lapsed login",
        sign_in::Trigger::UrlElicitation => {
            "The implementation asked for a URL elicitation outside sign-in.v1, which reports a missing or lapsed login"
        }
    };
    let sign_in::ExpectedAccount::Set { pointer, account } =
        sign_in::expected_account(resource, c)?
    else {
        return Ok((
            format!(
                "{prefix}, but the expected account of the Agent's login Resource {resource_label} is not set, so no sign-in action is raised."
            ),
            vec![],
        ));
    };
    if let Some(action) = pending::raise_sign_in(
        &mut t.state,
        &mut t.feed,
        resource,
        account,
        &pointer,
        pending::SignInRequest::LoginLapse {
            invocation,
            trigger: trigger.label(),
        },
        a,
    )? {
        cite_action(t, resource, &action["id"], "raise-login-sign-in-action");
    }
    let time = &a.evidence.time;
    let mut actions: Vec<_> = pending::unanswered_sign_in(&t.state, resource, time)
        .map(|action| action["id"].clone())
        .into_iter()
        .collect();
    let mut notice = pending::unanswered_login_notice(&t.state, resource, time).cloned();
    if notice.is_none()
        && invocation["contract"]["spec"]["startsModelWork"] == true
        && resource["state"] != "retired"
    {
        let new = pending::login_notice_for_lapse(
            &mut t.state,
            &mut t.feed,
            resource,
            agent,
            invocation,
            a,
        )?;
        cite_action(t, resource, &new, "raise-login-notice");
        notice = Some(new);
    }
    let mut cause = format!(
        "{prefix}, for the Agent's login Resource {resource_label}. The report places no Agent on hold and may be a refresh collision while the login is good. The Agent may send its request again. If the login is gone, root sends sign-in.v1 for {resource_label} to sign in all its Agents."
    );
    if !actions.is_empty() {
        cause.push_str(" The Resource's sign-in action is pending.");
    }
    if let Some(notice) = notice {
        cause.push_str(&format!(" Until root answers notice {} acknowledged, the login takes one call that starts model work at a time.", notice.as_str().unwrap_or_default()));
        actions.push(notice);
    }
    Ok((cause, actions))
}

fn cite_action(t: &mut Transition, resource: &Value, id: &Value, action: &str) {
    t.decisions.push(decision(
        action,
        &["PND-001", "LGN-003", "PND-012"],
        &["DL19"],
        json!({"action":id,"object":resource["id"]}),
        vec![],
    ));
}
