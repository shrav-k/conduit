//! LGN-003 lapse signals and holds, LGN-004 checks, and LGN-005 sign-out conditions.
use crate::{
    Allocation, Context, Evidence, InputRequired, Result, State, Transition,
    access::{self, AccessRequest},
    decision,
    explain::{self, Rejection},
    inventory, pending, requests,
};
use chrono::{DateTime, SecondsFormat, TimeDelta};
use serde_json::{Value, json};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use url::Url;

pub(crate) enum ExpectedAccount<'a> {
    NoSignIn,
    NotString { pointer: String },
    Set { pointer: String, account: &'a str },
}

pub(crate) fn request_is_held(state: &State, target: &Value, contract: &Value) -> bool {
    target.get("spec").is_none()
        && match target["kind"].as_str() {
            Some("Resource") => true,
            Some("Agent") => contract["spec"]["startsModelWork"] == true,
            _ => false,
        }
        && target["id"]
            .as_str()
            .is_some_and(|id| state.sign_in_holds.contains_key(id))
}

fn undone_condition(object: &Value) -> Option<usize> {
    object["status"]["conditions"]
        .as_array()?
        .iter()
        .position(|condition| condition["type"] == "sign-in-undone")
}

pub(crate) fn request_is_held_for_sign_in_undone(state: &State, target: &Value) -> bool {
    access::object_by_id(state, target).is_some_and(|object| {
        matches!(object["kind"].as_str(), Some("Resource" | "Agent"))
            && object.get("spec").is_none()
            && undone_condition(object)
                .is_some_and(|i| object["status"]["conditions"][i]["status"] == "false")
    })
}

const SIGN_IN_UNDONE_HOLD: &str = "Requests to the object other than the parts of sign-in.v1, of a setup and of its retirement report unavailable under LGN-005 until an account check finds the expected account or none.";

pub(crate) fn set_sign_in_undone_false(
    object: &mut Value,
    outcome: &str,
    hook: &Value,
    time: &str,
    polling: bool,
) {
    let check = if polling {
        "sign-in.v1's account check, while polling,"
    } else {
        "setup's account check"
    };
    let condition = json!({
        "type":"sign-in-undone",
        "status":"false",
        "reason":if outcome == "failed" {"sign-out-failed"} else {"sign-out-unknown"},
        "message":format!(
            "The sign-out hook ended {outcome} after {check} found an account other than the expected one, so that account may still be signed in. {SIGN_IN_UNDONE_HOLD}"
        ),
        "lastTransitionTime":time,
        "source":format!("urn:uuid:{}", hook.as_str().unwrap())
    });
    write_undone_condition(object, undone_condition(object), condition, time);
}

pub(crate) fn clear_sign_in_undone(object: &mut Value, time: &str, within: &str) -> bool {
    let Some(i) = undone_condition(object) else {
        return false;
    };
    let old = &object["status"]["conditions"][i];
    if old["status"] != "false" {
        return false;
    }
    let condition = json!({
        "type":"sign-in-undone","status":"true","reason":"account-checked",
        "message":format!("An account check within {within} found the expected account or none."),
        "lastTransitionTime":time,"source":old["source"]
    });
    write_undone_condition(object, Some(i), condition, time);
    true
}

fn write_undone_condition(object: &mut Value, index: Option<usize>, mut new: Value, time: &str) {
    if let Some(i) = index {
        let old = &object["status"]["conditions"][i];
        if old["status"] == new["status"] {
            new["lastTransitionTime"] = old["lastTransitionTime"].clone();
        } else {
            let past = json!({"condition":old,"endedAt":time});
            if !object["past_conditions"].is_array() {
                object["past_conditions"] = json!([]);
            }
            object["past_conditions"].as_array_mut().unwrap().push(past);
        }
        object["status"]["conditions"][i] = new;
    } else {
        if !object["status"]["conditions"].is_array() {
            object["status"]["conditions"] = json!([]);
        }
        object["status"]["conditions"]
            .as_array_mut()
            .unwrap()
            .push(new);
    }
}

pub(crate) fn expected_account<'a>(
    object: &'a Value,
    context: &Context,
) -> Result<ExpectedAccount<'a>> {
    if !matches!(object["kind"].as_str(), Some("Resource" | "Agent"))
        || object.get("spec").is_some()
        || object.get("held").is_none()
    {
        return Ok(ExpectedAccount::NoSignIn);
    }
    let ty = inventory::object_type(object, context)?;
    let Some(pointer) = ty["spec"]["signIn"]["modelAccount"].as_str() else {
        return Ok(ExpectedAccount::NoSignIn);
    };
    let pointer = pointer.to_owned();
    Ok(
        match object["config"].pointer(&pointer).and_then(Value::as_str) {
            Some(account) => ExpectedAccount::Set { pointer, account },
            None => ExpectedAccount::NotString { pointer },
        },
    )
}

const ACCOUNT_NOT_STRING: &str = "The object's expected account is not a string, so sign-in.v1 cannot check it and signs nothing in.";
const RETIRED_DURING_CHECK: &str = "The object was retired while its account check was in progress, so sign-in.v1 signs nothing in and answers no sign-in action.";
const RETIRED_DURING_HOOK: &str = "The object was retired while its sign-in hook was in progress, so sign-in.v1 relays nothing and signs nothing in.";
const ACCOUNT_HOOK_NOT_RESOLVED: &str = "No implementation of model-account-hook.v1 is resolved for the object, so its account cannot be checked and sign-in.v1 signs nothing in.";

pub(crate) fn begin(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
) -> Result<()> {
    let reference = &t.state.invocations[i]["arguments"]["object"];
    let Some(object) = access::object(&t.state, reference).cloned() else {
        return end_sign_in(
            t,
            a,
            c,
            i,
            "failed",
            "LGN-004",
            "The request's object names no object, so sign-in.v1 has no account to check and signs nothing in.",
        );
    };
    if !matches!(expected_account(&object, c)?, ExpectedAccount::Set { .. }) {
        return end_sign_in(t, a, c, i, "failed", "LGN-004", ACCOUNT_NOT_STRING);
    }
    if object["state"] == "retired" {
        return end_sign_in(
            t,
            a,
            c,
            i,
            "failed",
            "PND-003",
            "The object is retired, so sign-in.v1 signs nothing in and dispatches no part.",
        );
    }
    let invocation = &mut t.state.invocations[i];
    invocation["object"] = object["id"].clone();
    invocation["sign_in"] = json!({"phase":"account-pending","parts":[]});
    if !requests::setup_sign_in_hook(
        t,
        a,
        c,
        i,
        &object,
        "model-account-hook.v1",
        &["LGN-004", "LGN-005", "LGN-001", "ACC-018", "IMP-002"],
        None,
    )? {
        return end_sign_in(t, a, c, i, "failed", "LGN-005", ACCOUNT_HOOK_NOT_RESOLVED);
    }
    Ok(())
}

#[derive(Debug, PartialEq)]
pub(crate) enum FirstCheck {
    Expected(String),
    NoAccount,
    Other,
    NotChecked,
}

pub(crate) fn first_check(outcome: &str, outputs: &Value, expected: &str) -> FirstCheck {
    if outcome != "succeeded" {
        return FirstCheck::NotChecked;
    }
    match outputs.get("modelAccount") {
        Some(Value::Null) => FirstCheck::NoAccount,
        Some(Value::String(found)) if found.eq_ignore_ascii_case(expected) => {
            FirstCheck::Expected(found.clone())
        }
        Some(Value::String(_)) => FirstCheck::Other,
        _ => FirstCheck::NotChecked,
    }
}

/// IFC-049: the person's answer to the one URL input request, under its key `url` in the
/// retry's inputResponses; None for anything else.
pub(crate) fn url_action(responses: &Value) -> Option<&'static str> {
    let responses = responses.as_object()?;
    if responses.len() != 1 {
        return None;
    }
    let action = responses.get("url")?.get("action")?.as_str()?;
    ["accept", "decline", "cancel"]
        .into_iter()
        .find(|a| *a == action)
}

/// LGN-005: while polling, no account, or the account that the check before
/// sign-in-hook.v1 found, compared ignoring ASCII case, counts as no account yet.
pub(crate) fn no_account_yet(found: &Value, first: &Value) -> bool {
    match (found.as_str(), first.as_str()) {
        (None, _) => found.is_null(),
        (Some(found), Some(first)) => found.eq_ignore_ascii_case(first),
        (Some(_), None) => false,
    }
}

/// LGN-004 and LGN-005: what a poll while sign-in.v1 waits after its URL action found.
#[derive(Debug, PartialEq)]
pub(crate) enum Poll {
    Expected(String),
    NoneYet,
    Other,
    NotKnown,
}

/// A poll that failed or ended unknown counts as no account yet (LGN-004); one that states
/// a reason, or whose account cannot be read, is not known.
pub(crate) fn poll_check(outcome: &str, outputs: &Value, expected: &str, first: &Value) -> Poll {
    if matches!(outcome, "failed" | "unknown") {
        return Poll::NoneYet;
    }
    if outcome != "succeeded" {
        return Poll::NotKnown;
    }
    match outputs.get("modelAccount") {
        Some(Value::String(found)) if found.eq_ignore_ascii_case(expected) => {
            Poll::Expected(found.clone())
        }
        Some(found) if no_account_yet(found, first) => Poll::NoneYet,
        Some(Value::String(_)) => Poll::Other,
        _ => Poll::NotKnown,
    }
}

pub(crate) fn part_answered(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    part: &Value,
    outcome: &str,
) -> Result<()> {
    let invocation = &mut t.state.invocations[i];
    let name = match invocation["sign_in"]["phase"].as_str() {
        Some("sign-in-pending") => return hook_ended(t, a, c, i, &part["id"], outcome),
        Some("poll-pending") if part["id"] == invocation["sign_in"]["poll"] => "poll",
        Some("undo-pending") if part["id"] == invocation["sign_in"]["undo"]["hook"] => {
            return undo_part_answered(t, a, c, i, &part["id"], outcome);
        }
        Some("account-pending") => "account",
        _ => return Ok(()),
    };
    invocation["sign_in"]["parts"]
        .as_array_mut()
        .unwrap()
        .push(json!({"name":name,"outcome":outcome,"invocation":part["id"]}));
    let object_index = t
        .state
        .objects
        .iter()
        .position(|o| o["id"] == invocation["object"]);
    if name == "poll" && wait_over(&invocation["sign_in_wait"]["expires"], &a.evidence.time) {
        let expected = object_index
            .map(|index| expected_account(&t.state.objects[index], c))
            .transpose()?;
        let account = match expected {
            Some(ExpectedAccount::Set { account, .. }) => Some(account.to_owned()),
            _ => None,
        };
        return poll_answered(t, a, c, i, part, outcome, account.as_deref());
    }
    let Some(object_index) = object_index else {
        return end_sign_in(t, a, c, i, "failed", "PND-003", RETIRED_DURING_CHECK);
    };
    let object = t.state.objects[object_index].clone();
    let ExpectedAccount::Set { pointer, account } = expected_account(&object, c)? else {
        return end_sign_in(t, a, c, i, "failed", "LGN-004", ACCOUNT_NOT_STRING);
    };
    let check = first_check(outcome, &part["retained"]["outputs"], account);
    if matches!(check, FirstCheck::Expected(_) | FirstCheck::NoAccount)
        && clear_sign_in_undone(
            &mut t.state.objects[object_index],
            &a.evidence.time,
            "sign-in.v1",
        )
    {
        t.decisions.push(decision(
            "clear-sign-in-undone",
            &["LGN-005", "LGN-004"],
            &[],
            json!({"object":object["id"]}),
            vec![],
        ));
    }
    if object["state"] == "retired" {
        return end_sign_in(t, a, c, i, "failed", "PND-003", RETIRED_DURING_CHECK);
    }
    if name == "poll" {
        return poll_answered(t, a, c, i, part, outcome, Some(account));
    }
    match check {
        FirstCheck::Expected(found) => return signed_in(t, a, c, i, &found),
        FirstCheck::NotChecked if !matches!(outcome, "failed" | "unknown") => {
            return end_sign_in(
                t,
                a,
                c,
                i,
                "failed",
                "LGN-005",
                &format!(
                    "The account check before sign-in-hook.v1 ended {outcome}, so the account is not known and sign-in.v1 completes nothing; send sign-in.v1 again."
                ),
            );
        }
        _ => {}
    }
    let retired_by = c.qualified("retire.v1");
    let retiring = t.state.invocations.iter().any(|v| {
        v["operation"] == retired_by && v["state"] == "in-progress" && v["object"] == object["id"]
    });
    if retiring {
        return end_sign_in(
            t,
            a,
            c,
            i,
            "failed",
            "PND-003",
            "A retirement of the object is in progress, so sign-in.v1 starts no login and signs nothing in.",
        );
    }
    if matches!(check, FirstCheck::Other) {
        let invocation = t.state.invocations[i].clone();
        if let Some(action) = pending::raise_sign_in(
            &mut t.state,
            &mut t.feed,
            &object,
            account,
            &pointer,
            pending::SignInRequest::SignIn {
                invocation: &invocation,
            },
            a,
        )? {
            t.state.invocations[i]["sign_in"]["raised"] = action["id"].clone();
            t.decisions.push(decision(
                "raise-sign-in-action",
                &["PND-001", "LGN-003", "LGN-004", "PND-012"],
                &["DL19"],
                json!({"action":action["id"],"object":object["id"]}),
                vec![],
            ));
        }
    }
    let login = t.state.invocations[i]["asked_login"]
        .as_str()
        .map(str::to_owned);
    t.state.invocations[i]["sign_in"]["first_account"] =
        json!(part["retained"]["outputs"]["modelAccount"].as_str());
    t.state.invocations[i]["sign_in"]["check"] = unexplained_check(outcome);
    if !requests::setup_sign_in_hook(
        t,
        a,
        c,
        i,
        &object,
        "sign-in-hook.v1",
        &["LGN-004", "IFC-006", "ACC-018", "IMP-002"],
        login.as_deref(),
    )? {
        return end_sign_in(
            t,
            a,
            c,
            i,
            "failed",
            "LGN-004",
            "No implementation of sign-in-hook.v1 is resolved for the object, so no login can be started and sign-in.v1 signs nothing in.",
        );
    }
    t.state.invocations[i]["sign_in"]["phase"] = json!("sign-in-pending");
    Ok(())
}

fn poll_answered(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    part: &Value,
    outcome: &str,
    account: Option<&str>,
) -> Result<()> {
    let invocation = &t.state.invocations[i];
    let check = account.map_or(Poll::NotKnown, |account| {
        poll_check(
            outcome,
            &part["retained"]["outputs"],
            account,
            &invocation["sign_in"]["first_account"],
        )
    });
    if wait_over(&invocation["sign_in_wait"]["expires"], &a.evidence.time) {
        let facts = json!({
            "invocation":invocation["id"],
            "attempt":invocation["sign_in_wait"]["attempt"],
            "ended":true
        });
        let cause: Cow<'_, str> = if check == Poll::Other {
            if let Some(object) = t.state.objects.iter_mut().find(|candidate| {
                candidate["id"] == invocation["object"] && candidate["state"] != "retired"
            }) {
                let check = part["id"].as_str().ok_or("account check has no ID")?;
                let time = &a.evidence.time;
                let condition = json!({
                    "type":"sign-in-undone",
                    "status":"false",
                    "reason":"check-after-wait",
                    "message":format!(
                        "An account check of sign-in.v1 reported another account after the sign-in's wait had ended, so no sign-out ran. {SIGN_IN_UNDONE_HOLD}"
                    ),
                    "lastTransitionTime":time,
                    "source":format!("urn:uuid:{check}")
                });
                write_undone_condition(object, undone_condition(object), condition, time);
            }
            WAIT_ENDED.into()
        } else if matches!(check, Poll::Expected(_)) {
            LATE_EXPECTED.into()
        } else if outcome == "succeeded" {
            LATE_WITHOUT_EXPECTED.into()
        } else {
            format!("{LATE_WITHOUT_EXPECTED} The account check itself ended {outcome}.").into()
        };
        end_sign_in(t, a, c, i, "unknown", "LGN-004", &cause)?;
        t.decisions.push(decision(
            "sign-in-wait-ended",
            &["LGN-004", "IFC-049", "LGN-005"],
            &["DL18"],
            facts,
            vec![],
        ));
        return Ok(());
    }
    match check {
        Poll::Expected(found) => signed_in(t, a, c, i, &found),
        Poll::NoneYet => {
            let id = invocation["id"]
                .as_str()
                .ok_or("sign-in has no ID")?
                .to_owned();
            t.state.invocations[i]["sign_in"]["check"] = unexplained_check(outcome);
            t.decisions.push(decision(
                "ask-sign-in-again",
                &["IFC-049", "LGN-004", "LGN-005"],
                &["DL18"],
                json!({"invocation":id,"hook":part["id"]}),
                vec![],
            ));
            relay_output(t, &id, &a.evidence.time, c)
        }
        Poll::Other => {
            let account = part["retained"]["outputs"]["modelAccount"].clone();
            let object = access::object_by_id(&t.state, &invocation["object"])
                .ok_or("sign-in object missing")?
                .clone();
            if !requests::setup_sign_in_hook(
                t,
                a,
                c,
                i,
                &object,
                "sign-out-hook.v1",
                &["LGN-005", "ACC-018", "IMP-002"],
                None,
            )? {
                return end_sign_in(
                    t,
                    a,
                    c,
                    i,
                    "failed",
                    "LGN-005",
                    "While sign-in.v1 polled, the account check found an account that is neither the expected one nor the one its first check found, and no implementation of sign-out-hook.v1 is resolved for the object, so that account was not signed out and sign-in.v1 signs nothing in.",
                );
            }
            let sign_in = &mut t.state.invocations[i]["sign_in"];
            sign_in["undo"] = json!({"account":account,"hook":t.reply["hook"]});
            sign_in["phase"] = json!("undo-pending");
            Ok(())
        }
        Poll::NotKnown => end_sign_in(
            t,
            a,
            c,
            i,
            "failed",
            "LGN-005",
            &format!(
                "The account check while polling after the person's sign-in reported {outcome}, so the account is not known and sign-in.v1 completes nothing; send sign-in.v1 again."
            ),
        ),
    }
}

/// LGN-005: an account check that ended failed or unknown, explained at relay or an earlier end.
fn unexplained_check(outcome: &str) -> Value {
    match outcome {
        "failed" | "unknown" => json!(outcome),
        _ => Value::Null,
    }
}

fn undo_part_answered(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    hook: &Value,
    outcome: &str,
) -> Result<()> {
    let invocation = &mut t.state.invocations[i];
    invocation["sign_in"]["parts"]
        .as_array_mut()
        .unwrap()
        .push(json!({"name":"sign-out","outcome":outcome,"invocation":hook}));
    let object_id = invocation["object"].clone();
    let invocation_id = invocation["id"].clone();
    let Some(object) = access::object_by_id(&t.state, &object_id) else {
        return end_sign_in(
            t,
            a,
            c,
            i,
            "failed",
            "PND-003",
            "The object was retired while its sign-out part was in progress, so sign-in.v1 signs nothing in and answers no sign-in action.",
        );
    };
    let account = &t.state.invocations[i]["sign_in"]["undo"]["account"];
    let expected = match expected_account(object, c)? {
        ExpectedAccount::Set { account, .. } => Some(account),
        _ => None,
    };
    let account = serde_json::to_string(account).map_err(|error| error.to_string())?;
    let expected = serde_json::to_string(&expected).map_err(|error| error.to_string())?;
    undo_ended(
        t,
        &object_id,
        &invocation_id,
        hook,
        outcome,
        &a.evidence.time,
    )?;
    t.decisions.push(decision(
        "end-sign-in-other-account",
        &["LGN-005", "LGN-003"],
        &[],
        json!({"invocation":invocation_id,"hook":hook,"outcome":outcome}),
        vec![],
    ));
    t.state.invocations[i]["sign_in"]
        .as_object_mut()
        .unwrap()
        .remove("undo");
    let cause = if outcome == "succeeded" {
        format!(
            "While sign-in.v1 polled, the account check found the account {account}, which is neither the expected account {expected} nor the account its first check found, so a sign-out-hook.v1 part signed it out; any unanswered sign-in action of the object stays pending. Send sign-in.v1 again and sign in to {expected}."
        )
    } else {
        format!(
            "While sign-in.v1 polled, the account check found the account {account}, which is neither the expected account {expected} nor the account its first check found, and the sign-out-hook.v1 part that was to sign it out ended {outcome}, so that account may still be signed in: sign-in-undone is false, and requests to the object other than the parts of sign-in.v1, of a setup and of its retirement report unavailable until an account check finds the expected account or none."
        )
    };
    end_sign_in(t, a, c, i, "failed", "LGN-005", &cause)
}

