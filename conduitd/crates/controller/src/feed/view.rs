//! One short-lived view per scan or release. No cached permission survives it.
use super::*;
use crate::{Context, grants, pending, records};

pub const DENIED: &str = "ACC-001: obtain current permission to read this Fleet";

pub struct View<'a> {
    pub grant: Option<&'a str>,
    state: &'a State,
    ctx: &'a Context,
    identity: &'a access::Identity,
    holder: &'a Value,
    visible: BTreeSet<String>,
    at: &'a str,
}

impl<'a> View<'a> {
    pub fn new(
        state: &'a State,
        ctx: &'a Context,
        identity: &'a access::Identity,
        at: &'a str,
        scope: &str,
        route: Option<&str>,
    ) -> Result<Self> {
        let holder = access::established(state, identity).map_err(|_| DENIED)?;
        let fleet = state
            .objects
            .iter()
            .find(|o| o["kind"] == "Fleet" && o.get("spec").is_none() && o["id"] == scope);
        let visible = records::visible_objects(state, ctx, &holder["id"], at)?;
        let mut grant = None;
        let permitted = match (holder["kind"].as_str(), route) {
            (Some("Interface"), None) if scope.is_empty() => !visible.is_empty(),
            (Some("Interface"), None) => fleet.is_some_and(|f| {
                visible.contains(scope)
                    || state.objects.iter().any(|o| {
                        o["kind"] == "Agent"
                            && access::id(&o["owner"]) == &f["id"]
                            && o["id"].as_str().is_some_and(|id| visible.contains(id))
                    })
            }),
            (Some("Agent"), Some(local)) if holder["state"] == "ready" => {
                let op = ctx.qualified("history.v1");
                grant = fleet
                    .filter(|f| f["state"] == "ready")
                    .and_then(|f| {
                        state.objects.iter().find(|p| {
                            access::open(p)
                                && p["local_name"] == local
                                && access::id(&p["consumer"]) == &holder["id"]
                                && access::id(&p["target"]) == &f["id"]
                                && grants::includes(p, &op)
                                && grants::restriction(p, &op).is_none()
                                && access::unexpired(p, at)
                                && p.get("requirements")
                                    .is_none_or(|r| r.as_object().is_some_and(|m| m.is_empty()))
                        })
                    })
                    .and_then(|p| p["id"].as_str());
                let publication = access::PublicationView::new(state, ctx);
                grant.is_some_and(|id| {
                    crate::schemas::publish(
                        &publication,
                        holder["id"].as_str().unwrap_or_default(),
                        id,
                        &op,
                        ctx,
                    )
                    .is_ok_and(|(v, _)| v["tool"]["name"] == format!("{local}.history.v1"))
                })
            }
            _ => false,
        };
        if !permitted {
            return Err(DENIED.into());
        }
        Ok(Self {
            grant,
            state,
            ctx,
            identity,
            holder,
            visible,
            at,
        })
    }

    /// A record offset is a lookup hint only. A purge can move the record
    /// between a scan and the last write, so always verify its immutable ID.
    pub fn project(&self, entry: &Entry, record: Option<usize>) -> Option<Value> {
        let Self {
            state,
            ctx,
            identity,
            holder,
            visible,
            at,
            ..
        } = self;
        let mut change = entry.change.clone();
        let can_see = |id: &Value| id.as_str().is_some_and(|i| visible.contains(i));
        let root = state.trust.active().is_ok_and(|a| a.root == holder["id"]);
        match entry.kind.as_str() {
            "record" => {
                let id = change["record"].as_str()?;
                let r = record
                    .and_then(|i| state.records.get(i))
                    .filter(|r| r["id"] == id)
                    .or_else(|| state.records.iter().find(|r| r["id"] == id))?;
                if !root
                    && !visible
                        .iter()
                        .any(|id| records::record_names(r, &json!(id)))
                {
                    return None;
                }
            }
            "pending-added" | "pending-answered" => {
                let id = change["action"].as_str()?;
                let action = pending::action_named(state, id, Some(at), ctx)?;
                if records::inbox(state, ctx, identity, at, Some(id)).is_err()
                    && !(pending::action_for_answer(state, holder, None, &action["id"], ctx)
                        .is_some()
                        && (root
                            || action["subject"]
                                .as_array()?
                                .iter()
                                .any(|o| can_see(&o["id"]))))
                {
                    return None;
                }
            }
            "machine-status" if can_see(&change["machine"]) => {}
            // Inspection follows the object. A later Instance of that
            // object has a different identity (INST-012, INST-013).
            "instance-state"
                if can_see(&change["object"])
                    && change["instance"].as_str().is_some_and(|id| !id.is_empty())
                    && matches!(
                        change["state"].as_str(),
                        Some("starting" | "running" | "stopping" | "ended" | "unknown" | "lost")
                    ) => {}
            "turn-started" | "turn-ended" if can_see(&change["agent"]) => {
                if change.get("output").is_some() {
                    let held = state.invocations.iter().find(|v| {
                        v["id"] == change["invocation"] && v["attempt"] == change["attempt"]
                    });
                    let may_read = held.is_some_and(|v| {
                        holder["id"].as_str().is_some_and(|actor| {
                            access::continuation(state, ctx, actor, v, true)
                                .is_ok_and(|grant| access::unexpired(grant, at))
                        }) && v["private_exchange"] != true
                            && !v["filters"].as_array().is_some_and(|a| !a.is_empty())
                    });
                    if !may_read || held.is_none_or(|v| !v["retained"].is_object()) {
                        change.as_object_mut()?.remove("output");
                        if may_read || held.is_none() {
                            change["gap"] = json!({"missing":"output"});
                        }
                    }
                }
            }
            _ => return None,
        }
        Some(json!({"eventId":entry.id,"kind":entry.kind,"change":change}))
    }
}
