//! CON-038..041. The grant owns the count. Keep its identity after close so
//! neither a reused local name nor an ordinary turn grant can replace it.
use crate::{Context, Result, State, access, guard, inventory, limits::instant, login_resource};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const TEMPLATE: &str = "example.org/conduit/agent#turn";
pub(crate) const TURN: &str = "example.org/conduit/agent#turn.v1";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Usage {
    name: String,
    revision: String,
    consumer: String,
    target: String,
    turns: u64,
    deadline: String,
    used: u64,
    expired: bool,
}

// SCH-005/006. Every integer in this range is exact in binary64.
fn turn_count(value: &Value) -> Option<u64> {
    let n = value.as_f64()?;
    (n.fract() == 0.0 && (1.0..=9_007_199_254_740_991.0).contains(&n)).then_some(n as u64)
}

fn bad_terms(terms: &Value) -> Option<&'static str> {
    if !terms["name"].as_str().is_some_and(|name| {
        name.len() <= 63
            && name.starts_with(|c: char| c.is_ascii_lowercase())
            && name
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
    }) {
        return Some("/assignment/name");
    }
    if turn_count(&terms["turns"]).is_none() {
        return Some("/assignment/turns");
    }
    if !terms["deadline"]
        .as_str()
        .is_some_and(|s| matches!(s.as_bytes().get(10), Some(b'T' | b't')) && instant(s).is_some())
    {
        return Some("/assignment/deadline");
    }
    (terms.as_object()?.len() != 3).then_some("/assignment")
}

// Direct registration can supply object documents without the sectioned loader.
pub(crate) fn misplaced(doc: &Value) -> Option<String> {
    if doc["spec"].get("assignment").is_some() {
        return Some("/spec/assignment".into());
    }
    if let Some(slots) = doc["spec"]["conduits"].as_object() {
        for (slot, child) in slots {
            if child.get("assignment").is_some() {
                return Some(format!("/spec/conduits/{slot}/assignment"));
            }
        }
    }
    if doc["kind"] == "Conduit" {
        for field in ["turns", "deadline", "assignment"] {
            if doc["from"] == TEMPLATE && doc["arguments"].get(field).is_some() {
                return Some(format!("/arguments/{field}"));
            }
            if field != "assignment" && doc.get(field).is_some() {
                return Some(format!("/{field}"));
            }
        }
    }
    let terms = doc.get("assignment")?;
    if doc["kind"] != "Conduit"
        || doc["from"] != TEMPLATE
        || doc["consumer"]["kind"] != "Interface"
        || doc["target"]["kind"] != "Agent"
        || doc.as_object()?.keys().any(|k| {
            !matches!(
                k.as_str(),
                "apiVersion"
                    | "kind"
                    | "metadata"
                    | "from"
                    | "consumer"
                    | "target"
                    | "arguments"
                    | "values"
                    | "as"
                    | "assignment"
            )
        })
    {
        return Some("/assignment".into());
    }
    bad_terms(terms).map(String::from)
}

impl Usage {
    fn new(path: &Value) -> Option<Self> {
        let terms = path.get("assignment")?;
        if bad_terms(terms).is_some()
            || path["from"] != TEMPLATE
            || path.get("nested").is_some()
            || path["operations"] != json!([TURN])
        {
            return None;
        }
        Some(Self {
            name: terms["name"].as_str()?.into(),
            revision: path["revision"].as_str()?.into(),
            consumer: access::id(&path["consumer"]).as_str()?.into(),
            target: access::id(&path["target"]).as_str()?.into(),
            turns: turn_count(&terms["turns"])?,
            deadline: terms["deadline"].as_str()?.into(),
            used: 0,
            expired: false,
        })
    }

    fn matches(&self, path: &Value) -> bool {
        Self::new(path).is_some_and(|mut current| {
            current.used = self.used;
            current.expired = self.expired;
            current == *self && self.used <= self.turns
        })
    }
}