pub(crate) fn undo_ended(
    t: &mut Transition,
    object_id: &Value,
    invocation: &Value,
    hook: &Value,
    outcome: &str,
    time: &str,
) -> Result<()> {
    if !t
        .state
        .objects
        .iter()
        .any(|object| object["id"] == *object_id)
    {
        return Ok(());
    }
    if outcome != "succeeded" {
        crate::lifecycle::report_sign_in_undone(t, object_id, outcome, hook, time, true)?;
    }
    let result = match outcome {
        "succeeded" => "signed-out",
        "failed" => "sign-out-failed",
        _ => "sign-out-unknown",
    };
    let object_id = object_id.as_str().ok_or("sign-in object has no ID")?;
    if let Some(action) =
        pending::keep_sign_in_attempt(&mut t.state, object_id, invocation, result, time)
    {
        t.decisions.push(decision(
            "keep-sign-in-attempt",
            &["LGN-003", "LGN-005"],
            &[],
            json!({"action":action,"invocation":invocation}),
            vec![],
        ));
    }
    Ok(())
}

pub(crate) fn waiting_for_retry(v: &Value, attempt: u64) -> bool {
    v["sign_in"]["phase"] == "retry-pending" && v["sign_in_wait"]["attempt"] == attempt
}

pub(crate) fn retried(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    responses: &Value,
) -> Result<()> {
    let invocation = &t.state.invocations[i];
    match url_action(responses) {
        Some("accept") => {
            let Some(object) = access::object_by_id(&t.state, &invocation["object"])
                .filter(|o| o["state"] != "retired")
                .cloned()
            else {
                return end_sign_in(
                    t,
                    a,
                    c,
                    i,
                    "failed",
                    "PND-003",
                    "The object was retired while sign-in.v1 waited for the person, so it polls nothing and signs nothing in.",
                );
            };
            if !requests::setup_sign_in_hook(
                t,
                a,
                c,
                i,
                &object,
                "model-account-hook.v1",
                &["LGN-004", "LGN-005", "IFC-049", "ACC-018", "IMP-002"],
                None,
            )? {
                return end_sign_in(t, a, c, i, "failed", "LGN-005", ACCOUNT_HOOK_NOT_RESOLVED);
            }
            let invocation = &mut t.state.invocations[i];
            let hook = &t.reply["hook"];
            invocation["sign_in"]["phase"] = json!("poll-pending");
            invocation["sign_in"]["poll"] = hook.clone();
            t.decisions.push(decision(
                "poll-sign-in-account",
                &["IFC-049", "LGN-004", "LGN-005"],
                &[],
                json!({"invocation":invocation["id"],"hook":hook}),
                vec![],
            ));
            Ok(())
        }
        Some(action @ ("decline" | "cancel")) => {
            t.decisions.push(decision(
                "end-sign-in-declined",
                &["LGN-004", "PND-013", "IFC-049"],
                &[],
                json!({"invocation":invocation["id"],"action":action}),
                vec![],
            ));
            let did = if action == "decline" {
                "declined"
            } else {
                "cancelled"
            };
            end_sign_in(
                t,
                a,
                c,
                i,
                "failed",
                "LGN-004",
                &format!(
                    "The person {did} the URL action on a retry, so no part was dispatched and nothing the retry carried was passed on."
                ),
            )
        }
        _ => {
            t.decisions.push(decision(
                "end-sign-in-malformed-response",
                &["IFC-049"],
                &[],
                json!({"invocation":invocation["id"]}),
                vec![],
            ));
            end_sign_in(
                t,
                a,
                c,
                i,
                "failed",
                "IFC-049",
                "The retry's inputResponses held no response under url whose action is accept, decline or cancel, and its requestState was used, so no part was dispatched and nothing the retry carried was passed on.",
            )
        }
    }
}

pub(crate) fn is_part(state: &State, part: &Value, c: &Context) -> bool {
    part.get("setup_parent").is_some_and(|parent| {
        let operation = c.qualified("sign-in.v1");
        state
            .invocations
            .iter()
            .any(|v| v["id"] == *parent && v["operation"] == operation)
    })
}

pub(crate) fn hook_url_action(
    result: &Value,
) -> std::result::Result<(String, Option<String>), (&'static str, &'static str)> {
    if result["resultType"] != "input_required" {
        return Err(("asks for input", "resultType"));
    }
    let (key, request) = result["inputRequests"]
        .as_object()
        .filter(|requests| requests.len() == 1)
        .and_then(|requests| requests.iter().next())
        .ok_or(("exactly one input request", "inputRequests"))?;
    if request["method"] != "elicitation/create" {
        return Err(("an elicitation", "method"));
    }
    let params = &request["params"];
    if params["mode"] != "url" {
        return Err(("URL mode", "params.mode"));
    }
    if !params["message"].is_string() {
        return Err(("a message", "params.message"));
    }
    if !params["url"].is_string() {
        return Err(("a URL", "params.url"));
    }
    Ok((
        key.clone(),
        result["requestState"].as_str().map(str::to_owned),
    ))
}

pub(crate) fn hook_answer_cause(check: &str, field: &str) -> String {
    format!(
        "The sign-in hook's answer is not one URL elicitation, so nothing was relayed and the object is not signed in: it fails the check \"{check}\" at the field {field}."
    )
}

pub(crate) fn url_match(
    url: &str,
    logins: &[Value],
    asked: Option<&str>,
) -> std::result::Result<String, (&'static str, &'static str, Option<String>)> {
    let url = Url::parse(url).map_err(|_| ("parses as a URL", "params.url", None))?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err(("no user information", "userinfo", None));
    }
    if url.fragment().is_some() {
        return Err(("no fragment", "fragment", None));
    }
    let mut query = BTreeMap::new();
    for (name, value) in url.query_pairs() {
        if query.insert(name, value).is_some() {
            return Err(("no repeated parameter", "query", None));
        }
    }
    let same_endpoint: Vec<_> = logins
        .iter()
        .filter(|login| {
            login["authorization"]
                .as_str()
                .and_then(|authorization| Url::parse(authorization).ok())
                .is_some_and(|authorization| {
                    authorization.origin() == url.origin() && authorization.path() == url.path()
                })
        })
        .collect();
    if same_endpoint.is_empty() {
        return Err(("a stated login", "origin and path", None));
    }
    if let Some(name) = asked
        && !same_endpoint
            .iter()
            .any(|login| login["name"].as_str() == Some(name))
    {
        return Err(("the asked-for login", "origin and path", Some(name.into())));
    }

    let parameter = |name| query.get(name).map(|value| value.as_ref());
    let mut matched = None;
    let mut latest_failure = None;
    let exactly_one = ("exactly one login", "params.url", None);
    for login in same_endpoint {
        let (Some(name), Some(kind @ ("device" | "redirect" | "page" | "service"))) =
            (login["name"].as_str(), login["return"].as_str())
        else {
            continue;
        };
        if asked.is_some_and(|asked| asked != name) {
            continue;
        }
        match check_login_url(login, kind, url.query().is_some(), parameter) {
            Ok(()) => {
                if matched.replace(name).is_some() {
                    return Err(exactly_one);
                }
            }
            Err((row, check, field)) => {
                // Keep the first login in the Type's order when rows tie.
                if latest_failure.is_none_or(|(previous, _, _, _)| row > previous) {
                    latest_failure = Some((row, check, field, name));
                }
            }
        }
    }
    if let Some(name) = matched {
        return Ok(name.into());
    }
    Err(match latest_failure {
        Some((_, check, field, name)) => (check, field, Some(name.into())),
        None => exactly_one,
    })
}

fn check_login_url<'a>(
    login: &Value,
    kind: &str,
    has_query: bool,
    parameter: impl Fn(&'static str) -> Option<&'a str>,
) -> std::result::Result<(), (u8, &'static str, &'static str)> {
    if kind == "device" {
        return if has_query {
            Err((7, "no query", "query"))
        } else {
            Ok(())
        };
    }
    if !parameter("client_id").is_some_and(|client| Some(client) == login["clientId"].as_str()) {
        return Err((8, "the client ID", "client_id"));
    }
    if parameter("response_type") != Some("code") {
        return Err((9, "response type code", "response_type"));
    }
    let redirect_matches = parameter("redirect_uri").is_some_and(|uri| match kind {
        "redirect" => redirect_uri_matches(uri, &login["redirect"]),
        _ => login["page"].as_str() == Some(uri),
    });
    if !redirect_matches {
        return Err((10, "the redirect URI", "redirect_uri"));
    }
    if kind == "service" {
        return Ok(());
    }
    if parameter("code_challenge_method") != Some("S256") {
        return Err((11, "S256", "code_challenge_method"));
    }
    if !parameter("code_challenge").is_some_and(|challenge| {
        challenge.len() == 43
            && challenge
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    }) {
        return Err((12, "a code challenge", "code_challenge"));
    }
    if !parameter("state").is_some_and(|state| {
        state.len() >= 22
            && state
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~'))
    }) {
        return Err((13, "a state", "state"));
    }
    Ok(())
}

fn redirect_uri_matches(uri: &str, redirect: &Value) -> bool {
    let (Some(host), Some(path)) = (redirect["host"].as_str(), redirect["path"].as_str()) else {
        return false;
    };
    let Some(port) = uri
        .strip_prefix("http://")
        .and_then(|rest| rest.strip_prefix(host))
        .and_then(|rest| rest.strip_prefix(':'))
        .and_then(|rest| rest.strip_suffix(path))
    else {
        return false;
    };
    if port.starts_with('0') || !port.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    let Ok(port) = port.parse::<u16>() else {
        return false;
    };
    let ports = &redirect["ports"];
    if ports == "any" {
        return port >= 1024;
    }
    // Every u16 fits exactly in f64, including a whole-valued JSON decimal.
    ports.as_array().is_some_and(|ports| {
        ports
            .iter()
            .any(|stated| stated.as_f64() == Some(f64::from(port)))
    })
}

pub(crate) fn url_match_cause(check: &str, field: &str, login: Option<&str>) -> String {
    match login {
        Some(name) => format!(
            "The sign-in hook's URL does not match the login \"{name}\" of the object's Type, so nothing was relayed and the object is not signed in: it fails the check \"{check}\" at the field {field}."
        ),
        None => format!(
            "The sign-in hook's URL does not match exactly one login of the object's Type, so nothing was relayed and the object is not signed in: it fails the check \"{check}\" at the field {field}."
        ),
    }
}

pub(crate) fn keep_hook_input(part: &mut Value, key: &str, state: Option<&str>) {
    let mut input = json!({"key":key});
    if let Some(state) = state {
        input["request_state"] = json!(state);
    }
    part["hook_input"] = input;
}

pub(crate) fn accepts_return(login: &Value, plain: bool) -> bool {
    matches!(login["return"].as_str(), Some("redirect" | "page"))
        && login["carried"] == true
        && !plain
}

pub(crate) fn wait_end(time: &str) -> Option<String> {
    Some(
        DateTime::parse_from_rfc3339(time)
            .ok()?
            .checked_add_signed(TimeDelta::minutes(10))?
            .to_utc()
            .to_rfc3339_opts(SecondsFormat::AutoSi, true),
    )
}

pub(crate) fn relay_request(message: &str, url: &str) -> Value {
    json!({"method":"elicitation/create","params":{"mode":"url","message":message,"url":url}})
}

pub(crate) fn login_meta(login: &Value, machine: &Value, accepts: bool) -> Value {
    json!({"name":login["name"],"return":login["return"],"machine":machine,"acceptsReturn":accepts})
}

pub(crate) struct RelayFacts<'a> {
    pub kind: &'a str,
    pub name: &'a str,
    pub type_name: &'a str,
    pub package: &'a str,
    pub machine: &'a str,
    pub host: &'a str,
    pub account: &'a str,
    pub login: &'a Value,
    pub accepts: bool,
    pub check: Option<&'a str>,
}

pub(crate) fn relay_message(f: &RelayFacts<'_>) -> String {
    let RelayFacts {
        kind,
        name,
        type_name,
        package,
        machine,
        host,
        account,
        login,
        accepts,
        check,
    } = f;
    let ending = match login["return"].as_str() {
        Some("device") => format!(
            "The code to enter at {host} is shown in the controller's panel, never here; nothing comes back through this Interface."
        ),
        Some("service") => {
            let page = login["page"].as_str().unwrap_or_default();
            format!(
                "The service's own page {page} receives the login's return, so nothing comes back through this Interface."
            )
        }
        Some("redirect") if *accepts => {
            let rhost = login["redirect"]["host"].as_str().unwrap_or_default();
            let rpath = login["redirect"]["path"].as_str().unwrap_or_default();
            format!(
                "After you sign in, the browser is sent to an address on {rhost} with the path {rpath}. Where the browser runs on Machine {machine}, the login completes there; elsewhere, that address is what you bring back, and your Interface carries it or asks you to paste it."
            )
        }
        Some("page") if *accepts => {
            let page = login["page"].as_str().unwrap_or_default();
            format!(
                "After you sign in, the page {page} shows a code: that code is what you bring back, and you paste it into your Interface."
            )
        }
        _ => format!(
            "Nothing comes back through this Interface: complete the login on Machine {machine}, at it or over a connection Conduit manages."
        ),
    };
    let check = check
        .map(|check| format!("The last account check ended {check}, so whether the account is signed in is not known; it counts as no account yet (LGN-005). "))
        .unwrap_or_default();
    format!(
        "Sign in the {kind} {name} (Type {type_name}, package {package}) on Machine {machine} at {host}, as the account {account}. {check}{ending}"
    )
}

pub(crate) fn keep_sign_in_wait(v: &mut Value, login: &str, url: &str, plain: bool) {
    v["sign_in_wait"] = json!({"login":login,"url":url,"plain":plain});
}

pub(crate) fn relay_output(
    t: &mut Transition,
    sign_in: &str,
    time: &str,
    c: &Context,
) -> Result<()> {
    let i = t
        .state
        .invocations
        .iter()
        .position(|v| v["id"] == sign_in)
        .ok_or("sign-in invocation missing")?;
    let v = &t.state.invocations[i];
    let object = access::object(&t.state, &v["object"]).ok_or("sign-in object missing")?;
    let w = &v["sign_in_wait"];
    let login_name = w["login"].as_str().ok_or("sign-in wait missing")?;
    let url = w["url"].as_str().ok_or("sign-in wait missing")?;
    let plain = w["plain"].as_bool().ok_or("sign-in wait missing")?;
    let ExpectedAccount::Set { account, .. } = expected_account(object, c)? else {
        return Err("LGN-004: sign-in expected account missing".into());
    };
    let (ty, package) = inventory::object_type_and_package(object, c)?;
    let login = ty["spec"]["signIn"]["logins"]
        .as_array()
        .and_then(|logins| logins.iter().find(|login| login["name"] == login_name))
        .ok_or("sign-in login missing")?;
    let machine = inventory::object(
        access::object(&t.state, &object["machine"]).ok_or("sign-in Machine missing")?,
    );
    let parsed = Url::parse(url).map_err(|_| "sign-in URL did not parse")?;
    let host = parsed.host_str().ok_or("sign-in URL host missing")?;
    let accepts = accepts_return(login, plain);
    let expires = w["expires"]
        .as_str()
        .map(str::to_owned)
        .or_else(|| wait_end(time))
        .ok_or("sign-in expiry could not be determined")?;
    let attempt = v["attempt"].as_u64().ok_or("sign-in attempt missing")?;
    let meta = login_meta(login, &machine, accepts);
    let check = v["sign_in"]["check"].as_str().map(str::to_owned);
    let message = relay_message(&RelayFacts {
        kind: object["kind"]
            .as_str()
            .ok_or("sign-in object kind missing")?,
        name: object["name"]
            .as_str()
            .ok_or("sign-in object name missing")?,
        type_name: ty["metadata"]["name"]
            .as_str()
            .ok_or("sign-in Type name missing")?,
        package: &package,
        machine: machine["name"].as_str().ok_or("sign-in Machine missing")?,
        host,
        account,
        login,
        accepts,
        check: check.as_deref(),
    });
    let output = InputRequired {
        invocation: sign_in.to_owned(),
        attempt,
        request: relay_request(&message, url),
        meta: json!({format!("{}signInLogin", c.meta_prefix):meta}),
        expires: expires.clone(),
    };
    let mut facts =
        json!({"invocation":sign_in,"attempt":attempt,"login":login_name,"expires":expires});
    if let Some(check) = check {
        facts["check"] = json!(check);
    }
    let v = &mut t.state.invocations[i];
    v["sign_in_wait"]["attempt"] = json!(attempt);
    v["sign_in_wait"]["expires"] = json!(expires);
    v["sign_in_wait"]["meta"] = meta;
    v["sign_in"]["phase"] = json!("retry-pending");
    t.input_required.push(output);
    t.decisions.push(decision(
        "relay-sign-in-url",
        &["IFC-049", "IFC-010", "LGN-004"],
        &["DL18"],
        facts,
        vec![],
    ));
    t.reply = json!({"pending":true,"invocation":sign_in});
    Ok(())
}

pub(crate) fn hook_input(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    result: &Value,
) -> Result<()> {
    let part = &t.state.invocations[i];
    let parent = &part["setup_parent"];
    let hook = part["id"].clone();
    let p = t
        .state
        .invocations
        .iter()
        .position(|v| v["id"] == *parent)
        .ok_or("missing sign-in parent")?;
    let invocation = t.state.invocations[p]["id"].clone();
    let parent = &t.state.invocations[p];
    let drop_cause = if parent["state"] != "in-progress" {
        Some(
            "The sign-in hook asked for input after its sign-in.v1 had ended, so nothing was relayed and no sign-in action was raised.",
        )
    } else if parent["sign_in"]["phase"] != "sign-in-pending" {
        Some(
            "The sign-in hook asked for input again after its URL request was relayed, so nothing was relayed again and sign-in.v1 goes on waiting.",
        )
    } else {
        None
    };
    if let Some(cause) = drop_cause {
        finish_part_input(t, a, c, i, cause)?;
        t.decisions.push(decision(
            "drop-sign-in-hook-answer",
            &["IFC-010", "OPS-027"],
            &[],
            json!({"invocation":invocation,"hook":hook}),
            vec![],
        ));
        return Ok(());
    }

    let action = hook_url_action(result);
    let matched = match (active_hook_subject(t, p), action) {
        (Some(object), Ok((key, state))) => {
            let url = result["inputRequests"][&key]["params"]["url"]
                .as_str()
                .unwrap();
            let logins = stated_logins(object, c)?;
            let asked = t.state.invocations[p]["asked_login"].as_str();
            Some(
                url_match(url, &logins, asked)
                    .map(|login| (login, key, state, url))
                    .map_err(|(check, field, login)| HookAnswerFault::Url(check, field, login)),
            )
        }
        (Some(_), Err((check, field))) => Some(Err(HookAnswerFault::Form(check, field))),
        (None, _) => None,
    };
    let fault = match matched {
        Some(Ok((login, key, state, url))) => {
            let plain = t.state.invocations[i]["plain"] == true;
            keep_hook_input(&mut t.state.invocations[i], &key, state.as_deref());
            keep_sign_in_wait(&mut t.state.invocations[p], &login, url, plain);
            return relay_output(
                t,
                invocation.as_str().ok_or("sign-in has no ID")?,
                &a.evidence.time,
                c,
            );
        }
        Some(Err(fault)) => Some(fault),
        None => None,
    };
    finish_part_input(
        t,
        a,
        c,
        i,
        "The hook asked for input that sign-in.v1 did not relay, so whether the login it began is still waiting is not known.",
    )?;
    record_hook_part(t, p, &hook, "unknown");
    match fault {
        Some(fault) => refuse_hook_answer(t, a, c, p, &hook, fault),
        None => end_sign_in(t, a, c, p, "failed", "PND-003", RETIRED_DURING_HOOK),
    }
}

