//! LGN-010: keep a login's report and its first end, independently of records.
use crate::{
    Context, Result, State, Transition, access, inventory, limits, login_resource, registration,
    requests, schemas, usage,
};
use chrono::{Duration, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// LGN-010's ends. The first end stands, even when another cause follows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum End {
    /// The keep time plus the report's validity has passed.
    ValidForEnded,
    /// Its one call was allowed.
    SingleUse,
    /// A later call kept a limits member for this login.
    NewerLimits,
    /// A control sent a value at the levers place succeeded. This creates no hold.
    LeversChanged,
}

/// The login's newest report, replaced only by a newer report. `keptAt` is its
/// end record's time, never `observedAt`; removing the record does not remove this.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Kept {
    report: Value,
    pub(crate) invocation: String,
    #[serde(rename = "keptAt")]
    pub(crate) kept_at: String,
    ended: Option<End>,
    // If a dispatch is proved unsent, an independent end still stands.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    after_single_use: Option<End>,
}

impl Kept {
    fn valid_until(&self) -> Option<String> {
        if self.report["singleUse"] == true {
            return None;
        }
        // OPS-007 already validated this bounded integer, including JSON's 3600.0.
        let seconds = self.report["validForSeconds"].as_f64()? as i64;
        let (kept, _) = limits::instant(&self.kept_at)?;
        let until = kept
            .checked_add_signed(Duration::seconds(seconds))?
            .with_timezone(&Utc);
        // Adding whole seconds preserves every fractional digit, including those
        // beyond Chrono's nanoseconds. Write the resulting absolute time in UTC.
        let fraction = self
            .kept_at
            .split_once('.')
            .and_then(|(_, suffix)| suffix.split(|ch: char| !ch.is_ascii_digit()).next())
            .unwrap_or_default();
        let fraction = if fraction.is_empty() {
            String::new()
        } else {
            format!(".{fraction}")
        };
        Some(format!("{}{fraction}Z", until.format("%Y-%m-%dT%H:%M:%S")))
    }

    fn end_at(&self, time: &str) -> Option<End> {
        self.ended.or_else(|| {
            self.valid_until()
                .as_deref()
                .and_then(limits::instant)
                .zip(limits::instant(time))
                .filter(|(until, now)| until <= now)
                .map(|_| End::ValidForEnded)
        })
    }
}

pub(crate) fn newest<'a>(state: &'a State, login: &str) -> Option<&'a Value> {
    state.guard_reports.get(login).map(|kept| &kept.report)
}

pub(crate) fn kept_by(state: &State, login: &str, invocation: &str) -> bool {
    state
        .guard_reports
        .get(login)
        .is_some_and(|kept| kept.invocation == invocation)
}

pub(crate) fn current<'a>(state: &'a State, login: &str, time: &str) -> Option<&'a Value> {
    state
        .guard_reports
        .get(login)
        .filter(|kept| kept.end_at(time).is_none())
        .map(|kept| &kept.report)
}

/// LGN-002: resolve a Resource Type's control from its publication, as a qualified
/// reference. Other targets, including Agent Types with only loginTypes, have none.
pub(crate) fn control(login: &Value, c: &Context) -> Result<Option<Value>> {
    if login["kind"] != "Resource" || login["type"].as_str().is_none() {
        return Ok(None);
    }
    let published = registration::publication_object(login, c)?;
    let (env, scope, ty) = schemas::operation(
        &published,
        login["type"].as_str().ok_or("login Type absent")?,
        &c.core_package,
    )?;
    let Some(control) = ty["spec"]["guard"]["control"].as_str() else {
        return Ok(None);
    };
    let mut scoped = published;
    scoped["contract_scope"] = json!(scope);
    let (control_env, control_scope, control_doc) =
        schemas::operation(&scoped, control, &c.core_package)?;
    let control = format!(
        "{}#{}",
        control_env.scopes[&control_scope].address,
        control_doc["metadata"]["name"]
            .as_str()
            .ok_or("control name absent")?
    );
    let type_name = format!(
        "{}#{}",
        env.scopes[&scope].address,
        ty["metadata"]["name"].as_str().ok_or("Type name absent")?
    );
    Ok(Some(
        json!({"type":type_name,"pointer":ty["spec"]["guard"]["levers"],"control":control}),
    ))
}