pub(crate) fn resolved(consumer: &Value, target: &Value, operations: &[String]) -> bool {
    consumer["kind"] == "Interface" && target["kind"] == "Agent" && operations == [TURN]
}

pub(crate) fn register(state: &mut State, path: &Value, time: &str) -> bool {
    let Some(mut new) = Usage::new(path) else {
        return false;
    };
    let Some(id) = path["id"].as_str() else {
        return false;
    };
    if let Some(old) = state.assignment_usage.get(id) {
        if old.name != new.name
            || old.consumer != new.consumer
            || old.target != new.target
            || new.turns > old.turns
            || new.turns < old.used
            || instant(&new.deadline) > instant(&old.deadline)
            || old.revision == new.revision && !old.matches(path)
        {
            return false;
        }
        new.used = old.used;
        new.expired = old.expired;
    } else if state
        .assignment_usage
        .values()
        .any(|u| u.target == new.target && u.name == new.name)
    {
        return false;
    }
    new.expired |= instant(time) >= instant(&new.deadline);
    state.assignment_usage.insert(id.to_owned(), new);
    true
}

pub(crate) fn validate(state: &State, path: &Value) -> Result<()> {
    let usage = path["id"]
        .as_str()
        .and_then(|id| state.assignment_usage.get(id));
    if (usage.is_some() || path.get("assignment").is_some())
        && !usage.is_some_and(|u| u.matches(path))
    {
        return Err("CON-041: stored assignment no longer matches its grant or count".into());
    }
    Ok(())
}

pub(crate) fn observe(state: &mut State, time: &str) {
    if state.assignment_usage.is_empty() {
        return;
    }
    if let Some(now) = instant(time) {
        for u in state.assignment_usage.values_mut().filter(|u| !u.expired) {
            u.expired = instant(&u.deadline).is_some_and(|end| now >= end);
        }
    }
}

pub(crate) fn worker(state: &State, target: &Value) -> bool {
    state
        .assignment_usage
        .values()
        .any(|u| target == u.target.as_str())
}

pub(crate) fn status(state: &State, path: &Value, closed: bool) -> Option<Value> {
    let u = state.assignment_usage.get(path["id"].as_str()?)?;
    Some(
        json!({"name":u.name,"turns":u.turns,"deadline":u.deadline,"used":u.used,
        "remaining":u.turns.checked_sub(u.used),"closed":closed,"expired":u.expired,
        "enforcement":{"turns":"enforced","deadline":"enforced"}}),
    )
}

pub(crate) type Denial = (&'static str, &'static str);
const UNKNOWN: Denial = ("unavailable", "CON-040");
const REFUSED: Denial = ("refused", "ACC-001");

pub(crate) fn opening(
    state: &State,
    grant: &Value,
    authority: Option<&Value>,
    time: &str,
) -> Option<Denial> {
    let terms = grant.get("assignment")?;
    let Some(end) = terms["deadline"].as_str().and_then(instant) else {
        return Some(UNKNOWN);
    };
    if let Some(limit) = authority
        .and_then(|p| p.get("grantEnd"))
        .filter(|limit| !limit.is_null())
        && limit
            .as_str()
            .and_then(instant)
            .is_none_or(|ceiling| end > ceiling)
    {
        return Some(("refused", "ACC-061"));
    }
    let Some(now) = instant(time) else {
        return Some(UNKNOWN);
    };
    let usage = grant["id"]
        .as_str()
        .and_then(|id| state.assignment_usage.get(id));
    if !usage.is_some_and(|u| u.matches(grant)) {
        return Some(UNKNOWN);
    }
    (now >= end || usage.is_some_and(|u| u.expired)).then_some(("invalid", "ACC-061"))
}

pub(crate) fn capacity(state: &State, id: &Value, time: &str) -> std::result::Result<(), Denial> {
    let u = state
        .assignment_usage
        .get(id.as_str().ok_or(UNKNOWN)?)
        .ok_or(UNKNOWN)?;
    let now = instant(time).ok_or(UNKNOWN)?;
    let end = instant(&u.deadline).ok_or(UNKNOWN)?;
    if u.expired || now >= end || u.turns.checked_sub(u.used).ok_or(UNKNOWN)? == 0 {
        return Err(("refused", "CON-040"));
    }
    Ok(())
}