pub(crate) fn finish_part_input(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    cause: &str,
) -> Result<()> {
    let diagnostic =
        explain::outcome_diagnostic(&t.state.invocations[i], "unknown", "IFC-010", cause)?;
    requests::finish(
        t,
        a,
        c,
        i,
        "unknown",
        json!({}),
        json!([]),
        Some(vec![diagnostic]),
    )
}

fn active_hook_subject(t: &Transition, i: usize) -> Option<&Value> {
    t.state
        .objects
        .iter()
        .find(|o| o["id"] == t.state.invocations[i]["object"])
        .filter(|o| o["state"] != "retired")
}

fn record_hook_part(t: &mut Transition, i: usize, hook: &Value, outcome: &str) {
    t.state.invocations[i]["sign_in"]["parts"]
        .as_array_mut()
        .unwrap()
        .push(json!({"name":"sign-in","outcome":outcome,"invocation":hook}));
}

enum HookAnswerFault {
    Form(&'static str, &'static str),
    Url(&'static str, &'static str, Option<String>),
}

fn refuse_hook_answer(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    hook: &Value,
    fault: HookAnswerFault,
) -> Result<()> {
    let (check, field, login, cause) = match fault {
        HookAnswerFault::Form(check, field) => {
            (check, field, None, hook_answer_cause(check, field))
        }
        HookAnswerFault::Url(check, field, login) => {
            let cause = url_match_cause(check, field, login.as_deref());
            (check, field, login, cause)
        }
    };
    let mut facts = json!({
        "invocation":t.state.invocations[i]["id"],"hook":hook,"check":check,"field":field
    });
    if let Some(login) = login {
        facts["login"] = json!(login);
    }
    t.decisions.push(decision(
        "refuse-sign-in-hook-answer",
        &["IFC-049", "IFC-010"],
        &[],
        facts,
        vec![],
    ));
    end_sign_in(t, a, c, i, "failed", "IFC-049", &cause)
}

fn hook_ended(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    hook: &Value,
    outcome: &str,
) -> Result<()> {
    record_hook_part(t, i, hook, outcome);
    if active_hook_subject(t, i).is_none() {
        return end_sign_in(t, a, c, i, "failed", "PND-003", RETIRED_DURING_HOOK);
    }
    if outcome == "succeeded" {
        return refuse_hook_answer(
            t,
            a,
            c,
            i,
            hook,
            HookAnswerFault::Form("asks for input", "resultType"),
        );
    }
    let (outcome, cause) = match outcome {
        "failed" => ("failed", "The sign-in hook ended failed, so no login was started and sign-in.v1 signs nothing in.".into()),
        "unknown" => ("unknown", "The sign-in hook ended unknown, so whether it began a login is not known, and sign-in.v1 signs nothing in.".into()),
        reason => ("failed", format!("The sign-in hook reported {reason}, so no login was started and sign-in.v1 signs nothing in.")),
    };
    end_sign_in(t, a, c, i, outcome, "LGN-004", &cause)
}

pub(crate) fn answer_and_lift(
    state: &mut State,
    batch: &mut crate::feed::Batch,
    object: &str,
    invocation: &Value,
    time: &str,
) -> (Option<Value>, bool) {
    let action = pending::unanswered_sign_in(state, &json!({"id":object}), time).cloned();
    let answered = action.map(|action| {
        pending::store_answer(
            state,
            batch,
            action,
            pending::invocation_answer("signed-in", invocation, time),
        )
    });
    let lifted = state.sign_in_holds.remove(object).is_some();
    (answered, lifted)
}

pub(crate) fn end_hook_wait(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    why: &str,
) -> Result<()> {
    let parent = t.state.invocations[i]["id"].clone();
    let operation = c.qualified("sign-in-hook.v1");
    let cause =
        format!("The sign-in.v1 invocation it serves ended {why}, so its retry is never sent.");
    for p in 0..t.state.invocations.len() {
        let part = &t.state.invocations[p];
        if part["setup_parent"] == parent
            && part["operation"] == operation
            && part["state"] == "in-progress"
            && part.get("hook_input").is_some()
        {
            let hook = part["id"].clone();
            let diagnostic = explain::outcome_diagnostic(part, "unknown", "LGN-004", &cause)?;
            requests::finish(
                t,
                a,
                c,
                p,
                "unknown",
                json!({}),
                json!([]),
                Some(vec![diagnostic]),
            )?;
            record_hook_part(t, i, &hook, "unknown");
        }
    }
    Ok(())
}

pub(crate) fn cancel_parts(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
) -> Result<()> {
    end_hook_wait(t, a, c, i, "by cancellation under OPS-027")?;
    let parent = t.state.invocations[i]["id"].clone();
    let name = match t.state.invocations[i]["sign_in"]["phase"].as_str() {
        Some("account-pending") => "account",
        Some("poll-pending") => "poll",
        Some("undo-pending") => "sign-out",
        _ => "sign-in",
    };
    for p in 0..t.state.invocations.len() {
        let part = &t.state.invocations[p];
        if part["setup_parent"] == parent && part["state"] == "in-progress" {
            let id = part["id"].clone();
            t.external_intents
                .push(json!({"kind":"cancel","invocation":part["id"],"attempt":part["attempt"]}));
            let cause = explain::outcome_cause(part, "unknown", "OPS-027")?;
            requests::finish(
                t,
                a,
                c,
                p,
                "unknown",
                json!({}),
                json!([]),
                Some(vec![cause]),
            )?;
            t.state.invocations[i]["sign_in"]["parts"]
                .as_array_mut()
                .unwrap()
                .push(json!({"name":name,"outcome":"unknown","invocation":id}));
        }
    }
    Ok(())
}

pub(crate) fn signed_in(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    found: &str,
) -> Result<()> {
    end_hook_wait(t, a, c, i, "succeeded")?;
    let invocation = t.state.invocations[i].clone();
    let object = invocation["object"]
        .as_str()
        .ok_or("sign-in subject has no ID")?;
    let (action, lifted) = answer_and_lift(
        &mut t.state,
        &mut t.feed,
        object,
        &invocation,
        &a.evidence.time,
    );
    requests::finish(
        t,
        a,
        c,
        i,
        "succeeded",
        json!({"modelAccount":found}),
        json!([]),
        None,
    )?;
    t.state.invocations[i]["sign_in"]["phase"] = json!("ended");
    if let Some(action) = action {
        link_action(t, &invocation["id"], &action["id"])?;
        pending::record_answer(t, a, c, &action)?;
        t.decisions.push(decision(
            "answer-sign-in-signed-in",
            &["PND-003", "LGN-004", "LGN-005", "PND-012"],
            &["DL19"],
            json!({"action":action["id"]}),
            vec![],
        ));
    }
    if lifted {
        t.decisions.push(decision(
            "lift-sign-in-hold",
            &["LGN-003", "LGN-004"],
            &[],
            json!({"object":object}),
            vec![],
        ));
    }
    Ok(())
}

fn end_sign_in(
    t: &mut Transition,
    a: &mut Allocation<'_>,
    c: &Context,
    i: usize,
    outcome: &str,
    rule: &str,
    cause: &str,
) -> Result<()> {
    end_hook_wait(t, a, c, i, &format!("{outcome} under {rule}"))?;
    let invocation = &t.state.invocations[i];
    let explanation = invocation["sign_in"]["check"]
        .as_str()
        .filter(|_| invocation.get("sign_in_wait").is_none())
        .map(|check| {
            format!(
                "{cause} The account check before sign-in-hook.v1 ended {check}, so whether the account is signed in is not known (LGN-005)."
            )
        });
    let diagnostic = explain::outcome_diagnostic(
        invocation,
        outcome,
        rule,
        explanation.as_deref().unwrap_or(cause),
    )?;
    requests::finish(
        t,
        a,
        c,
        i,
        outcome,
        json!({}),
        json!([]),
        Some(vec![diagnostic]),
    )?;
    t.state.invocations[i]["sign_in"]["phase"] = json!("ended");
    Ok(())
}

pub(crate) fn waits_on_person(state: &State, invocation: &str, attempt: u64, c: &Context) -> bool {
    let operation = c.qualified("sign-in.v1");
    state.invocations.iter().any(|v| {
        v["id"] == invocation
            && v["state"] == "in-progress"
            && v["attempt"] == attempt
            && v["operation"] == operation
            && waiting_for_retry(v, attempt)
    })
}

const WAIT_ENDED: &str = "No retry completed the sign-in within its URL action's wait (DL18), so it ended without signing in and no hook runs for it later; send sign-in.v1 again to sign in.";
const LATE_EXPECTED: &str = "The account check answered after the sign-in's URL action's wait had ended (DL18) and found the expected account, answering no sign-in action and lifting no hold; if the login landed, a new sign-in.v1 completes on its first account check, with no URL to open.";
const LATE_WITHOUT_EXPECTED: &str = "The account check answered after the sign-in's URL action's wait had ended (DL18) without the expected account, raising and answering no sign-in action, and no hook runs for it later; send sign-in.v1 again to sign in.";

fn wait_over(expires: &Value, time: &str) -> bool {
    matches!(
        (
            expires.as_str().map(DateTime::parse_from_rfc3339),
            DateTime::parse_from_rfc3339(time)
        ),
        (Some(Ok(expires)), Ok(time)) if time >= expires
    )
}

pub(crate) fn poll_answered_after_wait(state: &State, part: &Value, time: &str) -> bool {
    part.get("setup_parent").is_some_and(|parent| {
        state.invocations.iter().any(|invocation| {
            invocation["id"] == *parent
                && invocation["state"] == "in-progress"
                && invocation["sign_in"]["phase"] == "poll-pending"
                && invocation["sign_in"]["poll"] == part["id"]
                && wait_over(&invocation["sign_in_wait"]["expires"], time)
        })
    })
}

pub(crate) fn sign_in_wait_ended(
    t: &mut Transition,
    evidence: &Evidence,
    invocation: &str,
    attempt: u64,
    c: &Context,
) -> Result<()> {
    let ended = waits_on_person(&t.state, invocation, attempt, c);
    if ended {
        let i = t
            .state
            .invocations
            .iter()
            .position(|v| v["id"] == invocation)
            .ok_or("waiting sign-in invocation missing")?;
        let mut a = Allocation {
            evidence,
            cursor: 0,
        };
        end_sign_in(t, &mut a, c, i, "unknown", "LGN-004", WAIT_ENDED)?;
    } else {
        t.reply = json!({"waitEnded":false});
    }
    t.decisions.push(decision(
        "sign-in-wait-ended",
        &["LGN-004", "IFC-049"],
        &["DL18"],
        json!({"invocation":invocation,"attempt":attempt,"ended":ended}),
        vec![],
    ));
    Ok(())
}

fn link_action(t: &mut Transition, invocation: &Value, action: &Value) -> Result<()> {
    let ended = t
        .records
        .iter_mut()
        .rev()
        .find(|r| r["type"] == "invocation-ended" && r["data"]["invocation"] == *invocation)
        .ok_or("sign-in invocation has no ending record")?;
    let pending = &mut ended["data"]["pendingAction"];
    if let Some(ids) = pending.as_array_mut() {
        if !ids.contains(action) {
            ids.push(action.clone());
        }
    } else {
        *pending = json!([action]);
    }
    let stored = t
        .state
        .records
        .iter_mut()
        .rev()
        .find(|r| r["id"] == ended["id"])
        .ok_or("sign-in invocation ending record absent from state")?;
    *stored = ended.clone();
    Ok(())
}

pub(crate) enum Trigger {
    LapsedLogin,
    UrlElicitation,
}

impl Trigger {
    pub(crate) fn label(&self) -> &'static str {
        match self {
            Self::LapsedLogin => "lapsed-login",
            Self::UrlElicitation => "url-elicitation",
        }
    }

    pub(crate) fn rule(&self) -> &'static str {
        match self {
            Self::LapsedLogin => "LGN-003",
            Self::UrlElicitation => "IFC-016",
        }
    }

    pub(crate) fn cause(&self, expected: &ExpectedAccount<'_>, retired: bool) -> &'static str {
        match (self, expected, retired) {
            (Self::UrlElicitation, ExpectedAccount::Set { .. }, true) => {
                "The implementation asked for a URL elicitation outside sign-in.v1 after the object retired."
            }
            (Self::LapsedLogin, ExpectedAccount::Set { .. }, true) => {
                "The implementation reports a missing or lapsed login after the object retired."
            }
            (Self::UrlElicitation, ExpectedAccount::Set { .. }, false) => {
                "The implementation asked for a URL elicitation outside sign-in.v1, and the object awaits sign-in to its expected account under LGN-003."
            }
            (Self::UrlElicitation, ExpectedAccount::NoSignIn, _) => {
                "The implementation asked for a URL elicitation outside sign-in.v1, and the object's Type states no signIn, so no sign-in action is raised."
            }
            (Self::UrlElicitation, ExpectedAccount::NotString { .. }, _) => {
                "The implementation asked for a URL elicitation outside sign-in.v1, and the object's expected account is not set, so no sign-in action is raised."
            }
            (Self::LapsedLogin, ExpectedAccount::Set { .. }, false) => {
                "The implementation reports a missing or lapsed login, and the object awaits sign-in to its expected account."
            }
            (Self::LapsedLogin, ExpectedAccount::NoSignIn, _) => {
                "The implementation reports a missing or lapsed login, but the object's Type states no signIn, so no sign-in action is raised."
            }
            (Self::LapsedLogin, ExpectedAccount::NotString { .. }, _) => {
                "The implementation reports a missing or lapsed login, but the object's expected account is not set, so no sign-in action is raised."
            }
        }
    }
}

pub(crate) fn url_elicitation(result: &Value) -> bool {
    fn is_url(request: &Value) -> bool {
        request["method"] == "elicitation/create" && request["params"]["mode"] == "url"
    }
    result["resultType"] == "input_required"
        && match &result["inputRequests"] {
            Value::Object(requests) => requests.values().any(is_url),
            Value::Array(requests) => requests.iter().any(is_url),
            _ => false,
        }
}

pub(crate) fn lapse_diagnostic(result: &Value) -> bool {
    result["structuredContent"]["diagnostics"]
        .as_array()
        .is_some_and(|diagnostics| {
            diagnostics
                .iter()
                .any(|d| d["ruleId"] == "LGN-003" && d["level"] == "error")
        })
}

pub(crate) fn preflight(
    state: &State,
    route: &Value,
    request: &AccessRequest,
    time: &str,
    context: &Context,
) -> Result<Option<Rejection>> {
    if route["operation"] != context.qualified("sign-in.v1") {
        return Ok(None);
    }
    let reference = &route["arguments"]["object"];
    let Some(object) = access::object(state, reference) else {
        return Err("sign-in.v1 reached its preflight from a caller or for an object that access does not permit (ACC-033 row 16, LGN-004)".into());
    };
    // LGN-004, ACC-033 row 16: access permits only root, or an Interface on its own behalf
    // through an Agent's owning Fleet; should another request reach here, fail, never dispatch.
    let root = access::object_by_id(state, &route["caller"])
        .is_some_and(|c| c["from"] == context.qualified("root") && c.get("spec").is_none());
    let owner = object["kind"] == "Agent"
        && access::object(state, &object["owner"]).is_some_and(|o| o["id"] == route["target"]);
    if !root
        && !(owner && pending::own_interface(state, &route["caller"], &route["consumer"]).is_some())
    {
        return Err("sign-in.v1 reached its preflight from a caller or for an object that access does not permit (ACC-033 row 16, LGN-004)".into());
    }
    if reference.get("id").is_some() {
        let tool = route["tool"].as_str().ok_or("sign-in route has no tool")?;
        return Ok(Some(rejection(
            "invalid",
            "LIF-031",
            tool,
            reference,
            "an own-behalf request must name the object by reference instead of supplying its resolved ID.",
        )));
    }
    if let Some(resource) = crate::login_resource::resource(state, object) {
        let tool = route["tool"].as_str().ok_or("sign-in route has no tool")?;
        let resource = crate::login_resource::label(resource);
        let mut result = Rejection::new("invalid", "LGN-004");
        result.diagnostics = Some(
            json!([{"ruleId":"LGN-004","level":"error","message":{"text":format!(
                "{tool} reports invalid under LGN-004: the Agent signs in through its login Resource {resource}; root sends sign-in.v1 for that Resource, which signs in all its Agents."
            )}}]),
        );
        return Ok(Some(result));
    }
    let expected = expected_account(object, context)?;
    let logins = if matches!(expected, ExpectedAccount::Set { .. }) {
        stated_logins(object, context)?
    } else {
        Vec::new()
    };
    let names = stated_login_names(&logins);
    if let Some(rejection) = refusal(
        state, route, object, time, expected, request, &names, context,
    )? {
        return Ok(Some(rejection));
    }

    let others = other_sign_in_ports(state, object, context)?;
    if others.is_empty() {
        return Ok(None);
    }
    let asked = request
        .sign_in_login
        .as_ref()
        .and_then(|v| v["name"].as_str());
    let own = may_start_fixed_ports(&logins, asked);
    fixed_port_refusal(state, route, object, &own, &others, time, context)
}

fn stated_logins(object: &Value, context: &Context) -> Result<Vec<Value>> {
    let mut ty = inventory::object_type(object, context)?;
    Ok(match ty["spec"]["signIn"]["logins"].take() {
        Value::Array(logins) => logins,
        _ => Vec::new(),
    })
}

fn stated_login_names(logins: &[Value]) -> Vec<String> {
    logins
        .iter()
        .filter_map(|login| login["name"].as_str().map(str::to_owned))
        .collect()
}

pub(crate) fn may_start_fixed_ports(logins: &[Value], asked: Option<&str>) -> BTreeSet<u64> {
    logins
        .iter()
        .filter(|login| {
            login["return"] == "redirect"
                && asked.is_none_or(|name| login["name"].as_str() == Some(name))
        })
        .filter_map(|login| login["redirect"]["ports"].as_array())
        .flatten()
        .filter_map(|value| {
            value.as_u64().or_else(|| {
                // JSON Schema accepts whole-valued decimals as integers. Ports fit exactly in f64.
                let port = value.as_f64()?;
                ((0.0..=f64::from(u16::MAX)).contains(&port) && port.fract() == 0.0)
                    .then_some(port as u64)
            })
        })
        .collect()
}

pub(crate) fn other_sign_in_ports(
    state: &State,
    object: &Value,
    c: &Context,
) -> Result<Vec<(Value, BTreeSet<u64>)>> {
    let operation = c.qualified("sign-in.v1");
    let mut others = Vec::new();
    for invocation in &state.invocations {
        if invocation["state"] != "in-progress"
            || invocation["operation"] != operation
            || invocation["object"] == object["id"]
        {
            continue;
        }
        let Some(other) = invocation
            .get("object")
            .and_then(|id| access::object_by_id(state, id))
        else {
            continue;
        };
        if !matches!(expected_account(other, c)?, ExpectedAccount::Set { .. }) {
            continue;
        }
        let logins = stated_logins(other, c)?;
        let ports = may_start_fixed_ports(&logins, invocation["asked_login"].as_str());
        others.push((other["id"].clone(), ports));
    }
    Ok(others)
}

pub(crate) fn fixed_port_refusal(
    state: &State,
    route: &Value,
    object: &Value,
    own: &BTreeSet<u64>,
    others: &[(Value, BTreeSet<u64>)],
    time: &str,
    context: &Context,
) -> Result<Option<Rejection>> {
    if own.is_empty() {
        return Ok(None);
    }
    let Some((id, ports)) = others.iter().find(|(_, ports)| !own.is_disjoint(ports)) else {
        return Ok(None);
    };
    let shared: Vec<_> = own.intersection(ports).map(u64::to_string).collect();
    let label = if shared.len() == 1 { "port" } else { "ports" };
    let ports = shared.join(", ");
    let tool = route["tool"].as_str().ok_or("sign-in route has no tool")?;
    let mut cause = format!(
        "another sign-in.v1 in progress may start a login on the fixed {label} {ports}, which a login this request may start also states, and one fixed port serves one login at a time; send sign-in.v1 again once that sign-in ends."
    );
    if let Some(other) = access::object_by_id(state, id)
        && let Some(action) = visible_sign_in_action(state, other, &route["caller"], time, context)?
    {
        cause.push_str(&format!(
            " The other object's pending sign-in action is {action}."
        ));
    }
    Ok(Some(rejection(
        "unavailable",
        "LGN-004",
        tool,
        object,
        &cause,
    )))
}