pub(crate) struct Report {
    report: Value,
    login: String,
}

impl Report {
    pub(crate) fn take(
        completion: &requests::Completion,
        invocation: &Value,
        c: &Context,
    ) -> Option<Self> {
        if invocation["operation"] != c.qualified("guard-hook.v1")
            || !invocation["conduit"].is_null()
            || invocation["discovery"] == "pending"
        {
            return None;
        }
        let target = &invocation["held_target"];
        if !login_type(target, c).is_some_and(|ty| ty["spec"].get("guard").is_some()) {
            return None;
        }
        let requests::Completion::Result { result } = completion else {
            return None;
        };
        Some(Self {
            report: result["structuredContent"].get("guard")?.clone(),
            login: target["id"].as_str()?.into(),
        })
    }

    pub(crate) fn record_end(self, t: &mut Transition, first_record: usize, invocation: &str) {
        let Some((ended, stored)) = usage::end_records(
            &mut t.records[first_record..],
            &mut t.state.records,
            invocation,
        ) else {
            return;
        };
        // OPS-007's output validation, not the implementation's claimed outcome,
        // decides whether this is a successful report.
        if ended["data"]["outcome"] != "succeeded" {
            return;
        }
        let Some(kept_at) = ended["time"].as_str() else {
            return;
        };
        t.state.guard_reports.insert(
            self.login.clone(),
            Kept {
                report: self.report.clone(),
                invocation: invocation.into(),
                kept_at: kept_at.into(),
                after_single_use: None,
                ended: t
                    .state
                    .guard_asks
                    .get(&self.login)
                    .filter(|ask| ask.invocation == invocation && ask.levers_changed)
                    .map(|_| End::LeversChanged),
            },
        );
        ended["data"]["guard"] = self.report;
        stored.clone_from(ended);
    }
}

fn login_type(object: &Value, c: &Context) -> Option<Value> {
    if object["kind"] != "Resource" || object.get("spec").is_some() {
        return None;
    }
    inventory::object_type(object, c)
        .ok()
        .filter(|ty| ty["spec"].get("signIn").is_some())
}

/// An early end never replaces the first end, including an elapsed validity.
pub(crate) fn end(
    reports: &mut BTreeMap<String, Kept>,
    login: &str,
    time: &str,
    cause: End,
    except_invocation: Option<&str>,
) {
    let Some(kept) = reports.get_mut(login) else {
        return;
    };
    if except_invocation == Some(kept.invocation.as_str()) {
        return;
    }
    if kept.ended == Some(End::SingleUse) && cause != End::SingleUse {
        kept.after_single_use.get_or_insert(cause);
    }
    kept.ended = kept.end_at(time).or(Some(cause));
}

pub(crate) fn undo_single_use(state: &mut State, single: &Value) {
    if let Some(kept) = single["login"]
        .as_str()
        .and_then(|id| state.guard_reports.get_mut(id))
        && single["report"] == kept.invocation
        && kept.ended == Some(End::SingleUse)
    {
        kept.ended = kept.after_single_use.take();
    }
}