// IMP-013. No signed spending approval is available in this build. Preserve a
// guard's own denial. An uncertain allowance cannot spend a single use.
pub(crate) fn spending_hold(
    state: &State,
    target: &Value,
    time: &str,
    c: &Context,
) -> Result<bool> {
    let Some(login) = login_resource::resource(state, target) else {
        return Ok(false);
    };
    if inventory::object_type(login, c)?["spec"]["guard"]["levers"]
        .as_str()
        .is_none()
    {
        return Ok(true);
    }
    let id = login["id"].as_str().ok_or("login has no ID")?;
    Ok(guard::current(state, id, time).is_some_and(|r| {
        r["allow"] == true
            && (matches!(
                r["reason"].as_str(),
                Some("cannot-tell" | "included-spent" | "paid-from-first-token")
            ) || r["paidUsage"]["inUse"] == true
                || r["window"]["usedPercent"]
                    .as_f64()
                    .is_some_and(|p| p >= 100.0))
    }))
}

// Re-evaluate the original client and tool, then compare identities. A tool
// with the same spelling can now resolve to a different Conduit.
pub(crate) fn debit(
    state: &mut State,
    i: usize,
    time: &str,
    c: &Context,
) -> Result<std::result::Result<Value, Denial>> {
    let v = &state.invocations[i];
    let Some(path) = access::object_by_id(state, &v["conduit"]) else {
        return Ok(Err(REFUSED));
    };
    if !access::open(path)
        || path["revision"] != v["assignmentRevision"]
        || access::id(&path["target"]) != &v["target"]
        || access::id(&path["consumer"]) != &v["sender"]
        || v["operation"] != TURN
    {
        return Ok(Err(REFUSED));
    }
    let request: access::AccessRequest = serde_json::from_value(json!({
        "identity":{"kind":"object","id":v["sender"],"client":v["client"]},
        "tool":v["assignmentTool"],"arguments":v["arguments"]
    }))
    .map_err(|e| e.to_string())?;
    let verdict = access::evaluate(
        state,
        &access::PublicationView::new(state, c),
        &request,
        c,
        false,
    )?;
    if let Some(reason) = verdict.reason {
        return Ok(Err((reason, verdict.rules[0])));
    }
    if verdict.route["conduit"] != v["conduit"] || verdict.route["operation"] != TURN {
        return Ok(Err(REFUSED));
    }
    let Some(target) = access::object_by_id(state, &v["target"]) else {
        return Ok(Err(REFUSED));
    };
    if target["revision"] != v["revision"] {
        return Ok(Err(REFUSED));
    }
    if spending_hold(state, target, time, c)? {
        return Ok(Err(("unavailable", "IMP-013")));
    }
    if let Some(login) = login_resource::id(target).and_then(Value::as_str)
        && !guard::current(state, login, time).is_some_and(|r| r["allow"] == true)
    {
        return Ok(Err(("unavailable", "LGN-006")));
    }
    if let Err(reason) = capacity(state, &v["conduit"], time) {
        return Ok(Err(reason));
    }
    let id = v["conduit"].as_str().ok_or("assignment has no grant")?;
    let u = state
        .assignment_usage
        .get(id)
        .ok_or("assignment has no usage")?;
    if !u.matches(path) {
        return Ok(Err(UNKNOWN));
    }
    let Some(used) = u.used.checked_add(1) else {
        return Ok(Err(UNKNOWN));
    };
    let debit = json!({"name":u.name,"revision":u.revision,"used":used});
    let single = login_resource::id(target)
        .and_then(Value::as_str)
        .filter(|login| guard::current(state, login, time).is_some_and(|r| r["singleUse"] == true))
        .map(String::from);
    if let Some(selection) = v.get("guard_selection")
        && (single.as_deref() != selection["login"].as_str()
            || !single
                .as_ref()
                .is_some_and(|login| selection["report"] == state.guard_reports[login].invocation))
    {
        return Ok(Err(("unavailable", "LGN-006")));
    }
    state.assignment_usage.get_mut(id).unwrap().used = used;
    if let Some(login) = single {
        state.invocations[i]["singleUse"] = json!({
            "login": login, "report": state.guard_reports[&login].invocation
        });
        guard::end(
            &mut state.guard_reports,
            &login,
            time,
            guard::End::SingleUse,
            None,
        );
    }
    Ok(Ok(debit))
}