fn request_member_refusal(
    route: &Value,
    object: &Value,
    request: &AccessRequest,
    names: &[String],
    context: &Context,
) -> Option<Rejection> {
    let tool = route["tool"].as_str()?;
    if !declares_url_elicitation(request) {
        return Some(rejection(
            "invalid",
            "IFC-049",
            tool,
            object,
            r#"the request does not declare URL elicitation in its client capabilities, and sign-in.v1 relays a login only by URL elicitation; send it again with {"elicitation": {"url": {}}} in io.modelcontextprotocol/clientCapabilities."#,
        ));
    }
    if request.sign_in_return.is_some() {
        let key = format!("{}signInReturn", context.meta_prefix);
        return Some(rejection(
            "invalid",
            "PND-013",
            tool,
            object,
            &format!(
                "the request carries {key} on a first sign-in.v1 request, which takes no return; a return travels only on a retry of sign-in.v1 in the invocation its requestState binds."
            ),
        ));
    }
    let login = request.sign_in_login.as_ref()?;
    let stated_logins = names
        .iter()
        .map(|name| json!(name).to_string())
        .collect::<Vec<_>>()
        .join(", ");
    let cause = match login["name"].as_str() {
        Some(name) if names.iter().any(|stated| stated == name) => {
            let hook = context.qualified("sign-in-hook.v1");
            let item = &object["resolved_implementations"][&hook]["item"];
            if item["plain"] == true && !requests::keyed_hook(item, &hook) {
                return Some(rejection(
                    "invalid",
                    "LGN-004",
                    tool,
                    object,
                    &format!(
                        "signInLogin asks for the login {}, but the object's sign-in-hook.v1 is a plain hook, its implementation item marked plain and not listing sign-in-hook.v1 under keyed (PKG-020), which gets no login name (IFC-007); send the request again without signInLogin, and the hook chooses among the stated logins {stated_logins}.",
                        json!(name)
                    ),
                ));
            }
            return None;
        }
        Some(name) => format!(
            "signInLogin asks for the login {}, which the object's Type does not state",
            json!(name)
        ),
        None => "signInLogin must hold the name of one login the object's Type states".into(),
    };
    Some(rejection(
        "invalid",
        "LGN-004",
        tool,
        object,
        &format!("{cause}; its stated logins are {stated_logins}."),
    ))
}

pub(crate) fn declares_url_elicitation(request: &AccessRequest) -> bool {
    request
        .client_capabilities
        .as_ref()
        .is_some_and(|capabilities| capabilities["elicitation"]["url"].is_object())
}

#[allow(clippy::too_many_arguments)]
fn refusal(
    state: &State,
    route: &Value,
    object: &Value,
    time: &str,
    expected: ExpectedAccount<'_>,
    request: &AccessRequest,
    names: &[String],
    context: &Context,
) -> Result<Option<Rejection>> {
    let tool = route["tool"].as_str().ok_or("sign-in route has no tool")?;
    let invalid = match expected {
        ExpectedAccount::NoSignIn => Some(
            "the object's Type states no signIn, so it has no expected account to sign in to."
                .into(),
        ),
        ExpectedAccount::NotString { pointer } => Some(format!(
            "the object's expected account, at its Type's account pointer {pointer}, is not a string."
        )),
        ExpectedAccount::Set { .. } => None,
    };
    if let Some(invalid) = invalid {
        return Ok(Some(rejection(
            "invalid", "LGN-004", tool, object, &invalid,
        )));
    }
    if let Some(rejection) = request_member_refusal(route, object, request, names, context) {
        return Ok(Some(rejection));
    }
    if route["arguments"]
        .get("expectedId")
        .is_some_and(|id| *id != object["id"])
    {
        return Ok(Some(Rejection::new("conflict", "LIF-048")));
    }

    let operations = [
        (context.qualified("sign-in.v1"), "sign-in.v1"),
        (context.qualified("set-up.v1"), "setup"),
        (context.qualified("retire.v1"), "retirement"),
    ];
    let Some(what) = state.invocations.iter().find_map(|v| {
        if v["state"] != "in-progress" || v["object"] != object["id"] {
            return None;
        }
        operations
            .iter()
            .find(|(op, _)| v["operation"] == *op)
            .map(|(_, what)| *what)
    }) else {
        return Ok(None);
    };

    let mut text = format!(
        "the object's earlier {what} has been dispatched and has not ended; send sign-in.v1 again once it ends."
    );
    if let Some(id) = visible_sign_in_action(state, object, &route["caller"], time, context)? {
        text.push_str(&format!(" Its pending sign-in action is {id}."));
    }
    Ok(Some(rejection("conflict", "LGN-004", tool, object, &text)))
}

fn visible_sign_in_action<'a>(
    state: &'a State,
    object: &Value,
    caller: &Value,
    time: &str,
    context: &Context,
) -> Result<Option<&'a str>> {
    if let Some(action) = pending::unanswered_sign_in(state, object, time)
        && let Some(holder) = access::object_by_id(state, caller)
        && pending::raised_view(action, holder, state, time, context)?.is_some()
    {
        return Ok(action["id"].as_str());
    }
    Ok(None)
}