pub(crate) fn control_succeeded(state: &mut State, invocation: &Value, time: &str, c: &Context) {
    if invocation["state"] != "succeeded" || invocation["reconciled_control"] == true {
        return;
    }
    let target = &invocation["held_target"];
    let Some(ty) = login_type(target, c) else {
        return;
    };
    let Some(place) = ty["spec"]["guard"]["levers"].as_str() else {
        return;
    };
    let Some(id) = target["id"].as_str() else {
        return;
    };
    // REV-007 stores nothing after retirement, even when an in-flight control succeeds.
    if access::object_by_id(state, &target["id"]).is_none_or(|o| o["state"] == "retired") {
        return;
    }
    let Some(changes) = invocation["contract"]["spec"]["changes"].as_object() else {
        return;
    };
    let supplied = invocation["control_inputs"].as_array();
    let changed = changes.iter().any(|(input, pointer)| {
        supplied.is_some_and(|inputs| inputs.iter().any(|name| name == input))
            && pointer.as_str().is_some_and(|pointer| {
                place.is_empty()
                    || pointer == place
                    || pointer
                        .strip_prefix(place)
                        .is_some_and(|tail| tail.starts_with('/'))
            })
    });
    if changed {
        if let Some(ask) = state.guard_asks.get_mut(id) {
            ask.levers_changed = true;
        }
        // This build stores no control settings. Its successful supplied value is
        // the boundary for ending this report; no hold or ask is produced here.
        end(&mut state.guard_reports, id, time, End::LeversChanged, None);
    }
}

pub(crate) fn status(
    state: &State,
    object: &Value,
    actor: &Value,
    time: &str,
    c: &Context,
) -> Option<Value> {
    if object.get("spec").is_some() {
        return None;
    }
    let login = match object["kind"].as_str()? {
        "Resource" => object,
        "Agent" => login_resource::resource(state, object)?,
        _ => return None,
    };
    let ty = login_type(login, c)?;
    if ty["spec"].get("guard").is_none() {
        return Some(json!({"checked":false}));
    }
    let visible =
        object["kind"] != "Agent" || access::may_inspect(state, actor, login, c).unwrap_or(false);
    let asking = if visible {
        state
            .guard_asks
            .get(login["id"].as_str()?)
            .map(|ask| json!(ask.invocation))
            .unwrap_or(Value::Null)
    } else {
        Value::Null
    };
    let no_report = crate::guard_ask::no_report(state, login["id"].as_str()?, time)
        .map(|period| period.status(visible))
        .unwrap_or(Value::Null);
    let Some(kept) = state.guard_reports.get(login["id"].as_str()?) else {
        return Some(
            json!({"checked":true,"report":null,"invocation":null,"keptAt":null,
            "validUntil":null,"state":"none","ended":null,"asking":asking,"noReport":no_report}),
        );
    };
    let ended = kept.end_at(time);
    let invocation = if visible {
        json!(kept.invocation)
    } else {
        Value::Null
    };
    // OBS-006: derive expiry without mutating the report or starting work.
    // The report remains whole for an Agent-only inspector, including its lever.
    Some(
        json!({"checked":true,"report":kept.report,"invocation":invocation,
        "keptAt":kept.kept_at,"validUntil":kept.valid_until(),
        "state":if ended.is_some() {"ended"} else {"current"},
        "ended":ended,"asking":asking,"noReport":no_report}),
    )
}

#[cfg(test)]
#[test]
fn assignment_correction_preserves_the_first_independent_end() {
    let mut state = State::default();
    let time = "2026-12-10T00:00:00Z";
    let kept = Kept {
        report: json!({"singleUse":true}),
        invocation: "report".into(),
        kept_at: time.into(),
        ended: None,
        after_single_use: None,
    };
    state.guard_reports.insert("login".into(), kept);
    let charge = json!({"login":"login","report":"report"});
    undo_single_use(&mut state, &charge);
    for cause in [End::SingleUse, End::NewerLimits, End::LeversChanged] {
        end(&mut state.guard_reports, "login", time, cause, None);
    }
    assert_eq!(state.guard_reports["login"].ended, Some(End::SingleUse));
    undo_single_use(&mut state, &charge);
    undo_single_use(&mut state, &charge);
    assert_eq!(state.guard_reports["login"].ended, Some(End::NewerLimits));
}