pub(crate) fn unsent(state: &mut State, v: &Value, route: &mut Value) -> Result<()> {
    if let Some(debit) = v.get("debit") {
        // Only the active attempt owns this debit. A narrower revision of
        // the same grant inherited the charge, including after close.
        let u = v["conduit"]
            .as_str()
            .and_then(|id| state.assignment_usage.get_mut(id))
            .filter(|u| debit["revision"] == v["assignmentRevision"] && debit["name"] == u.name)
            .ok_or("CON-041: missing assignment for proved-unsent dispatch")?;
        u.used = u
            .used
            .checked_sub(1)
            .ok_or("CON-041: proved-unsent dispatch has no debit")?;
        if let Some(stone) = state
            .tombstones
            .values_mut()
            .find(|s| s["object"]["id"] == v["conduit"])
        {
            stone["assignment"]["used"] = json!(u.used);
            stone["assignment"]["remaining"] = json!(u.turns.checked_sub(u.used));
        }
        if let Some(single) = v.get("singleUse") {
            guard::undo_single_use(state, single);
        }
        route["debitReversed"] = debit.clone();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assignment_resolved_endpoints_and_operations() {
        let client = json!({"kind":"Interface"});
        let agent = json!({"kind":"Agent"});
        let turn = [TURN.to_owned()];
        assert!(resolved(&client, &agent, &turn));
        assert!(!resolved(&agent, &agent, &turn));
        assert!(!resolved(&client, &client, &turn));
        assert!(!resolved(
            &client,
            &agent,
            &[
                TURN.into(),
                "example.org/conduit/agent#new-conversation.v1".into()
            ]
        ));
        assert!(!resolved(&client, &agent, &["*".into()]));
    }

    #[test]
    fn assignment_correction_requires_the_original_debit() {
        let mut state = State::default();
        let grant = json!({"id":"grant","revision":"later","from":TEMPLATE,"operations":[TURN],
            "consumer":"client","target":"worker","assignment":{"name":"job","turns":2,"deadline":"2026-12-11T00:00:00Z"}});
        assert!(register(&mut state, &grant, "2026-12-10T00:00:00Z"));
        state.assignment_usage.get_mut("grant").unwrap().used = 2;
        let v = json!({"conduit":"grant","assignmentRevision":"original","debit":{"name":"job","revision":"original","used":1}});
        for field in ["revision", "name"] {
            let mut wrong = v.clone();
            wrong["debit"][field] = json!("other");
            assert!(unsent(&mut state, &wrong, &mut json!({})).is_err());
            assert_eq!(state.assignment_usage["grant"].used, 2);
        }
        unsent(&mut state, &v, &mut json!({})).unwrap();
        assert_eq!(state.assignment_usage["grant"].used, 1);
    }

    #[test]
    fn assignment_checks_authored_slots_and_resolved_bounds() {
        for (document, pointer) in [
            (json!({"spec":{"assignment":{}}}), "/spec/assignment"),
            (
                json!({"spec":{"conduits":{"slot":{"assignment":{}}}}}),
                "/spec/conduits/slot/assignment",
            ),
            (json!({"kind":"Conduit","turns":1}), "/turns"),
            (
                json!({"kind":"Conduit","from":TEMPLATE,"arguments":{"assignment":{}}}),
                "/arguments/assignment",
            ),
        ] {
            assert_eq!(misplaced(&document).as_deref(), Some(pointer));
        }
        let grant = json!({"id":"grant","revision":"one","from":TEMPLATE,"operations":[TURN],
            "consumer":"client","target":"worker","assignment":{"name":"job","turns":3,"deadline":"2026-12-11T00:00:00Z"}});
        let now = "2026-12-10T00:00:00Z";
        let later = "2026-12-12T00:00:00Z";
        for (field, value) in [
            ("nested", json!(true)),
            ("from", json!("other")),
            ("operations", json!([TURN, "other"])),
        ] {
            let mut wrong = grant.clone();
            wrong[field] = value;
            assert!(Usage::new(&wrong).is_none());
        }
        let mut wrong = grant.clone();
        wrong["assignment"]["turns"] = json!(0);
        assert!(Usage::new(&wrong).is_none());
        let mut state = State::default();
        assert_eq!(opening(&state, &grant, None, now), Some(UNKNOWN));
        assert!(register(&mut state, &grant, later));
        assert!(state.assignment_usage["grant"].expired);
        assert_eq!(
            opening(&state, &grant, None, now),
            Some(("invalid", "ACC-061"))
        );
        state.assignment_usage.get_mut("grant").unwrap().used = 2;
        let mut revised = grant.clone();
        revised["assignment"]["turns"] = json!(2);
        assert!(!register(&mut state, &revised, now));
        revised["revision"] = json!("two");
        assert!(register(&mut state, &revised, now));
        assert!(state.assignment_usage["grant"].expired);
        revised["revision"] = json!("three");
        revised["assignment"]["turns"] = json!(1);
        assert!(!register(&mut state, &revised, now));
    }

    #[test]
    fn assignment_narrowing_preserves_usage_and_rejects_refills() {
        let mut state = State::default();
        let mut grant = json!({"id":"grant","revision":"one","from":TEMPLATE,
            "operations":[TURN],"consumer":"dispatch","target":"worker",
            "assignment":{"name":"work","turns":3,"deadline":"2026-12-10T00:00:00.0000000001Z"}});
        let now = "2026-12-10T00:00:00Z";
        assert!(register(&mut state, &grant, now));
        state.assignment_usage.get_mut("grant").unwrap().used = 1;
        grant["revision"] = json!("two");
        grant["assignment"]["turns"] = json!(2);
        assert!(register(&mut state, &grant, now));
        assert_eq!(status(&state, &grant, false).unwrap()["remaining"], 1);
        assert_eq!(
            capacity(&state, &grant["id"], "indeterminate"),
            Err(UNKNOWN)
        );
        assert!(capacity(&state, &grant["id"], now).is_ok());
        let end = grant["assignment"]["deadline"].as_str().unwrap();
        let authority = json!({"grantEnd":end});
        assert_eq!(
            capacity(&state, &grant["id"], end),
            Err(("refused", "CON-040"))
        );
        assert_eq!(opening(&state, &grant, Some(&authority), now), None);
        assert_eq!(
            opening(&state, &grant, Some(&json!({"grantEnd":now})), now),
            Some(("refused", "ACC-061"))
        );
        assert_eq!(
            opening(&state, &grant, None, end),
            Some(("invalid", "ACC-061"))
        );
        observe(&mut state, end);
        observe(&mut state, now);
        assert_eq!(
            capacity(&state, &grant["id"], now),
            Err(("refused", "CON-040"))
        );
        for (pointer, value) in [
            ("/assignment/turns", json!(3)),
            ("/assignment/deadline", json!("2026-12-11T00:00:00Z")),
            ("/id", json!("replacement")),
            ("/consumer", json!("other")),
            ("/target", json!("other")),
            ("/assignment/name", json!("other")),
        ] {
            let mut changed = grant.clone();
            changed["revision"] = json!("three");
            *changed.pointer_mut(pointer).unwrap() = value;
            assert!(!register(&mut state, &changed, now), "{pointer}");
            assert!(validate(&state, &changed).is_err());
        }
        assert!(validate(&state, &grant).is_ok());
        state.assignment_usage.clear();
        assert!(validate(&state, &grant).is_err());
    }
}