pub(crate) fn rejection(
    reason: &'static str,
    rule: &'static str,
    tool: &str,
    object: &Value,
    cause: &str,
) -> Rejection {
    let kind = object["kind"].as_str().unwrap_or("Object");
    let name = object["name"]
        .as_str()
        .or_else(|| object["id"].as_str())
        .unwrap_or_default();
    let mut rejection = Rejection::new(reason, rule);
    rejection.diagnostics = Some(json!([{
        "ruleId":rule, "level":"error",
        "message":{"text":format!("{tool} reports {reason} under {rule} for {kind}/{name}: {cause}")}
    }]));
    rejection
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Evidence;
    use crate::explain::tests::{evidence, fixture, transition};

    fn url_action() -> Value {
        json!({
            "resultType":"input_required",
            "inputRequests":{"sign-in":{"method":"elicitation/create","params":{
                "mode":"url","message":"Open the device page.","url":"https://example.org/device"
            }}},
            "requestState":"opaque-hook-state-0001"
        })
    }

    fn fixture_logins() -> Vec<Value> {
        vec![
            json!({
                "name":"browser","return":"redirect","authorization":"https://example.org/authorize",
                "clientId":"placeholder-signed-agent","carried":true,
                "redirect":{"host":"127.0.0.1","ports":[8400,8401],"path":"/callback"}
            }),
            json!({
                "name":"device","return":"device","authorization":"https://example.org/device",
                "clientId":"placeholder-signed-agent"
            }),
        ]
    }

    #[test]
    fn sign_in_relay_message_and_wait() {
        let logins = fixture_logins();
        let [browser, device] = logins.as_slice() else {
            panic!("expected browser and device logins");
        };
        let page = json!({
            "name":"code","return":"page","authorization":"https://example.org/authorize",
            "clientId":"placeholder-signed-agent","page":"https://example.org/code","carried":true
        });
        let service = json!({
            "name":"service","return":"service","authorization":"https://example.org/authorize",
            "clientId":"placeholder-signed-agent","page":"https://example.org/done"
        });
        let mut local = browser.clone();
        local["carried"] = json!(false);
        for (login, plain, accepts) in [
            (browser, false, true),
            (browser, true, false),
            (&local, false, false),
            (&page, false, true),
            (device, false, false),
            (&service, false, false),
        ] {
            assert_eq!(accepts_return(login, plain), accepts);
        }
        for (login, accepts, message) in [
            (
                browser,
                true,
                "Sign in the Agent signed (Type signed-agent.v1, package example.org/sign-in-lapse) on Machine local at example.org, as the account primary-account. After you sign in, the browser is sent to an address on 127.0.0.1 with the path /callback. Where the browser runs on Machine local, the login completes there; elsewhere, that address is what you bring back, and your Interface carries it or asks you to paste it.",
            ),
            (
                browser,
                false,
                "Sign in the Agent signed (Type signed-agent.v1, package example.org/sign-in-lapse) on Machine local at example.org, as the account primary-account. Nothing comes back through this Interface: complete the login on Machine local, at it or over a connection Conduit manages.",
            ),
            (
                &page,
                true,
                "Sign in the Agent signed (Type signed-agent.v1, package example.org/sign-in-lapse) on Machine local at example.org, as the account primary-account. After you sign in, the page https://example.org/code shows a code: that code is what you bring back, and you paste it into your Interface.",
            ),
            (
                device,
                false,
                "Sign in the Agent signed (Type signed-agent.v1, package example.org/sign-in-lapse) on Machine local at example.org, as the account primary-account. The code to enter at example.org is shown in the controller's panel, never here; nothing comes back through this Interface.",
            ),
            (
                &service,
                false,
                "Sign in the Agent signed (Type signed-agent.v1, package example.org/sign-in-lapse) on Machine local at example.org, as the account primary-account. The service's own page https://example.org/done receives the login's return, so nothing comes back through this Interface.",
            ),
        ] {
            let actual = relay_message(&RelayFacts {
                kind: "Agent",
                name: "signed",
                type_name: "signed-agent.v1",
                package: "example.org/sign-in-lapse",
                machine: "local",
                host: "example.org",
                account: "primary-account",
                login,
                accepts,
                check: None,
            });
            assert_eq!(actual, message);
            assert!(!actual.contains("Open the device page"));
        }
        assert_eq!(
            relay_message(&RelayFacts {
                kind: "Agent",
                name: "signed",
                type_name: "signed-agent.v1",
                package: "example.org/sign-in-lapse",
                machine: "local",
                host: "example.org",
                account: "primary-account",
                login: device,
                accepts: false,
                check: Some("failed"),
            }),
            "Sign in the Agent signed (Type signed-agent.v1, package example.org/sign-in-lapse) on Machine local at example.org, as the account primary-account. The last account check ended failed, so whether the account is signed in is not known; it counts as no account yet (LGN-005). The code to enter at example.org is shown in the controller's panel, never here; nothing comes back through this Interface."
        );
        assert_eq!(
            relay_request("M", "https://example.org/x"),
            json!({"method":"elicitation/create","params":{"mode":"url","message":"M","url":"https://example.org/x"}})
        );
        let machine = json!({"kind":"Machine","name":"local","id":"n1"});
        assert_eq!(
            login_meta(browser, &machine, true),
            json!({"name":"browser","return":"redirect","machine":{"kind":"Machine","name":"local","id":"n1"},"acceptsReturn":true})
        );
        assert_eq!(
            wait_end("2026-11-12T12:00:00Z").as_deref(),
            Some("2026-11-12T12:10:00Z")
        );
        assert_eq!(
            wait_end("2026-11-12T23:55:00+02:00").as_deref(),
            Some("2026-11-12T22:05:00Z")
        );
        assert_eq!(wait_end("soon"), None);
    }

    #[test]
    fn sign_in_polling_answers() {
        for (responses, action) in [
            (json!({"url":{"action":"accept"}}), Some("accept")),
            (
                json!({"url":{"action":"accept","content":{}}}),
                Some("accept"),
            ),
            (json!({"url":{"action":"decline"}}), Some("decline")),
            (json!({"url":{"action":"cancel"}}), Some("cancel")),
            (json!({"url":{"action":"ACCEPT"}}), None),
            (json!({"url":{}}), None),
            (json!({"url":"accept"}), None),
            (json!({}), None),
            (json!({"login":{"action":"accept"}}), None),
            (
                json!({"url":{"action":"accept"},"login":{"action":"accept"}}),
                None,
            ),
            (json!(null), None),
        ] {
            assert_eq!(super::url_action(&responses), action);
        }
        for (found, first, none_yet) in [
            (json!(null), json!("other-account"), true),
            (json!(null), json!(null), true),
            (json!("other-account"), json!("other-account"), true),
            (json!("OTHER-ACCOUNT"), json!("other-account"), true),
            (json!("third-account"), json!("other-account"), false),
            (json!("other-account"), json!(null), false),
            (json!(7), json!(null), false),
        ] {
            assert_eq!(no_account_yet(&found, &first), none_yet);
        }
        for (outcome, outputs, first, poll) in [
            (
                "succeeded",
                json!({"modelAccount":"Primary-Account"}),
                json!(null),
                Poll::Expected("Primary-Account".into()),
            ),
            (
                "succeeded",
                json!({"modelAccount":null}),
                json!("other-account"),
                Poll::NoneYet,
            ),
            (
                "succeeded",
                json!({"modelAccount":null}),
                json!(null),
                Poll::NoneYet,
            ),
            (
                "succeeded",
                json!({"modelAccount":"OTHER-ACCOUNT"}),
                json!("other-account"),
                Poll::NoneYet,
            ),
            ("failed", json!({}), json!(null), Poll::NoneYet),
            ("unknown", json!({}), json!(null), Poll::NoneYet),
            (
                "succeeded",
                json!({"modelAccount":"third-account"}),
                json!("other-account"),
                Poll::Other,
            ),
            (
                "succeeded",
                json!({"modelAccount":"other-account"}),
                json!(null),
                Poll::Other,
            ),
            ("unavailable", json!({}), json!(null), Poll::NotKnown),
            (
                "succeeded",
                json!({"modelAccount":7}),
                json!(null),
                Poll::NotKnown,
            ),
        ] {
            assert_eq!(
                poll_check(outcome, &outputs, "primary-account", &first),
                poll
            );
        }
    }

    #[test]
    fn sign_in_url_match() {
        const CC: &str = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
        const ST: &str = "Wt3qK8xZp_LmN2vB-c.Y7h~R";
        const DEVICE: &str = "https://example.org/device";
        let mut logins = fixture_logins();
        logins.extend([
            json!({
                "name":"loopback","return":"redirect",
                "authorization":"https://auth.example.net/oauth/authorize",
                "clientId":"loopback-client","carried":true,
                "redirect":{"host":"localhost","ports":"any","path":"/auth/callback"}
            }),
            json!({
                "name":"code-page","return":"page",
                "authorization":"https://pages.example.com/oauth/authorize",
                "clientId":"page-client","page":"https://pages.example.com/oauth/code/callback",
                "carried":false
            }),
            json!({
                "name":"service","return":"service",
                "authorization":"https://pages.example.com/oauth/authorize",
                "clientId":"service-client","page":"https://service.example.com/done?from=login"
            }),
        ]);
        let pkce = format!("code_challenge={CC}&code_challenge_method=S256&state={ST}");
        let redirect = "http%3A%2F%2F127.0.0.1%3A8401%2Fcallback";
        let browser = format!(
            "https://example.org/authorize?response_type=code&client_id=placeholder-signed-agent&redirect_uri={redirect}&scope=openid&{pkce}"
        );
        let loopback = format!(
            "https://auth.example.net/oauth/authorize?response_type=code&client_id=loopback-client&redirect_uri=http%3A%2F%2Flocalhost%3A1455%2Fauth%2Fcallback&{pkce}"
        );
        let page_uri = "https%3A%2F%2Fpages.example.com%2Foauth%2Fcode%2Fcallback";
        let service_uri = "https%3A%2F%2Fservice.example.com%2Fdone%3Ffrom%3Dlogin";
        let page = format!(
            "https://pages.example.com/oauth/authorize?response_type=code&client_id=page-client&redirect_uri={page_uri}&{pkce}"
        );
        let service = format!(
            "https://pages.example.com/oauth/authorize?response_type=code&client_id=service-client&redirect_uri={service_uri}"
        );

        for (url, asked, login) in [
            (DEVICE.into(), None, "device"),
            (DEVICE.into(), Some("device"), "device"),
            (browser.clone(), None, "browser"),
            (browser.clone(), Some("browser"), "browser"),
            (browser.replace("8401", "8400"), None, "browser"),
            (
                browser.replace("scope=openid", "prompt=login"),
                None,
                "browser",
            ),
            (loopback.clone(), None, "loopback"),
            (loopback.replace("1455", "1024"), None, "loopback"),
            (loopback.replace("1455", "65535"), None, "loopback"),
            (page.clone(), None, "code-page"),
            (service.clone(), None, "service"),
        ] {
            assert_eq!(url_match(&url, &logins, asked), Ok(login.into()), "{url}");
        }
        let mut decimal_port = logins[0].clone();
        decimal_port["redirect"]["ports"] = json!([8401.0]);
        assert_eq!(
            url_match(&browser, &[decimal_port], None),
            Ok("browser".into())
        );
        let reject = |url: &str, asked, check, field, login: Option<&str>| {
            assert_eq!(
                url_match(url, &logins, asked),
                Err((check, field, login.map(str::to_owned))),
                "{url}"
            );
        };
        reject("not a url", None, "parses as a URL", "params.url", None);
        for url in [
            "https://user@example.org/device",
            "https://user:secret@example.org/device",
            "https://:secret@example.org/device",
        ] {
            reject(url, None, "no user information", "userinfo", None);
        }
        for suffix in ["#x", "#"] {
            reject(
                &format!("{DEVICE}{suffix}"),
                None,
                "no fragment",
                "fragment",
                None,
            );
        }
        reject(
            &format!("{browser}&state={ST}"),
            None,
            "no repeated parameter",
            "query",
            None,
        );
        for url in [
            "https://example.org/devices",
            "http://example.org/device",
            "https://example.org:8443/device",
        ] {
            reject(url, None, "a stated login", "origin and path", None);
        }
        reject(
            DEVICE,
            Some("browser"),
            "the asked-for login",
            "origin and path",
            Some("browser"),
        );
        for suffix in ["?user_code=WDJB-MJHT", "?"] {
            reject(
                &format!("{DEVICE}{suffix}"),
                None,
                "no query",
                "query",
                Some("device"),
            );
        }

        let reject_browser =
            |url: &str, check, field| reject(url, None, check, field, Some("browser"));
        for url in [
            browser.replace("placeholder-signed-agent", "another-client"),
            browser.replace("client_id=placeholder-signed-agent&", ""),
        ] {
            reject_browser(&url, "the client ID", "client_id");
        }
        reject_browser(
            &browser.replace("response_type=code", "response_type=token"),
            "response type code",
            "response_type",
        );
        for uri in [
            "http%3A%2F%2F127.0.0.1%3A8402%2Fcallback",
            "http%3A%2F%2F127.0.0.1%3A08401%2Fcallback",
            "http%3A%2F%2Flocalhost%3A8401%2Fcallback",
            "http%3A%2F%2F127.0.0.1%3A8401%2Fcallback%2Fx",
            "https%3A%2F%2F127.0.0.1%3A8401%2Fcallback",
            "http%3A%2F%2F127.0.0.1%3A8401%2Fcallback%3Fx%3D1",
        ] {
            reject_browser(
                &browser.replace(redirect, uri),
                "the redirect URI",
                "redirect_uri",
            );
        }
        reject_browser(
            &browser.replace("code_challenge_method=S256", "code_challenge_method=plain"),
            "S256",
            "code_challenge_method",
        );
        let short_cc = &CC[..CC.len() - 1];
        for challenge in [short_cc.into(), format!("{short_cc}%3D")] {
            reject_browser(
                &browser.replace(CC, &challenge),
                "a code challenge",
                "code_challenge",
            );
        }
        for state in [
            ST[..ST.len() - 3].into(),
            format!("{}%21", &ST[..ST.len() - 1]),
        ] {
            reject_browser(&browser.replace(ST, &state), "a state", "state");
        }
        reject(
            &loopback.replace("1455", "1023"),
            None,
            "the redirect URI",
            "redirect_uri",
            Some("loopback"),
        );
        reject(
            &page.replace(page_uri, service_uri),
            None,
            "the redirect URI",
            "redirect_uri",
            Some("code-page"),
        );
        reject(
            &service.replace("response_type=code&", ""),
            None,
            "response type code",
            "response_type",
            Some("service"),
        );
        reject(
            &service,
            Some("code-page"),
            "the client ID",
            "client_id",
            Some("code-page"),
        );
        reject(
            &page.replace("client_id=page-client&", ""),
            None,
            "the client ID",
            "client_id",
            Some("code-page"),
        );
        reject(
            &page.replace(
                page_uri,
                "https%3A%2F%2FPAGES.example.com%2Foauth%2Fcode%2Fcallback",
            ),
            None,
            "the redirect URI",
            "redirect_uri",
            Some("code-page"),
        );

        let mut second_device = logins[1].clone();
        second_device["name"] = json!("device-again");
        assert_eq!(
            url_match(DEVICE, &[logins[1].clone(), second_device], None),
            Err(("exactly one login", "params.url", None))
        );
        assert_eq!(
            url_match_cause("no query", "query", Some("device")),
            "The sign-in hook's URL does not match the login \"device\" of the object's Type, so nothing was relayed and the object is not signed in: it fails the check \"no query\" at the field query."
        );
        assert_eq!(
            url_match_cause("a stated login", "origin and path", None),
            "The sign-in hook's URL does not match exactly one login of the object's Type, so nothing was relayed and the object is not signed in: it fails the check \"a stated login\" at the field origin and path."
        );
    }

    #[test]
    fn sign_in_hook_answer_form() {
        let action = url_action();
        let with_state = |state: &str| Ok(("sign-in".into(), Some(state.into())));
        assert_eq!(
            hook_url_action(&action),
            with_state("opaque-hook-state-0001")
        );
        let mut changed = action.clone();
        changed["requestState"] = json!(" opaque/state+=\u{e9} ");
        assert_eq!(
            hook_url_action(&changed),
            with_state(" opaque/state+=\u{e9} ")
        );
        changed.as_object_mut().unwrap().remove("requestState");
        assert_eq!(hook_url_action(&changed), Ok(("sign-in".into(), None)));
        changed["requestState"] = json!(7);
        assert_eq!(hook_url_action(&changed), Ok(("sign-in".into(), None)));
        changed = action.clone();
        changed["inputRequests"]["sign-in"]["params"]["elicitationId"] = json!("");
        assert_eq!(
            hook_url_action(&changed),
            with_state("opaque-hook-state-0001")
        );

        let request = &action["inputRequests"]["sign-in"];
        for (pointer, value, check, field) in [
            (
                "/resultType",
                json!("complete"),
                "asks for input",
                "resultType",
            ),
            (
                "/inputRequests",
                json!([request]),
                "exactly one input request",
                "inputRequests",
            ),
            (
                "/inputRequests",
                json!({"sign-in":request,"again":request}),
                "exactly one input request",
                "inputRequests",
            ),
            (
                "/inputRequests/sign-in/method",
                json!("sampling/createMessage"),
                "an elicitation",
                "method",
            ),
            (
                "/inputRequests/sign-in/params/mode",
                json!("form"),
                "URL mode",
                "params.mode",
            ),
            (
                "/inputRequests/sign-in/params",
                json!("url"),
                "URL mode",
                "params.mode",
            ),
            (
                "/inputRequests/sign-in/params/url",
                json!(7),
                "a URL",
                "params.url",
            ),
        ] {
            let mut changed = action.clone();
            *changed.pointer_mut(pointer).unwrap() = value;
            assert_eq!(hook_url_action(&changed), Err((check, field)));
        }
        let mut changed = action.clone();
        changed.as_object_mut().unwrap().remove("resultType");
        assert_eq!(
            hook_url_action(&changed),
            Err(("asks for input", "resultType"))
        );
        changed = action.clone();
        changed["inputRequests"]["sign-in"]["params"]
            .as_object_mut()
            .unwrap()
            .remove("message");
        assert_eq!(
            hook_url_action(&changed),
            Err(("a message", "params.message"))
        );
        assert_eq!(
            hook_answer_cause("URL mode", "params.mode"),
            r#"The sign-in hook's answer is not one URL elicitation, so nothing was relayed and the object is not signed in: it fails the check "URL mode" at the field params.mode."#
        );
        let mut part = json!({"id":"h1"});
        keep_hook_input(&mut part, "sign-in", Some("opaque-hook-state-0001"));
        assert_eq!(
            part,
            json!({"id":"h1","hook_input":{"key":"sign-in","request_state":"opaque-hook-state-0001"}})
        );
        keep_hook_input(&mut part, "sign-in", None);
        assert_eq!(part, json!({"id":"h1","hook_input":{"key":"sign-in"}}));
    }

    fn hook_part_fixture() -> (Transition, Context) {
        let (_, c) = fixture();
        let mut environment = c.core_environment.clone();
        let contracts = &mut environment.scopes.get_mut("core").unwrap().contracts;
        contracts.get_mut("type.v1").unwrap()["spec"]["signIn"] =
            json!({"modelAccount":"/account","logins":fixture_logins()});
        let sign_in_hook = json!({
            "kind":"Operation","metadata":{"name":"sign-in-hook.v1"},
            "spec":{"effect":"Start a login"}
        });
        contracts.insert("sign-in-hook.v1".into(), sign_in_hook.clone());
        contracts.insert(
            "sign-out-hook.v1".into(),
            json!({"kind":"Operation","metadata":{"name":"sign-out-hook.v1"},
                "spec":{"effect":"Sign out the account"}}),
        );
        let indexes = json!({"core":contracts});
        let object = json!({"id":"s1","name":"s1","kind":"Agent","owner":"f","machine":{"kind":"Machine","id":"n1"},
            "type":c.qualified("type.v1"),
            "held":{"environment":environment,"indexes":indexes,"contexts":{},"scope":"core"},
            "config":{"account":"primary-account"}});
        let held_target = crate::registration::publication_object(&object, &c).unwrap();
        let mut parent = json!({
            "id":"g1","plain":false,"contract":{"spec":{}},"state":"in-progress",
            "attempt":1,"operation":c.qualified("sign-in.v1"),"target":"f",
            "held_target":{"id":"f","kind":"Fleet"},"sender":"r","caller":"r","object":"s1",
            "sign_in":{"phase":"sign-in-pending","parts":[
                {"name":"account","outcome":"succeeded","invocation":"k1"}
            ]}
        });
        parent["named_subject"] = json!("Agent/s1");
        let part = json!({
            "id":"h1","plain":true,"contract":sign_in_hook,
            "state":"in-progress","attempt":1,
            "operation":c.qualified("sign-in-hook.v1"),"target":"s1",
            "held_target":held_target,"sender":"r","caller":"r","setup_parent":"g1","serving":"g1"
        });
        let state = State {
            objects: vec![
                json!({"id":"r","kind":"Interface","from":c.qualified("root")}),
                object,
                json!({"id":"n1","kind":"Machine","name":"local"}),
            ],
            invocations: vec![parent, part],
            ..State::default()
        };
        (transition(state), c)
    }

    fn assert_device_relay(t: &Transition, c: &Context) {
        let parent = &t.state.invocations[0];
        let part = &t.state.invocations[1];
        assert_eq!(part["state"], "in-progress");
        assert_eq!(
            part["hook_input"],
            json!({"key":"sign-in","request_state":"opaque-hook-state-0001"})
        );
        assert_eq!(parent["state"], "in-progress");
        assert_eq!(parent["sign_in"]["phase"], "retry-pending");
        assert_eq!(parent["sign_in_wait"]["url"], "https://example.org/device");
        assert_eq!(parent["sign_in_wait"]["expires"], "2026-11-09T13:10:00Z");
        assert_eq!(t.reply, json!({"pending":true,"invocation":"g1"}));
        assert_eq!(t.input_required.len(), 1);
        let entry = &t.input_required[0];
        assert_eq!(
            entry.request["params"],
            json!({
                "mode":"url",
                "message":"Sign in the Agent s1 (Type type.v1, package test.core) on Machine local at example.org, as the account primary-account. The code to enter at example.org is shown in the controller's panel, never here; nothing comes back through this Interface.",
                "url":"https://example.org/device"
            })
        );
        assert_eq!(
            entry.meta[format!("{}signInLogin", c.meta_prefix)],
            json!({"name":"device","return":"device","machine":{"kind":"Machine","name":"local","id":"n1"},"acceptsReturn":false})
        );
        assert_hook_input_private(t);
        let entry = serde_json::to_string(entry).unwrap();
        for value in ["opaque-hook-state-0001", "Open the device page."] {
            assert!(!entry.contains(value));
        }
    }

    fn account_part_fixture() -> (Transition, Context) {
        let (mut t, c) = hook_part_fixture();
        let mut object = t.state.objects[1].clone();
        let mut environment: crate::schemas::Environment =
            serde_json::from_value(object["held"]["environment"].clone()).unwrap();
        let contracts = &mut environment.scopes.get_mut("core").unwrap().contracts;
        let account_hook = json!({"kind":"Operation","metadata":{"name":"model-account-hook.v1"},
            "spec":{"outputSchema":{"type":"object","required":["modelAccount"],
                "properties":{"modelAccount":{"type":["string","null"]}}}}});
        contracts.insert("model-account-hook.v1".into(), account_hook.clone());
        let indexes = json!({"core":contracts});
        object["held"]["environment"] = json!(environment);
        object["held"]["indexes"] = indexes;
        let sign_in_hook = c.qualified("sign-in-hook.v1");
        object["resolved_implementations"][&sign_in_hook] = json!({"item":{"plain":false}});
        let check = &mut t.state.invocations[1];
        check["id"] = json!("k1");
        check["operation"] = json!(c.qualified("model-account-hook.v1"));
        check["plain"] = json!(false);
        check["contract"] = account_hook;
        check["held_target"] = crate::registration::publication_object(&object, &c).unwrap();
        t.state.objects[1] = object;
        t.state.invocations[0]["sign_in"] = json!({"phase":"account-pending","parts":[]});
        (t, c)
    }

    fn unused_evidence(t: &Transition) -> Evidence {
        let mut evidence = evidence();
        evidence
            .ids
            .retain(|id| !t.state.allocated_ids.contains(id));
        evidence
    }

    fn answer_part(t: &mut Transition, c: &Context, id: &str, result: Value) {
        let evidence = unused_evidence(t);
        requests::complete(
            t,
            &evidence,
            id,
            1,
            requests::Completion::Result { result },
            c,
        )
        .unwrap();
    }

    fn account_result(c: &Context, outcome: &str, account: Value) -> Value {
        json!({
            "_meta":{format!("{}outcome", c.meta_prefix):outcome},
            "isError":outcome != "succeeded",
            "content":[],
            "structuredContent":{"modelAccount":account}
        })
    }

    fn undo_part_fixture() -> (Transition, Context) {
        let (mut t, c) = hook_part_fixture();
        answer_part(&mut t, &c, "h1", url_action());
        let mut t = transition(t.state);
        let mut undo = t.state.invocations[1].clone();
        undo.as_object_mut().unwrap().remove("hook_input");
        undo["id"] = json!("u1");
        undo["operation"] = json!(c.qualified("sign-out-hook.v1"));
        undo["contract"] =
            t.state.objects[1]["held"]["indexes"]["core"]["sign-out-hook.v1"].clone();
        undo["hook"] = json!(true);
        t.state.invocations.push(undo);
        t.state.invocations[0]["sign_in"]["phase"] = json!("undo-pending");
        t.state.invocations[0]["sign_in"]["undo"] = json!({"account":"third-account","hook":"u1"});
        (t, c)
    }

    #[test]
    fn sign_in_cancellation_ends_each_part() {
        let (account, account_context) = account_part_fixture();
        let (hook, hook_context) = hook_part_fixture();
        let mut waiting = hook.clone();
        answer_part(&mut waiting, &hook_context, "h1", url_action());
        let waiting = transition(waiting.state);
        let (mut undo, undo_context) = undo_part_fixture();
        undo.state.pending_actions.insert(
            "action".into(),
            json!({"action":{"id":"action","kind":"sign-in","subject":[{"id":"s1"}],
                "evidence":[],"expiry":"2026-11-19T12:00:00Z"},"raisedBy":"earlier-sign-in"}),
        );
        let mut discovering = account.clone();
        discovering.state.invocations[1]["discovery"] = json!("pending");
        let mut polling = waiting.clone();
        let mut poll = account.state.invocations[1].clone();
        poll["id"] = json!("p1");
        polling.state.invocations.push(poll);
        polling.state.invocations[0]["sign_in"]["phase"] = json!("poll-pending");
        polling.state.invocations[0]["sign_in"]["poll"] = json!("p1");

        for (mut t, c, inflight) in [
            (account, &account_context, Some("k1")),
            (undo, &undo_context, Some("u1")),
            (waiting, &hook_context, None),
            (hook, &hook_context, Some("h1")),
            (discovering, &account_context, Some("k1")),
            (polling, &hook_context, Some("p1")),
        ] {
            let evidence = unused_evidence(&t);
            requests::cancel(&mut t, &evidence, "g1", None, c).unwrap();
            let mut expected = vec![json!({"kind":"cancel","invocation":"g1","attempt":1})];
            if let Some(id) = inflight {
                expected.push(json!({"kind":"cancel","invocation":id,"attempt":1}));
            }
            assert_eq!(t.external_intents, expected);
            for part in &t.state.invocations {
                assert_eq!(part["state"], "unknown", "invocation {}", part["id"]);
                let rule = if part["id"] == "g1" || part["id"].as_str() == inflight {
                    "OPS-027"
                } else {
                    "LGN-004"
                };
                assert_eq!(part["cause"][0]["ruleId"], rule);
            }
            if inflight == Some("u1") {
                let condition = &t.state.objects[1]["status"]["conditions"][0];
                assert_eq!(condition["status"], "false");
                assert_eq!(condition["reason"], "sign-out-unknown");
                let facts = &t.state.pending_actions["action"]["action"]["evidence"];
                assert_eq!(facts[0]["value"], "g1");
                assert_eq!(facts[1]["value"], "sign-out-unknown");
            }
            for part in &t.state.invocations[1..] {
                let mut late = transition(t.state.clone());
                answer_part(&mut late, c, part["id"].as_str().unwrap(), url_action());
                assert_eq!(late.reply, json!({"ignored":true}));
                assert!(late.records.is_empty() && late.external_intents.is_empty());
            }
        }
    }

    #[test]
    fn sign_in_non_hook_urls_raise_no_action() {
        let (account, account_context) = account_part_fixture();
        let (undo, undo_context) = undo_part_fixture();
        let (mut poll, poll_context) = hook_part_fixture();
        answer_part(&mut poll, &poll_context, "h1", url_action());
        let mut poll = transition(poll.state);
        poll.state
            .invocations
            .push(account.state.invocations[1].clone());
        poll.state.invocations[0]["attempt"] = json!(2);
        poll.state.invocations[0]["sign_in"]["phase"] = json!("poll-pending");
        poll.state.invocations[0]["sign_in"]["poll"] = json!("k1");
        for (mut t, c, id, phase) in [
            (account, &account_context, "k1", "sign-in-pending"),
            (undo, &undo_context, "u1", "ended"),
            (poll, &poll_context, "k1", "retry-pending"),
        ] {
            let actions = t.state.pending_actions.clone();
            answer_part(&mut t, c, id, url_action());
            assert!(t.state.pending_actions == actions, "action raised by {id}");
            assert!(t.state.sign_in_holds.is_empty());
            assert!(
                t.records
                    .iter()
                    .all(|r| r["data"].get("pendingAction").is_none())
            );
            let part = t.state.invocations.iter().find(|v| v["id"] == id).unwrap();
            assert_eq!(part["state"], "unknown");
            let cause = &part["cause"][0];
            assert_eq!(cause["ruleId"], "IFC-010");
            assert!(
                cause["message"]["text"]
                    .as_str()
                    .unwrap()
                    .contains("part of sign-in.v1")
            );
            assert_eq!(t.state.invocations[0]["sign_in"]["phase"], phase);
            if id == "u1" {
                let condition = &t.state.objects[1]["status"]["conditions"][0];
                assert_eq!(condition["status"], "false");
                assert_eq!(condition["reason"], "sign-out-unknown");
            }
        }
    }

    #[test]
    fn sign_in_keyed_parts_are_not_sent_after_retirement() {
        let (account, account_context) = account_part_fixture();
        let (undo, undo_context) = undo_part_fixture();
        for (mut t, c, id, operation, parent_rule) in [
            (
                account,
                &account_context,
                "k1",
                "model-account-hook.v1",
                "PND-003",
            ),
            (undo, &undo_context, "u1", "sign-out-hook.v1", "LGN-005"),
        ] {
            let part = t
                .state
                .invocations
                .iter_mut()
                .find(|v| v["id"] == id)
                .unwrap();
            part["discovery"] = json!("pending");
            part["plain"] = json!(false);
            part["implementation"] =
                json!({"item":{"plain":true,"keyed":[c.qualified(operation)]}});
            t.state.objects[1]["state"] = json!("retired");
            answer_part(
                &mut t,
                c,
                id,
                json!({"capabilities":{"extensions":{
                    format!("{}implementation-interface", c.meta_prefix):{"revision":"v0"}
                }}}),
            );
            assert!(
                t.external_intents.is_empty(),
                "sent a hook after retirement"
            );
            let part = t
                .request_replies
                .iter()
                .find(|reply| reply.invocation == id)
                .unwrap();
            assert_eq!(
                part.reply["_meta"][format!("{}reason", c.meta_prefix)],
                "unavailable"
            );
            let cause = part.reply["structuredContent"]["diagnostics"][0]["message"]["text"]
                .as_str()
                .unwrap();
            for text in ["LIF-015", "LIF-005", "was not sent"] {
                assert!(cause.contains(text));
            }
            let parent = &t.state.invocations[0];
            assert_eq!(parent["state"], "failed");
            assert_eq!(parent["cause"][0]["ruleId"], parent_rule);
            let ended_part = parent["sign_in"]["parts"]
                .as_array()
                .unwrap()
                .iter()
                .find(|part| part["invocation"] == id)
                .unwrap();
            assert_eq!(ended_part["outcome"], "unavailable");
            if id == "u1" {
                let condition = &t.state.objects[1]["status"]["conditions"][0];
                assert_eq!(condition["status"], "false");
                assert_eq!(condition["reason"], "sign-out-unknown");
            }
        }
    }

    #[test]
    fn sign_in_cancel_and_restart_link_the_action_raised() {
        let (mut t, c) = account_part_fixture();
        answer_part(
            &mut t,
            &c,
            "k1",
            account_result(&c, "succeeded", json!("other-account")),
        );
        let action = t.state.invocations[0]["sign_in"]["raised"].clone();
        assert!(action.is_string());
        for restart in [false, true] {
            let mut ended = transition(t.state.clone());
            let evidence = unused_evidence(&ended);
            if restart {
                requests::recover(&mut ended, &evidence, &c).unwrap();
            } else {
                requests::cancel(&mut ended, &evidence, "g1", None, &c).unwrap();
            }
            for records in [&ended.records, &ended.state.records] {
                let record = records
                    .iter()
                    .find(|r| r["type"] == "invocation-ended" && r["data"]["invocation"] == "g1")
                    .unwrap();
                assert_eq!(
                    record["data"]["pendingAction"],
                    json!([action]),
                    "restart={restart}"
                );
            }
        }
    }

    #[test]
    fn sign_in_result_names_the_action_it_raised() {
        let (mut t, c) = account_part_fixture();
        answer_part(
            &mut t,
            &c,
            "k1",
            account_result(&c, "succeeded", json!("other-account")),
        );
        let action = t.state.invocations[0]["sign_in"]["raised"].clone();
        assert!(action.is_string());
        let hook = t.reply["hook"].as_str().unwrap().to_owned();
        let mut ended = transition(t.state);
        answer_part(
            &mut ended,
            &c,
            &hook,
            account_result(&c, "failed", Value::Null),
        );
        let record = ended
            .records
            .iter()
            .find(|r| r["type"] == "invocation-ended" && r["data"]["invocation"] == "g1")
            .unwrap();
        let reply = ended
            .request_replies
            .iter()
            .find(|r| r.invocation == "g1")
            .unwrap();
        let key = format!("{}pendingAction", c.meta_prefix);
        assert_eq!(record["data"]["outcome"], "failed");
        assert_eq!(record["data"]["pendingAction"], json!([action]));
        assert_eq!(ended.reply["_meta"][&key], json!([action]));
        assert_eq!(reply.reply["_meta"][&key], json!([action]));
    }

    #[test]
    fn sign_in_explains_an_uncertain_first_check_before_relay() {
        for outcome in ["failed", "unknown", "succeeded"] {
            let (mut t, c) = account_part_fixture();
            answer_part(&mut t, &c, "k1", account_result(&c, outcome, Value::Null));
            let hook = t.reply["hook"].as_str().unwrap().to_owned();
            let mut t = transition(t.state);
            answer_part(&mut t, &c, &hook, account_result(&c, "failed", Value::Null));
            assert!(t.input_required.is_empty());
            let parent = &t.state.invocations[0];
            assert_eq!(parent["state"], "failed");
            let cause = &parent["cause"][0];
            assert_eq!(cause["ruleId"], "LGN-004");
            let text = cause["message"]["text"].as_str().unwrap();
            if outcome == "succeeded" {
                assert!(!text.contains("The account check before sign-in-hook.v1 ended"));
            } else {
                assert!(text.contains(&format!(
                    "The account check before sign-in-hook.v1 ended {outcome}, so whether the account is signed in is not known (LGN-005)."
                )), "{text}");
            }
        }
    }

    fn assert_hook_input_private(t: &Transition) {
        assert!(t.state.pending_actions.is_empty());
        assert!(t.state.sign_in_holds.is_empty());
        assert!(t.external_intents.is_empty());
        assert!(
            !t.decisions
                .iter()
                .any(|d| d.action == "raise-sign-in-action")
        );
        let facts: Vec<_> = t.decisions.iter().map(|d| &d.facts).collect();
        let surfaced = serde_json::to_string(&json!([
            t.reply,
            t.records,
            t.request_replies,
            t.external_intents,
            t.state.records,
            facts
        ]))
        .unwrap();
        for value in [
            "opaque-hook-state-0001",
            "example.org/device",
            "Open the device page.",
        ] {
            assert!(!surfaced.contains(value));
        }
    }

    #[test]
    fn sign_in_hook_input_kept_nowhere() {
        let (base, c) = hook_part_fixture();
        let complete = |t: &mut Transition, result| {
            requests::complete(
                t,
                &evidence(),
                "h1",
                1,
                requests::Completion::Result { result },
                &c,
            )
            .unwrap();
        };
        let absent = |t: &Transition| {
            assert_hook_input_private(t);
            assert!(t.input_required.is_empty());
        };
        let part_ended = |t: &Transition| {
            let part = &t.state.invocations[1];
            assert_eq!(part["state"], "unknown");
            assert!(part.get("hook_input").is_none());
            let cause = part["cause"].as_array().unwrap();
            assert_eq!(cause.len(), 1);
            assert_eq!(cause[0]["ruleId"], "IFC-010");
        };
        let sign_in_failed = |t: &Transition, rule, cause: &str| {
            let parent = &t.state.invocations[0];
            assert_eq!(parent["state"], "failed");
            assert_eq!(parent["sign_in"]["phase"], "ended");
            assert_eq!(
                parent["sign_in"]["parts"]
                    .as_array()
                    .unwrap()
                    .last()
                    .unwrap(),
                &json!({"name":"sign-in","outcome":"unknown","invocation":"h1"})
            );
            let diagnostics = t.reply["structuredContent"]["diagnostics"]
                .as_array()
                .unwrap();
            assert_eq!(diagnostics.len(), 1);
            assert_eq!(diagnostics[0]["ruleId"], rule);
            assert!(
                diagnostics[0]["message"]["text"]
                    .as_str()
                    .unwrap()
                    .ends_with(cause)
            );
        };

        let mut plain = base.clone();
        complete(&mut plain, url_action());
        assert_device_relay(&plain, &c);

        let mut keyed = base.clone();
        keyed.state.invocations[1]["plain"] = json!(false);
        complete(&mut keyed, url_action());
        assert_device_relay(&keyed, &c);
        assert_eq!(keyed.state.invocations[0]["sign_in_wait"]["plain"], false);

        let mut malformed = base.clone();
        let mut action = url_action();
        action["inputRequests"]["sign-in"]["params"]["mode"] = json!("form");
        complete(&mut malformed, action);
        part_ended(&malformed);
        sign_in_failed(
            &malformed,
            "IFC-049",
            &hook_answer_cause("URL mode", "params.mode"),
        );
        absent(&malformed);

        let mut cancelled = base.clone();
        cancelled.state.invocations[0]["state"] = json!("unknown");
        cancelled.state.invocations[0]["ended"] =
            json!({"time":evidence().time,"outcome":"unknown"});
        let parent = cancelled.state.invocations[0].clone();
        complete(&mut cancelled, url_action());
        part_ended(&cancelled);
        assert_eq!(cancelled.state.invocations[0], parent);
        assert!(
            cancelled
                .decisions
                .iter()
                .any(|d| d.action == "drop-sign-in-hook-answer")
        );
        absent(&cancelled);

        let mut waiting = base;
        waiting.state.invocations[0]["sign_in"]["phase"] = json!("retry-pending");
        keep_hook_input(
            &mut waiting.state.invocations[1],
            "sign-in",
            Some("opaque-hook-state-0001"),
        );
        let parent = waiting.state.invocations[0].clone();
        complete(&mut waiting, url_action());
        part_ended(&waiting);
        assert_eq!(waiting.state.invocations[0], parent);
        assert!(
            waiting
                .decisions
                .iter()
                .any(|d| d.action == "drop-sign-in-hook-answer")
        );
        absent(&waiting);
    }

    #[test]
    fn sign_in_url_mismatch_kept_nowhere() {
        let (base, c) = hook_part_fixture();
        let complete = |t: &mut Transition, result| {
            requests::complete(
                t,
                &evidence(),
                "h1",
                1,
                requests::Completion::Result { result },
                &c,
            )
            .unwrap();
        };
        let assert_ended = |t: &Transition, rule, cause: &str| {
            let parent = &t.state.invocations[0];
            let part = &t.state.invocations[1];
            assert_eq!(part["state"], "unknown");
            assert!(part.get("hook_input").is_none());
            let part_cause = part["cause"].as_array().unwrap();
            assert_eq!(part_cause.len(), 1);
            assert_eq!(part_cause[0]["ruleId"], "IFC-010");
            assert_eq!(parent["state"], "failed");
            assert_eq!(parent["sign_in"]["phase"], "ended");
            assert_eq!(
                parent["sign_in"]["parts"]
                    .as_array()
                    .unwrap()
                    .last()
                    .unwrap(),
                &json!({"name":"sign-in","outcome":"unknown","invocation":"h1"})
            );
            let diagnostics = t.reply["structuredContent"]["diagnostics"]
                .as_array()
                .unwrap();
            assert_eq!(diagnostics.len(), 1);
            assert_eq!(diagnostics[0]["ruleId"], rule);
            assert!(
                diagnostics[0]["message"]["text"]
                    .as_str()
                    .unwrap()
                    .ends_with(cause)
            );
            assert!(t.state.pending_actions.is_empty());
            assert!(t.state.sign_in_holds.is_empty());
            assert!(t.input_required.is_empty());
            assert!(
                !t.decisions
                    .iter()
                    .any(|d| d.action == "raise-sign-in-action")
            );
            let facts: Vec<_> = t.decisions.iter().map(|d| &d.facts).collect();
            let surfaced = serde_json::to_string(&json!([
                t.reply,
                t.records,
                t.request_replies,
                t.external_intents,
                t.state.records,
                facts
            ]))
            .unwrap();
            for value in [
                "WDJB-MJHT",
                "user_code",
                "example.org/device",
                "opaque-hook-state-0001",
                "Open the device page.",
            ] {
                assert!(!surfaced.contains(value), "{value}");
            }
        };
        let mut device_with_code = url_action();
        device_with_code["inputRequests"]["sign-in"]["params"]["url"] =
            json!("https://example.org/device?user_code=WDJB-MJHT");
        for (asked, answer, check, field, login) in [
            (None, device_with_code, "no query", "query", "device"),
            (
                Some("browser"),
                url_action(),
                "the asked-for login",
                "origin and path",
                "browser",
            ),
        ] {
            let mut t = base.clone();
            if let Some(asked) = asked {
                t.state.invocations[0]["asked_login"] = json!(asked);
            }
            complete(&mut t, answer);
            assert_ended(&t, "IFC-049", &url_match_cause(check, field, Some(login)));
            let refused: Vec<_> = t
                .decisions
                .iter()
                .filter(|d| d.action == "refuse-sign-in-hook-answer")
                .map(|d| &d.facts)
                .collect();
            assert_eq!(
                refused,
                [&json!({
                    "invocation":"g1","hook":"h1","check":check,"field":field,"login":login
                })]
            );
            assert!(!t.decisions.iter().any(|d| d.action == "relay-sign-in-url"));
        }

        let mut matched = base;
        complete(&mut matched, url_action());
        assert_device_relay(&matched, &c);
        let relayed = matched
            .decisions
            .iter()
            .find(|d| d.action == "relay-sign-in-url")
            .unwrap();
        assert_eq!(
            relayed.facts,
            json!({"invocation":"g1","attempt":1,"login":"device","expires":"2026-11-09T13:10:00Z"})
        );
        assert!(
            !matched
                .decisions
                .iter()
                .any(|d| d.action == "refuse-sign-in-hook-answer")
        );
    }

    #[test]
    fn sign_in_hook_not_dispatched_while_retiring() {
        let (mut t, c) = hook_part_fixture();
        let mut environment = c.core_environment.clone();
        let contracts = &mut environment.scopes.get_mut("core").unwrap().contracts;
        contracts.get_mut("type.v1").unwrap()["spec"]["signIn"] =
            json!({"modelAccount":"/account"});
        let account_hook = json!({"kind":"Operation","metadata":{"name":"model-account-hook.v1"},
            "spec":{"outputSchema":{"type":"object","required":["modelAccount"],
                "properties":{"modelAccount":{"type":["string","null"]}}}}});
        contracts.insert("model-account-hook.v1".into(), account_hook.clone());
        let indexes = json!({"core":contracts});
        let object = &mut t.state.objects[1];
        object["type"] = json!(c.qualified("type.v1"));
        object["held"] =
            json!({"environment":environment,"indexes":indexes,"contexts":{},"scope":"core"});
        let mut check = t.state.invocations.pop().unwrap();
        check["id"] = json!("k1");
        check["operation"] = json!(c.qualified("model-account-hook.v1"));
        check["plain"] = json!(false);
        check["contract"] = account_hook;
        check["held_target"] = crate::registration::publication_object(object, &c).unwrap();
        t.state.invocations[0]["sign_in"] = json!({"phase":"account-pending","parts":[]});
        t.state.invocations.push(check);
        t.state.invocations.push(json!({
            "id":"r1","operation":c.qualified("retire.v1"),"state":"in-progress","object":"s1"
        }));
        let outcome = format!("{}outcome", c.meta_prefix);
        let result = json!({"_meta":{outcome:"succeeded"},"content":[],"structuredContent":{"modelAccount":null}});
        requests::complete(
            &mut t,
            &evidence(),
            "k1",
            1,
            requests::Completion::Result { result },
            &c,
        )
        .unwrap();
        assert_eq!(t.state.invocations[0]["state"], "failed");
        let diagnostics = t.reply["structuredContent"]["diagnostics"]
            .as_array()
            .unwrap();
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0]["ruleId"], "PND-003");
        assert!(t.external_intents.is_empty());
        assert!(
            !t.state
                .invocations
                .iter()
                .any(|v| v["operation"] == c.qualified("sign-in-hook.v1"))
        );
    }

    #[test]
    fn sign_in_first_check_ignores_ascii_case() {
        use FirstCheck::{Expected, NoAccount, NotChecked, Other};
        for (outcome, outputs, check) in [
            (
                "succeeded",
                json!({"modelAccount":"PRIMARY-ACCOUNT"}),
                Expected("PRIMARY-ACCOUNT".into()),
            ),
            (
                "succeeded",
                json!({"modelAccount":"primary-account"}),
                Expected("primary-account".into()),
            ),
            ("succeeded", json!({"modelAccount":null}), NoAccount),
            ("succeeded", json!({"modelAccount":"other-account"}), Other),
            (
                "succeeded",
                json!({"modelAccount":"pr\u{0131}mary-account"}),
                Other,
            ),
            ("succeeded", json!({}), NotChecked),
            ("failed", json!({}), NotChecked),
            (
                "unknown",
                json!({"modelAccount":"primary-account"}),
                NotChecked,
            ),
        ] {
            assert_eq!(first_check(outcome, &outputs, "primary-account"), check);
        }
    }

    #[test]
    fn sign_in_success_answers_and_lifts_the_hold() {
        let (_, context) = crate::explain::tests::fixture();
        let time = "2026-11-12T12:00:00Z";
        let evidence = Evidence {
            state_bytes: None,
            time: time.into(),
            ids: vec!["first-action".into()],
            revisions: vec![],
            suffixes: vec![],
        };
        let mut allocation = Allocation {
            evidence: &evidence,
            cursor: 0,
        };
        let object = json!({"id":"s1","name":"s1","kind":"Agent","owner":"f",
            "config":{"account":"primary-account"}});
        let mut state = State {
            objects: vec![
                json!({"id":"r","kind":"Interface","from":context.qualified("root")}),
                object.clone(),
            ],
            records: vec![json!({"type":"invocation-ended","data":{"invocation":"c1"}})],
            ..State::default()
        };
        let action = pending::raise_sign_in(
            &mut state,
            &mut Default::default(),
            &object,
            "primary-account",
            "/account",
            pending::SignInRequest::Invocation {
                invocation: &json!({"id":"c1","operation":"example.org/sign-in-hold#work.v1"}),
                trigger: "lapsed-login",
            },
            &mut allocation,
        )
        .unwrap()
        .unwrap();
        assert_eq!(state.sign_in_holds["s1"], json!({"since":time}));
        let invocation = json!({"id":"g1","caller":"r"});
        let answered_at = "2026-11-12T12:00:01Z";
        let mut answered_state = state.clone();
        let mut expected = action.clone();
        expected["answer"] =
            json!({"value":"signed-in","actor":"r","invocation":"g1","at":answered_at});
        assert_eq!(
            answer_and_lift(
                &mut answered_state,
                &mut Default::default(),
                "s1",
                &invocation,
                answered_at
            ),
            (Some(expected.clone()), true)
        );
        assert_eq!(
            pending::unanswered_sign_in(&answered_state, &object, answered_at),
            None
        );
        assert!(!answered_state.sign_in_holds.contains_key("s1"));
        let id = action["id"].as_str().unwrap();
        assert_eq!(answered_state.pending_actions[id]["raisedBy"], "c1");
        assert_eq!(answered_state.pending_actions[id]["action"], expected);
        let before_repeat = serde_json::to_value(&answered_state).unwrap();
        assert_eq!(
            answer_and_lift(
                &mut answered_state,
                &mut Default::default(),
                "s1",
                &invocation,
                "2026-11-12T12:00:02Z"
            ),
            (None, false)
        );
        assert_eq!(serde_json::to_value(answered_state).unwrap(), before_repeat);

        let expiry = "2026-11-19T12:00:00Z";
        assert_eq!(action["expiry"], expiry);
        assert_eq!(
            answer_and_lift(
                &mut state,
                &mut Default::default(),
                "s1",
                &invocation,
                expiry
            ),
            (None, true)
        );
        let expired = pending::action_named(&state, id, Some(expiry), &context).unwrap();
        assert_eq!(expired["answer"], json!({"value":"expired","at":expiry}));
        assert!(!state.sign_in_holds.contains_key("s1"));
    }

    #[test]
    fn sign_in_undone_while_polling() {
        let time = "2026-11-12T12:00:00Z";
        let running = json!({"type":"running","status":"true"});
        let mut state = State {
            objects: vec![
                json!({"kind":"Agent","id":"s1","status":{"conditions":[running]}}),
                json!({"kind":"Agent","id":"s2"}),
            ],
            ..State::default()
        };
        set_sign_in_undone_false(&mut state.objects[0], "failed", &json!("h1"), time, true);
        assert_eq!(
            state.objects[0]["status"]["conditions"],
            json!([running, {
                "type":"sign-in-undone","status":"false","reason":"sign-out-failed",
                "message":"The sign-out hook ended failed after sign-in.v1's account check, while polling, found an account other than the expected one, so that account may still be signed in. Requests to the object other than the parts of sign-in.v1, of a setup and of its retirement report unavailable under LGN-005 until an account check finds the expected account or none.",
                "lastTransitionTime":time,"source":"urn:uuid:h1"
            }])
        );
        assert_eq!(
            [
                request_is_held_for_sign_in_undone(&state, &json!("s1")),
                request_is_held_for_sign_in_undone(&state, &json!("s2"))
            ],
            [true, false]
        );
        set_sign_in_undone_false(&mut state.objects[1], "unknown", &json!("h2"), time, false);
        let condition = &state.objects[1]["status"]["conditions"][0];
        assert_eq!(condition["reason"], "sign-out-unknown");
        assert_eq!(
            condition["message"],
            "The sign-out hook ended unknown after setup's account check found an account other than the expected one, so that account may still be signed in. Requests to the object other than the parts of sign-in.v1, of a setup and of its retirement report unavailable under LGN-005 until an account check finds the expected account or none."
        );
        let mut t = transition(state.clone());
        assert_eq!(
            undo_ended(
                &mut t,
                &json!("absent"),
                &json!("v1"),
                &json!("h1"),
                "failed",
                time
            ),
            Ok(())
        );
        assert_eq!(t.state, state);
        assert_eq!(t.records, Vec::<Value>::new());
        assert_eq!(t.decisions.len(), 0);
    }

    #[test]
    fn sign_in_wait_ends_unknown_at_its_expiry() {
        let (mut state, context) = fixture();
        let time = "2026-11-18T12:00:00Z";
        let invocation = |id: &str, operation: &str, state: &str| {
            json!({
                "id":id,"attempt":1,"state":state,"operation":context.qualified(operation),
                "object":"agent","target":"agent","caller":"root","sender":"root",
                "conduit":null,"serving":null,"contract":{"spec":{}}
            })
        };
        let wait = |id, state, sign_in| {
            let mut value = invocation(id, "sign-in.v1", state);
            value["sign_in"] = sign_in;
            value["sign_in_wait"] = json!({"attempt":1,"expires":"2026-11-18T12:10:00Z"});
            value
        };
        let part = |id, operation, parent| {
            let mut value = invocation(id, operation, "in-progress");
            value["setup_parent"] = json!(parent);
            value
        };
        let waiting = json!({"phase":"retry-pending","parts":[]});
        let mut h1 = part("h1", "sign-in-hook.v1", "w1");
        h1["hook_input"] = json!({"key":"sign-in","request_state":"opaque-implementation-state"});
        state.invocations.extend([
            wait("w1", "in-progress", waiting.clone()),
            h1,
            wait(
                "w2",
                "in-progress",
                json!({"phase":"poll-pending","poll":"a2"}),
            ),
            part("a2", "model-account-hook.v1", "w2"),
            wait("w3", "failed", waiting),
            wait(
                "w4",
                "in-progress",
                json!({"phase":"undo-pending","undo":{"account":"third-account","hook":"k4"}}),
            ),
            part("k4", "sign-out-hook.v1", "w4"),
        ]);
        state.pending_actions.insert(
            "action".into(),
            json!({
                "action":{"id":"action","kind":"sign-in","subject":[{"id":"agent"}],
                    "evidence":[],"expiry":"2026-11-19T12:00:00Z"},
                "dispatched":null,"raisedBy":"earlier-sign-in"
            }),
        );
        state
            .sign_in_holds
            .insert("agent".into(), json!({"since":time}));
        let make_evidence = |range: std::ops::Range<u32>| {
            let ids: Vec<_> = range
                .map(|n| format!("00000000-0000-4000-8048-b0000000{n:04}"))
                .collect();
            json!({"time":time,"ids":ids})
        };
        let expire = |state: &State, invocation: &str, attempt: u64| {
            let input = serde_json::from_value(json!({
                "kind":"sign-in-wait-ended","invocation":invocation,"attempt":attempt,
                "evidence":make_evidence(1..50)
            }))
            .unwrap();
            crate::step(state, input, &context).unwrap()
        };
        let assert_wait_unaffected = |state: &State, invocation: &str, attempt: u64| {
            let t = expire(state, invocation, attempt);
            assert_eq!(t.reply, json!({"waitEnded":false}));
            assert_eq!(&t.state, state);
            assert_eq!(t.records, Vec::<Value>::new());
            assert_eq!(t.external_intents, Vec::<Value>::new());
            assert_eq!(t.decisions.len(), 1);
            assert_eq!(t.decisions[0].action, "sign-in-wait-ended");
            assert_eq!(
                t.decisions[0].facts,
                json!({"invocation":invocation,"attempt":attempt,"ended":false})
            );
        };
        for (id, attempt) in [("w1", 2), ("w2", 1), ("w4", 1), ("w3", 1), ("absent", 1)] {
            assert_wait_unaffected(&state, id, attempt);
        }
        let expired = expire(&state, "w1", 1);
        let (w1, h1) = (&expired.state.invocations[0], &expired.state.invocations[1]);
        assert_eq!(w1["state"], "unknown");
        assert_eq!(h1["state"], "unknown");
        assert_eq!(w1["cause"].as_array().unwrap().len(), 1);
        assert_eq!(w1["cause"][0]["ruleId"], "LGN-004");
        let text = w1["cause"][0]["message"]["text"].as_str().unwrap();
        assert_eq!(
            [text.ends_with("send sign-in.v1 again to sign in.")],
            [true]
        );
        assert_eq!(h1["cause"].as_array().unwrap().len(), 1);
        assert_eq!(h1["cause"][0]["ruleId"], "LGN-004");
        assert_eq!(h1.get("hook_input"), None);
        assert_eq!(expired.state.invocations[2..], state.invocations[2..]);
        assert_eq!(expired.external_intents, Vec::<Value>::new());
        let ended: Vec<_> = expired
            .records
            .iter()
            .filter(|record| record["type"] == "invocation-ended")
            .map(|record| &record["data"]["invocation"])
            .collect();
        assert_eq!(ended, [&json!("h1"), &json!("w1")]);
        assert_eq!(expired.state.pending_actions, state.pending_actions);
        assert_eq!(expired.state.sign_in_holds, state.sign_in_holds);
        assert_eq!(
            expired.reply["_meta"][format!("{}outcome", context.meta_prefix)],
            "unknown"
        );
        let decision = expired.decisions.last().unwrap();
        assert_eq!(decision.action, "sign-in-wait-ended");
        assert_eq!(
            decision.facts,
            json!({"invocation":"w1","attempt":1,"ended":true})
        );

        assert_wait_unaffected(&expired.state, "w1", 1);
        let late = serde_json::from_value(json!({
            "kind":"respond","invocation":"w1","attempt":1,"evidence":make_evidence(50..100),
            "identity":{"kind":"object","id":"root"},"responses":{"url":{"action":"accept"}},"meta":{}
        })).unwrap();
        let refused = crate::step(&expired.state, late, &context).unwrap();
        assert_eq!(refused.external_intents, Vec::<Value>::new());
        assert_eq!(
            refused.state.invocations.len(),
            expired.state.invocations.len()
        );
        assert_eq!(refused.state.invocations[0]["state"], "unknown");
        assert_eq!(refused.decisions.len(), 1);
        assert_eq!(refused.decisions[0].action, "refuse-input-response");

        let late_poll = Evidence {
            state_bytes: None,
            time: "2026-11-18T12:10:00Z".into(),
            ids: (0..50)
                .map(|n| format!("00000000-0000-4000-8048-b0000001{n:04}"))
                .collect(),
            revisions: vec![],
            suffixes: vec![],
        };
        let mut a = Allocation {
            evidence: &late_poll,
            cursor: 0,
        };
        let mut t = crate::explain::tests::transition(state.clone());
        let a2 = json!({"id":"a2","retained":{"outputs":{"modelAccount":"third-account"}}});
        poll_answered(
            &mut t,
            &mut a,
            &context,
            2,
            &a2,
            "succeeded",
            Some("primary-account"),
        )
        .unwrap();
        assert_eq!(t.external_intents, Vec::<Value>::new());
        assert_eq!(t.state.invocations.len(), state.invocations.len());
        assert_eq!(t.state.invocations[2]["state"], "unknown");
        assert_eq!(t.state.invocations[2]["cause"][0]["ruleId"], "LGN-004");
        assert_eq!(t.state.invocations[2]["sign_in"].get("undo"), None);
        let decision = t.decisions.last().unwrap();
        assert_eq!(decision.action, "sign-in-wait-ended");
        assert_eq!(
            decision.facts,
            json!({"invocation":"w2","attempt":1,"ended":true})
        );
    }

    #[test]
    fn sign_in_late_expected_account_changes_nothing() {
        let (t, c) = late_poll_fixture();
        let result = account_result(&c, "succeeded", json!("PRIMARY-ACCOUNT"));
        let late = complete_poll_at(&t, &c, POLL_EXPIRY, result.clone());
        assert_late_poll_unchanged(&t, &late, LATE_EXPECTED);
        let action = &t.state.invocations[0]["sign_in"]["raised"];
        assert_eq!(late.reply["_meta"]["test/pendingAction"], json!([action]));

        let early = complete_poll_at(&t, &c, BEFORE_POLL_EXPIRY, result);
        assert_eq!(early.state.invocations[0]["state"], "succeeded");
        assert_eq!(early.reply["_meta"]["test/outcome"], "succeeded");
    }

    #[test]
    fn sign_in_late_no_account_changes_nothing() {
        let (mut t, c) = late_poll_fixture();
        let restriction = json!({"requirement":c.qualified("bound.v1"),"arguments":{}});
        t.state.invocations[1]["filters"] = json!([restriction]);
        let completed = [
            account_result(&c, "succeeded", Value::Null),
            account_result(&c, "succeeded", json!("FIRST-ACCOUNT")),
            account_result(&c, "failed", Value::Null),
            account_result(&c, "unknown", Value::Null),
            json!({"_meta":{"test/reason":"unavailable","test/restriction":restriction},
                "isError":true,"content":[]}),
        ]
        .map(|result| complete_poll_at(&t, &c, POLL_EXPIRY, result));
        assert_eq!(
            completed
                .each_ref()
                .map(|late| late.state.invocations[0]["state"].as_str().unwrap()),
            ["unknown"; 5],
            "null, first account, failed, unknown, unavailable"
        );
        assert_eq!(
            completed[4].state.invocations[0]["sign_in"]["parts"][0]["outcome"],
            "unavailable"
        );
        for late in &completed[..2] {
            assert_late_poll_unchanged(&t, late, LATE_WITHOUT_EXPECTED);
        }
        for (late, outcome) in completed[2..]
            .iter()
            .zip(["failed", "unknown", "unavailable"])
        {
            assert_late_poll_unchanged(
                &t,
                late,
                &format!("{LATE_WITHOUT_EXPECTED} The account check itself ended {outcome}."),
            );
        }

        // A late failure reporting a lapsed login cannot raise the first action either.
        t.state.pending_actions.clear();
        t.state.sign_in_holds.clear();
        t.state.invocations[0]["sign_in"]
            .as_object_mut()
            .unwrap()
            .remove("raised");
        let mut result = account_result(&c, "failed", Value::Null);
        result["structuredContent"]["diagnostics"] = json!([{"ruleId":"LGN-003","level":"error"}]);
        let late = complete_poll_at(&t, &c, POLL_EXPIRY, result);
        assert_late_poll_unchanged(
            &t,
            &late,
            &format!("{LATE_WITHOUT_EXPECTED} The account check itself ended failed."),
        );
    }

    #[test]
    fn sign_in_expired_poll_does_not_repair_parameters() {
        let (t, c) = late_poll_fixture();
        let completion = requests::Completion::ProtocolError {
            code: -32020,
            data: Value::Null,
        };
        let late = complete_poll_with(&t, &c, POLL_EXPIRY, completion.clone());
        assert_late_poll_unchanged(
            &t,
            &late,
            &format!("{LATE_WITHOUT_EXPECTED} The account check itself ended unknown."),
        );

        let early = complete_poll_with(&t, &c, BEFORE_POLL_EXPIRY, completion);
        assert_eq!(early.state.invocations[0]["state"], "in-progress");
        assert_eq!(early.external_intents.len(), 1);
        assert_eq!(early.external_intents[0]["kind"], "refresh-tools-and-call");
    }

    #[test]
    fn sign_in_expired_poll_discovery_does_not_dispatch() {
        let (mut t, c) = late_poll_fixture();
        let account_hook = c.qualified("model-account-hook.v1");
        let poll = &mut t.state.invocations[1];
        poll["discovery"] = json!("pending");
        poll["implementation"] = json!({"source":"project","item":{
            "plain":true,"keyed":[account_hook],"tools":{&account_hook:"account"}
        }});
        let completion = requests::advertised_extension(&c);
        let late = complete_poll_with(&t, &c, POLL_EXPIRY, completion.clone());
        assert_late_poll_unchanged(
            &t,
            &late,
            &format!("{LATE_WITHOUT_EXPECTED} The account check itself ended unknown."),
        );

        let early = complete_poll_with(&t, &c, BEFORE_POLL_EXPIRY, completion);
        assert_eq!(early.state.invocations[0]["state"], "in-progress");
        assert_eq!(early.external_intents.len(), 1);
        assert_eq!(early.external_intents[0]["call"]["method"], "tools/call");
    }

    #[test]
    fn sign_in_expired_poll_preserves_retirement() {
        let (mut t, c) = late_poll_fixture();
        let object = t.state.objects[1].clone();
        let action = pending::void_sign_in(
            &mut t.state,
            &mut t.feed,
            &object,
            BEFORE_POLL_EXPIRY,
            &json!({"id":"retirement","caller":"r"}),
        )
        .unwrap();
        assert_eq!(action["answer"]["value"], "void");
        t.state.objects[1]["state"] = json!("retired");
        t.state.objects[1]["retirement"] = json!("retirement");

        let result = account_result(&c, "succeeded", json!("PRIMARY-ACCOUNT"));
        let late = complete_poll_at(&t, &c, POLL_EXPIRY, result.clone());
        assert_late_poll_unchanged(&t, &late, LATE_EXPECTED);
        assert_eq!(late.state.objects[1], t.state.objects[1]);

        let late_other = complete_poll_at(
            &t,
            &c,
            POLL_EXPIRY,
            account_result(&c, "succeeded", json!("third-account")),
        );
        assert_late_poll_unchanged(&t, &late_other, WAIT_ENDED);
        assert_eq!(late_other.state.objects[1], t.state.objects[1]);

        let early = complete_poll_at(&t, &c, BEFORE_POLL_EXPIRY, result);
        assert_eq!(early.state.invocations[0]["state"], "failed");
        assert_eq!(early.state.invocations[0]["cause"][0]["ruleId"], "PND-003");
    }

    const POLL_EXPIRY: &str = "2026-11-09T13:10:00Z";
    const BEFORE_POLL_EXPIRY: &str = "2026-11-09T13:09:59Z";

    fn late_poll_fixture() -> (Transition, Context) {
        let (mut t, c) = account_part_fixture();
        t.state.started = true;
        let evidence = unused_evidence(&t);
        let mut allocation = Allocation {
            evidence: &evidence,
            cursor: 0,
        };
        let object = t.state.objects[1].clone();
        let invocation = t.state.invocations[0].clone();
        let action = pending::raise_sign_in(
            &mut t.state,
            &mut t.feed,
            &object,
            "primary-account",
            "/account",
            pending::SignInRequest::SignIn {
                invocation: &invocation,
            },
            &mut allocation,
        )
        .unwrap()
        .unwrap();
        t.state.invocations[0]["sign_in"] = json!({
            "phase":"poll-pending","poll":"k1","first_account":"first-account","parts":[],
            "raised":action["id"]
        });
        t.state.invocations[0]["sign_in_wait"] = json!({
            "attempt":1,"expires":POLL_EXPIRY,"login":"device","url":"https://example.org/device",
            "plain":true
        });
        set_sign_in_undone_false(
            &mut t.state.objects[1],
            "failed",
            &json!("undo"),
            &evidence.time,
            false,
        );
        (t, c)
    }

    fn complete_poll_at(t: &Transition, c: &Context, time: &str, result: Value) -> Transition {
        complete_poll_with(t, c, time, requests::Completion::Result { result })
    }

    fn complete_poll_with(
        t: &Transition,
        c: &Context,
        time: &str,
        completion: requests::Completion,
    ) -> Transition {
        let mut completed = transition(t.state.clone());
        let mut evidence = unused_evidence(&completed);
        evidence.time = time.into();
        requests::complete(&mut completed, &evidence, "k1", 1, completion, c).unwrap();
        completed
    }

    fn assert_late_poll_unchanged(before: &Transition, late: &Transition, cause: &str) {
        assert_eq!(late.state.invocations[0]["state"], "unknown");
        assert_eq!(late.reply["_meta"]["test/outcome"], "unknown");
        let diagnostics = late.reply["structuredContent"]["diagnostics"]
            .as_array()
            .unwrap();
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0]["ruleId"], "LGN-004");
        let text = diagnostics[0]["message"]["text"].as_str().unwrap();
        assert!(text.ends_with(cause), "{text}");
        assert!(late.input_required.is_empty());
        assert!(late.external_intents.is_empty());
        assert_eq!(late.state.pending_actions, before.state.pending_actions);
        assert_eq!(late.state.sign_in_holds, before.state.sign_in_holds);
        assert_eq!(
            late.state.objects[1]["status"]["conditions"],
            before.state.objects[1]["status"]["conditions"]
        );
    }

    #[test]
    fn sign_in_late_other_account_holds_object() {
        let (mut t, c) = account_part_fixture();
        t.state.started = true;
        let expires = "2026-11-09T13:10:00Z";
        t.state.invocations[0]["sign_in"] = json!({
            "phase":"poll-pending","poll":"k1","first_account":"first-account","parts":[]
        });
        t.state.invocations[0]["sign_in_wait"] = json!({
            "attempt":1,"expires":expires,"login":"device","url":"https://example.org/device",
            "plain":true
        });

        let work = c.qualified("work.v1");
        let object = &mut t.state.objects[1];
        let ty = object["type"]
            .as_str()
            .unwrap()
            .split_once('#')
            .unwrap()
            .1
            .to_owned();
        let held = &mut object["held"];
        for contracts in ["environment", "indexes"] {
            let scope = if contracts == "environment" {
                &mut held[contracts]["scopes"]["core"]["contracts"]
            } else {
                &mut held[contracts]["core"]
            };
            scope["work.v1"] = json!({"kind":"Operation","metadata":{"name":"work.v1"},
                "spec":{"inputSchema":{"type":"object"},"startsModelWork":true}});
            scope[&ty]["spec"]["offers"] = json!(["#capability.v1"]);
            scope["capability.v1"] = json!({"kind":"Capability","spec":{"operations":[work]}});
        }
        object["state"] = json!("ready");
        object["resolved_implementations"][&work] =
            json!({"source":"project","item":{"command":["test"]}});
        t.state.objects.push(json!({
            "id":"management","kind":"Resource","from":c.qualified("management")
        }));
        t.state.objects.push(json!({
            "kind":"Conduit","id":"r-s1","local_name":"signed","consumer":"r","target":"s1",
            "state":"ready","open":true,"protocol":"mcp","operations":[work]
        }));

        let complete_poll = |account| {
            let mut completed = transition(t.state.clone());
            let mut evidence = unused_evidence(&completed);
            evidence.time = expires.into();
            requests::complete(
                &mut completed,
                &evidence,
                "k1",
                1,
                requests::Completion::Result {
                    result: account_result(&c, "succeeded", json!(account)),
                },
                &c,
            )
            .unwrap();
            completed
        };
        let same = complete_poll("FIRST-ACCOUNT");
        assert_eq!(same.state.invocations[0]["state"], "unknown");
        assert!(undone_condition(&same.state.objects[1]).is_none());
        assert!(same.external_intents.is_empty());

        let late = complete_poll("third-account");
        let invocation = &late.state.invocations[0];
        assert_eq!(invocation["state"], "unknown");
        assert_eq!(invocation["cause"][0]["ruleId"], "LGN-004");
        assert!(late.external_intents.is_empty());
        assert_eq!(late.state.pending_actions, t.state.pending_actions);
        assert_eq!(late.state.sign_in_holds, t.state.sign_in_holds);
        let condition = undone_condition(&late.state.objects[1]).expect("missing sign-in-undone");
        let condition = &late.state.objects[1]["status"]["conditions"][condition];
        assert_eq!(condition["status"], "false");
        assert_eq!(condition["reason"], "check-after-wait");

        let mut evidence = unused_evidence(&late);
        evidence.time = "2026-11-09T13:10:01Z".into();
        let request = serde_json::from_value(json!({
            "identity":{"kind":"object","id":"r"},"tool":"signed.work.v1","arguments":{}
        }))
        .unwrap();
        let input = crate::Input::Invoke {
            evidence,
            request,
            key: None,
            archive: None,
        };
        let held = crate::step(&late.state, input, &c).unwrap();
        assert_eq!(held.reply["_meta"]["test/reason"], "unavailable");
        let diagnostic = &held.reply["structuredContent"]["diagnostics"][0];
        assert_eq!(diagnostic["ruleId"], "LGN-005");
        let text = diagnostic["message"]["text"].as_str().unwrap();
        assert!(text.contains("sign-in-undone is false"));
        assert!(!text.contains("sign-out"));
        assert!(held.external_intents.is_empty());
    }

    #[test]
    fn sign_in_undone_condition_and_hold() {
        let time = "2026-11-12T12:00:00Z";
        let later = "2026-11-12T12:00:01Z";
        let checked = "2026-11-12T12:00:02Z";
        let running = json!({"type":"running","status":"true"});
        let mut state = State {
            objects: vec![
                json!({"kind":"Agent","id":"s1","status":{"conditions":[running]}}),
                json!({"kind":"Agent","id":"s2"}),
                json!({"kind":"Resource","id":"x1"}),
                json!({"kind":"Agent","id":"t1","spec":{}}),
            ],
            ..State::default()
        };
        set_sign_in_undone_false(&mut state.objects[0], "failed", &json!("h1"), time, false);
        assert_eq!(
            state.objects[0]["status"]["conditions"],
            json!([running,{
                "type":"sign-in-undone","status":"false","reason":"sign-out-failed",
                "message":"The sign-out hook ended failed after setup's account check found an account other than the expected one, so that account may still be signed in. Requests to the object other than the parts of sign-in.v1, of a setup and of its retirement report unavailable under LGN-005 until an account check finds the expected account or none.",
                "lastTransitionTime":time,"source":"urn:uuid:h1"
            }])
        );
        let held = |state: &State, id: &str| request_is_held_for_sign_in_undone(state, &json!(id));
        assert_eq!([held(&state, "s1"), held(&state, "s2")], [true, false]);
        set_sign_in_undone_false(&mut state.objects[0], "unknown", &json!("h2"), later, false);
        let unknown = state.objects[0]["status"]["conditions"][1].clone();
        assert_eq!(unknown["reason"], "sign-out-unknown");
        assert_eq!(unknown["source"], "urn:uuid:h2");
        assert_eq!(unknown["lastTransitionTime"], time);
        assert_eq!(state.objects[0].get("past_conditions"), None);
        state.objects[2]["status"]["conditions"] = json!([unknown]);
        state.objects[3]["status"]["conditions"] = json!([unknown]);
        assert_eq!([held(&state, "x1"), held(&state, "t1")], [true, false]);
        assert_eq!(
            [clear_sign_in_undone(
                &mut state.objects[0],
                checked,
                "setup"
            )],
            [true]
        );
        assert_eq!(
            state.objects[0]["status"]["conditions"][1],
            json!({"type":"sign-in-undone","status":"true","reason":"account-checked",
                "message":"An account check within setup found the expected account or none.",
                "lastTransitionTime":checked,"source":"urn:uuid:h2"})
        );
        assert_eq!(
            state.objects[0]["past_conditions"],
            json!([{"condition":unknown,"endedAt":checked}])
        );
        let cleared = state.objects[0].clone();
        assert_eq!(
            [
                held(&state, "s1"),
                clear_sign_in_undone(&mut state.objects[0], "2026-11-12T12:00:03Z", "setup"),
                clear_sign_in_undone(&mut state.objects[1], checked, "setup"),
            ],
            [false, false, false]
        );
        assert_eq!(state.objects[0], cleared);
        assert_eq!(state.objects[1].get("status"), None);
    }

    #[test]
    fn held_requests_by_family_and_model_work() {
        let held_agent = json!({"kind":"Agent","id":"s1"});
        let other_agent = json!({"kind":"Agent","id":"s2"});
        let resource = json!({"kind":"Resource","id":"x1"});
        let template = json!({"kind":"Agent","id":"t1","spec":{}});
        let hold = json!({"since":"2026-11-12T12:00:00Z"});
        let state = State {
            objects: vec![
                held_agent.clone(),
                other_agent.clone(),
                resource.clone(),
                template.clone(),
            ],
            sign_in_holds: [
                ("s1".into(), hold.clone()),
                ("x1".into(), hold.clone()),
                ("t1".into(), hold),
            ]
            .into(),
            ..State::default()
        };
        let model = json!({"spec":{"startsModelWork":true}});
        let plain = json!({"spec":{"effect":"A fixture effect."}});
        assert_eq!(
            [
                request_is_held(&state, &held_agent, &model),
                request_is_held(&state, &held_agent, &plain),
                request_is_held(&state, &resource, &plain),
                request_is_held(&state, &resource, &model),
                request_is_held(&state, &other_agent, &model),
                request_is_held(&state, &template, &model),
            ],
            [true, false, true, true, false, false]
        );
    }

    #[test]
    fn sign_in_login_refused_for_a_plain_hook() {
        let (_, context) = crate::explain::tests::fixture();
        let hook = context.qualified("sign-in-hook.v1");
        let route = json!({"tool":"group.sign-in.v1"});
        let names = ["browser".to_owned(), "device".to_owned()];
        let check = |item, login: Option<Value>| {
            let mut request = json!({
                "identity":{"kind":"object","id":"r"},
                "tool":route["tool"],
                "arguments":{"object":{"kind":"Agent","name":"signed"}},
                "clientCapabilities":{"elicitation":{"url":{}}}
            });
            if let Some(login) = login {
                request["signInLogin"] = login;
            }
            let object = json!({
                "kind":"Agent","name":"signed",
                "resolved_implementations":{&hook:{"item":item}}
            });
            request_member_refusal(
                &route,
                &object,
                &serde_json::from_value(request).unwrap(),
                &names,
                &context,
            )
            .map(|r| (r.reason, r.rule, r.diagnostics.unwrap()))
        };
        let plain = json!({"plain":true,"tools":{}});
        for (name, text) in [
            (
                "browser",
                r#"group.sign-in.v1 reports invalid under LGN-004 for Agent/signed: signInLogin asks for the login "browser", but the object's sign-in-hook.v1 is a plain hook, its implementation item marked plain and not listing sign-in-hook.v1 under keyed (PKG-020), which gets no login name (IFC-007); send the request again without signInLogin, and the hook chooses among the stated logins "browser", "device"."#,
            ),
            (
                "phone",
                r#"group.sign-in.v1 reports invalid under LGN-004 for Agent/signed: signInLogin asks for the login "phone", which the object's Type does not state; its stated logins are "browser", "device"."#,
            ),
        ] {
            assert_eq!(
                check(plain.clone(), Some(json!({"name":name}))),
                Some((
                    "invalid",
                    "LGN-004".to_owned(),
                    json!([{"ruleId":"LGN-004","level":"error","message":{"text":text}}])
                ))
            );
        }
        assert_eq!(check(plain, None), None);
        assert_eq!(
            check(
                json!({"plain":true,"tools":{},"keyed":[hook]}),
                Some(json!({"name":"browser"}))
            ),
            None
        );
        assert_eq!(
            check(json!({"command":["x"]}), Some(json!({"name":"device"}))),
            None
        );
    }

    #[test]
    fn sign_in_request_member_refusals() {
        let (_, context) = crate::explain::tests::fixture();
        let route = json!({
            "tool":"group.sign-in.v1",
            "operation":context.qualified("sign-in.v1"),
            "caller":"r",
            "arguments":{"object":{"kind":"Agent","name":"agent-template"}}
        });
        let names = ["browser".to_owned(), "device".to_owned()];
        let url = json!({"elicitation":{"url":{}}});
        let returned = json!({
            "value":"http://127.0.0.1:49152/callback?code=not-a-code&state=not-a-state",
            "via":"paste"
        });
        let request = |members: Value| {
            let mut request = json!({
                "identity":{"kind":"object","id":"r"},
                "tool":route["tool"],
                "arguments":route["arguments"]
            });
            request
                .as_object_mut()
                .unwrap()
                .extend(members.as_object().unwrap().clone());
            serde_json::from_value::<AccessRequest>(request).unwrap()
        };
        let assert_diagnostic = |actual: Rejection, rule: &str, text: &str| {
            assert_eq!(actual.reason, "invalid");
            assert_eq!(actual.rule, rule);
            let diagnostics = actual.diagnostics.unwrap();
            assert_eq!(
                diagnostics,
                json!([{"ruleId":rule,"level":"error","message":{"text":text}}])
            );
            diagnostics
        };
        let missing_text = r#"group.sign-in.v1 reports invalid under IFC-049 for Agent/agent-template: the request does not declare URL elicitation in its client capabilities, and sign-in.v1 relays a login only by URL elicitation; send it again with {"elicitation": {"url": {}}} in io.modelcontextprotocol/clientCapabilities."#;
        let return_text = format!(
            "group.sign-in.v1 reports invalid under PND-013 for Agent/agent-template: the request carries {}signInReturn on a first sign-in.v1 request, which takes no return; a return travels only on a retry of sign-in.v1 in the invocation its requestState binds.",
            context.meta_prefix
        );
        let unknown_login_text = |asked| {
            format!(
                r#"group.sign-in.v1 reports invalid under LGN-004 for Agent/agent-template: signInLogin asks for the login "{asked}", which the object's Type does not state; its stated logins are "browser", "device"."#
            )
        };
        let malformed_login_text = r#"group.sign-in.v1 reports invalid under LGN-004 for Agent/agent-template: signInLogin must hold the name of one login the object's Type states; its stated logins are "browser", "device"."#;
        let object = &route["arguments"]["object"];
        let check = |members: Value| {
            request_member_refusal(&route, object, &request(members), &names, &context)
        };
        for (members, rule, text) in [
            (json!({}), "IFC-049", missing_text),
            (
                json!({"clientCapabilities":{"elicitation":{}}}),
                "IFC-049",
                missing_text,
            ),
            (
                json!({"clientCapabilities":{"elicitation":{"url":true}}}),
                "IFC-049",
                missing_text,
            ),
            (
                json!({"clientCapabilities":url,"signInReturn":returned}),
                "PND-013",
                &return_text,
            ),
            (
                json!({"clientCapabilities":url,"signInLogin":{"name":"phone"}}),
                "LGN-004",
                &unknown_login_text("phone"),
            ),
            (
                json!({"clientCapabilities":url,"signInLogin":"browser"}),
                "LGN-004",
                malformed_login_text,
            ),
            (
                json!({"clientCapabilities":url,"signInLogin":{"name":"BROWSER"}}),
                "LGN-004",
                &unknown_login_text("BROWSER"),
            ),
            (
                json!({"signInReturn":returned,"signInLogin":{"name":"phone"}}),
                "IFC-049",
                missing_text,
            ),
            (
                json!({"clientCapabilities":url,"signInReturn":returned,"signInLogin":{"name":"phone"}}),
                "PND-013",
                &return_text,
            ),
        ] {
            let diagnostics = assert_diagnostic(check(members).unwrap(), rule, text).to_string();
            if rule == "PND-013" {
                assert!(!diagnostics.contains("not-a-code"));
                assert!(!diagnostics.contains("not-a-state"));
            }
        }
        for members in [
            json!({"clientCapabilities":url}),
            json!({"clientCapabilities":url,"signInReturn":null}),
            json!({"clientCapabilities":url,"signInLogin":{"name":"browser"}}),
            json!({"clientCapabilities":url,"signInLogin":{"name":"device"}}),
        ] {
            assert!(check(members).is_none());
        }
        let state = State {
            objects: vec![
                json!({"id":"r","kind":"Interface","from":context.qualified("root")}),
                json!({"id":"f","name":"f","kind":"Fleet"}),
                json!({
                    "id":"t","name":"agent-template","kind":"Agent","revision":"t1",
                    "metadata":{"name":"agent-template"},
                    "spec":{"type":"#signed-agent.v1"},"resolved_implementations":{},
                    "held":{},"packages":[]
                }),
            ],
            ..State::default()
        };
        let actual = preflight(
            &state,
            &route,
            &request(json!({"clientCapabilities":url,"signInLogin":{"name":"phone"}})),
            "2026-11-12T12:00:00Z",
            &context,
        )
        .unwrap()
        .unwrap();
        assert_diagnostic(
            actual,
            "LGN-004",
            "group.sign-in.v1 reports invalid under LGN-004 for Agent/agent-template: the object's Type states no signIn, so it has no expected account to sign in to.",
        );
    }

    #[test]
    fn sign_in_refusals_before_dispatch() {
        let (_, context) = crate::explain::tests::fixture();
        let time = "2026-11-12T12:00:00Z";
        let agent = json!({"id":"s1","name":"signed","kind":"Agent","owner":"f"});
        let mut state = State {
            objects: vec![
                json!({"id":"r","kind":"Interface","from":context.qualified("root")}),
                json!({"id":"v","kind":"Interface"}),
                json!({"id":"w","kind":"Interface"}),
                json!({"id":"management","kind":"Resource","from":context.qualified("management")}),
                json!({"id":"f","name":"f","kind":"Fleet"}),
                agent.clone(),
                json!({"id":"s2","kind":"Agent","owner":"f"}),
                json!({"id":"scope","kind":"Conduit","consumer":"v","target":"f",
                    "open":true,"state":"ready","protocol":"mcp","operations":[context.qualified("inspect.v1")]}),
            ],
            ..State::default()
        };
        let route = |caller| {
            json!({"tool":"group.sign-in.v1","caller":caller,
            "operation":context.qualified("sign-in.v1"),
            "arguments":{"object":{"kind":"Agent","name":"signed"}}})
        };
        let request: AccessRequest = serde_json::from_value(json!({
            "identity":{"kind":"object","id":"r"},
            "tool":"group.sign-in.v1",
            "arguments":{"object":{"kind":"Agent","name":"signed"}},
            "clientCapabilities":{"elicitation":{"url":{}}}
        }))
        .unwrap();
        let assert_refusal = |actual: Option<Rejection>, reason: &str, cause: &str| {
            let actual = actual.unwrap();
            assert_eq!(actual.reason, reason);
            assert_eq!(actual.rule, "LGN-004");
            assert_eq!(
                actual.diagnostics,
                Some(json!([{
                    "ruleId":"LGN-004","level":"error",
                    "message":{"text":format!("group.sign-in.v1 reports {reason} under LGN-004 for Agent/signed: {cause}")}
                }]))
            );
        };
        let no_sign_in =
            "the object's Type states no signIn, so it has no expected account to sign in to.";
        let not_string = "the object's expected account, at its Type's account pointer /account, is not a string.";
        assert_refusal(
            preflight(&state, &route("r"), &request, time, &context).unwrap(),
            "invalid",
            no_sign_in,
        );
        let through = |caller: &'static str, target: &'static str| {
            let mut route = route(caller);
            route["consumer"] = json!(caller);
            route["target"] = json!(target);
            route["arguments"]["expectedId"] = json!("stale");
            route
        };
        state
            .objects
            .push(json!({"id":"f2","name":"f2","kind":"Fleet"}));
        assert_refusal(
            preflight(&state, &through("v", "f"), &request, time, &context).unwrap(),
            "invalid",
            no_sign_in,
        );
        for (caller, target) in [("w", "f2"), ("v", "f2"), ("s2", "f")] {
            assert!(preflight(&state, &through(caller, target), &request, time, &context).is_err());
        }
        state.objects.extend([
            json!({"id":"p","name":"p","kind":"Pool"}),
            json!({"id":"x","name":"x","kind":"Resource","owner":"p"}),
        ]);
        let mut resource = through("v", "p");
        resource["arguments"]["object"] = json!({"kind":"Resource","name":"x"});
        assert!(preflight(&state, &resource, &request, time, &context).is_err());
        let check = |state: &State, caller, expected| {
            refusal(
                state,
                &route(caller),
                &agent,
                time,
                expected,
                &request,
                &[],
                &context,
            )
            .unwrap()
        };
        let unset = || ExpectedAccount::NotString {
            pointer: "/account".into(),
        };
        let set = || ExpectedAccount::Set {
            pointer: "/account".into(),
            account: "primary-account",
        };
        assert_refusal(check(&state, "r", unset()), "invalid", not_string);
        assert!(check(&state, "r", set()).is_none());

        for id in ["s1", "stale"] {
            let mut pinned = route("r");
            pinned["arguments"]["expectedId"] = json!(id);
            let result = refusal(
                &state,
                &pinned,
                &agent,
                time,
                set(),
                &request,
                &[],
                &context,
            )
            .unwrap();
            assert_eq!(
                result.map(|r| (r.reason, r.rule)),
                (id != "s1").then_some(("conflict", "LIF-048".into()))
            );
        }

        let in_progress = |op| {
            json!({"id":"earlier","operation":context.qualified(op),
            "object":"s1","state":"in-progress"})
        };
        let busy = |what| {
            format!(
                "the object's earlier {what} has been dispatched and has not ended; send sign-in.v1 again once it ends."
            )
        };
        for (op, what) in [
            ("set-up.v1", "setup"),
            ("retire.v1", "retirement"),
            ("sign-in.v1", "sign-in.v1"),
        ] {
            state.invocations = vec![in_progress(op)];
            assert_refusal(check(&state, "r", set()), "conflict", &busy(what));
        }
        state.invocations = vec![in_progress("set-up.v1")];
        assert_refusal(
            check(&state, "r", ExpectedAccount::NoSignIn),
            "invalid",
            no_sign_in,
        );
        assert_refusal(check(&state, "r", unset()), "invalid", not_string);
        state.pending_actions.insert(
            "action-id".into(),
            json!({
                "action":{"id":"action-id","kind":"sign-in","subject":[{"id":"s1"}],
                    "evidence":[],"expiry":"2026-11-19T12:00:00Z"},
                "dispatched":null,"raisedBy":"call-id"
            }),
        );
        let setup_busy = busy("setup");
        let with_action = format!("{setup_busy} Its pending sign-in action is action-id.");
        for caller in ["r", "v"] {
            assert_refusal(check(&state, caller, set()), "conflict", &with_action);
        }
        assert_refusal(check(&state, "w", set()), "conflict", &setup_busy);
        state.pending_actions.get_mut("action-id").unwrap()["action"]["expiry"] = json!(time);
        assert_refusal(check(&state, "r", set()), "conflict", &setup_busy);
    }

    #[test]
    fn sign_in_fixed_port_refusal() {
        let logins = [
            json!({"name":"browser","return":"redirect",
                "redirect":{"host":"127.0.0.1","ports":[8400,8401],"path":"/callback"}}),
            json!({"name":"device","return":"device"}),
            json!({"name":"any-port","return":"redirect",
                "redirect":{"host":"127.0.0.1","ports":"any","path":"/cb"}}),
            json!({"name":"pasted","return":"page","page":"https://example.org/code"}),
            json!({"name":"second","return":"redirect",
                "redirect":{"host":"localhost","ports":[8402,8401],"path":"/other"}}),
        ];
        let all = BTreeSet::from([8400, 8401, 8402]);
        let browser = BTreeSet::from([8400, 8401]);
        let second = BTreeSet::from([8401, 8402]);
        let empty = BTreeSet::new();
        assert_eq!(may_start_fixed_ports(&logins, None), all);
        assert_eq!(may_start_fixed_ports(&logins, Some("browser")), browser);
        assert_eq!(may_start_fixed_ports(&logins, Some("second")), second);
        for name in ["device", "any-port", "pasted", "phone"] {
            assert_eq!(may_start_fixed_ports(&logins, Some(name)), empty);
        }
        assert_eq!(may_start_fixed_ports(&[], None), empty);
        let mut decimal_ports = logins[0].clone();
        decimal_ports["redirect"]["ports"] = json!([8400.0, 8401.0]);
        assert_eq!(may_start_fixed_ports(&[decimal_ports], None), browser);

        let (_, context) = crate::explain::tests::fixture();
        let time = "2026-11-12T12:00:00Z";
        let expiry = "2026-11-19T12:00:00Z";
        let agent = json!({"id":"s1","name":"signed","kind":"Agent","owner":"f"});
        let mut state = State {
            objects: vec![
                json!({"id":"r","kind":"Interface","from":context.qualified("root")}),
                json!({"id":"v","kind":"Interface"}),
                json!({"id":"w","kind":"Interface"}),
                json!({"id":"management","kind":"Resource","from":context.qualified("management")}),
                json!({"id":"f","name":"f","kind":"Fleet"}),
                agent.clone(),
                json!({"id":"s2","kind":"Agent","owner":"f"}),
                json!({"id":"scope","kind":"Conduit","consumer":"v","target":"f",
                    "open":true,"state":"ready","protocol":"mcp","operations":[context.qualified("inspect.v1")]}),
            ],
            ..State::default()
        };
        state.pending_actions.insert(
            "action-id".into(),
            json!({
                "action":{"id":"action-id","kind":"sign-in","subject":[{"id":"s2"}],
                    "evidence":[],"expiry":expiry},
                "dispatched":null,"raisedBy":"call-id"
            }),
        );
        let check = |caller, time, own: &BTreeSet<u64>, others: &[(Value, BTreeSet<u64>)]| {
            let route = json!({"tool":"group.sign-in.v1","caller":caller});
            fixed_port_refusal(&state, &route, &agent, own, others, time, &context).unwrap()
        };
        let assert_unavailable = |actual: Option<Rejection>, ports, visible| {
            let actual = actual.unwrap();
            assert_eq!(actual.reason, "unavailable");
            assert_eq!(actual.rule, "LGN-004");
            let mut text = format!(
                "group.sign-in.v1 reports unavailable under LGN-004 for Agent/signed: another sign-in.v1 in progress may start a login on the fixed {ports}, which a login this request may start also states, and one fixed port serves one login at a time; send sign-in.v1 again once that sign-in ends."
            );
            if visible {
                text.push_str(" The other object's pending sign-in action is action-id.");
            } else {
                assert!(
                    !actual
                        .diagnostics
                        .as_ref()
                        .unwrap()
                        .to_string()
                        .contains("action-id")
                );
            }
            assert_eq!(
                actual.diagnostics,
                Some(json!([{"ruleId":"LGN-004","level":"error","message":{"text":text}}]))
            );
        };
        let others = [(json!("s2"), second.clone())];
        for caller in ["r", "v"] {
            assert_unavailable(check(caller, time, &browser, &others), "port 8401", true);
        }
        assert_unavailable(check("w", time, &browser, &others), "port 8401", false);
        assert_unavailable(check("r", expiry, &browser, &others), "port 8401", false);
        assert_unavailable(
            check(
                "w",
                time,
                &all,
                &[(json!("s1"), empty.clone()), (json!("s2"), second.clone())],
            ),
            "ports 8401, 8402",
            false,
        );
        assert_unavailable(
            check(
                "w",
                time,
                &browser,
                &[
                    (json!("s1"), BTreeSet::from([8400])),
                    (json!("s2"), second.clone()),
                ],
            ),
            "port 8400",
            false,
        );
        assert!(check("r", time, &BTreeSet::from([8400]), &others).is_none());
        assert!(check("r", time, &empty, &others).is_none());
        assert!(check("r", time, &browser, &[]).is_none());
    }
}
