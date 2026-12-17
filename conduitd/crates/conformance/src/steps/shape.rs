//! Case messages use named maps. Serde also accepts positional structures
//! and can ignore fields on tagged unit variants, even with deny_unknown_fields.
use super::*;

fn tagged(value: &Value, path: &'static str, fieldless: &[&'static str]) -> Checked<()> {
    let rule = if path.ends_with("/identity") {
        "identity-map"
    } else {
        "tagged-map"
    };
    let tag = value["kind"]
        .as_str()
        .ok_or_else(|| problem(rule, path, "supply a map containing kind"))?;
    if let Some(&variant) = fieldless.iter().find(|v| **v == tag)
        && let Some(extra) = value.as_object().unwrap().keys().find(|k| *k != "kind")
    {
        return Err(Diagnostic::new(
            rule,
            &format!("{path}/{}", token(extra)),
            Kind::Extra(variant),
        ));
    }
    Ok(())
}

fn identity(value: &Value, path: &'static str) -> Checked<()> {
    tagged(value, path, &["none", "unreadable"])?;
    let client = &value["client"];
    if !client.is_null() {
        let field = format!("{path}/client");
        if !client.is_object() {
            return Err(problem(
                "identity-client",
                &field,
                "supply a map containing only the strings id and name",
            ));
        }
        serde_json::from_value::<conduit_controller::access::Client>(client.clone())
            .map_err(|e| sanitize(&field, Fault::Client(e.classify())))?;
    }
    serde_json::from_value::<conduit_controller::access::Identity>(value.clone())
        .map(|_| ())
        .map_err(|e| sanitize(path, Fault::Identity(e.classify())))
}

fn recovery(input: &Value) -> Checked<()> {
    let invalid = |path: &str, reason| problem("recovery-evidence", path, reason);
    let fields = input["evidence"].as_object().ok_or_else(|| {
        invalid(
            "/evidence",
            "invalid evidence; supply a recovery evidence map",
        )
    })?;
    if core::field::<conduit_controller::Evidence>(input, "evidence").is_ok() {
        return Ok(());
    }
    for (field, value) in fields {
        let reason = match field.as_str() {
            "time" if !value.is_string() => "invalid evidence; supply a date-time string",
            "stateBytes" if !value.is_null() && !value.is_u64() => {
                "invalid evidence; supply an unsigned integer or null"
            }
            "ids" | "revisions" | "suffixes"
                if !value
                    .as_array()
                    .is_some_and(|a| a.iter().all(Value::is_string)) =>
            {
                "invalid evidence; supply an array of strings"
            }
            "time" | "stateBytes" | "ids" | "revisions" | "suffixes" => continue,
            _ => {
                "invalid evidence; recovery evidence accepts only time, ids, revisions, suffixes and stateBytes"
            }
        };
        return Err(invalid(&format!("/evidence/{}", token(field)), reason));
    }
    Err(invalid(
        "/evidence",
        "invalid evidence; recovery requires time and ids",
    ))
}

pub(crate) fn check(input: &Value) -> Checked<()> {
    let kind = input["kind"].as_str().ok_or("missing input kind")?;
    let position = match kind {
        "invoke" => Some("/request/identity"),
        "list-tools" | "respond" => Some("/identity"),
        _ => None,
    };
    for path in [
        "/identity",
        "/request/identity",
        "/completion/identity",
        "/report/identity",
        "/evidence/identity",
    ] {
        if Some(path) == position {
            if kind == "invoke" && !input["request"].is_object() {
                return Err(problem(
                    "identity-map",
                    "/request",
                    "supply a map containing identity, tool and arguments",
                ));
            }
            identity(input.pointer(path).unwrap_or(&Value::Null), path)?;
        } else if input.pointer(path).is_some() {
            return Err(problem(
                "identity-position",
                path,
                "remove identity; this input has no identity at this position",
            ));
        }
    }
    match kind {
        "complete" => tagged(
            &input["completion"],
            "/completion",
            &["epoch-refused", "missing"],
        ),
        "setup-report" => tagged(&input["report"], "/report", &["epoch-refused"]),
        "restore-state" if input.get("evidence").is_some() => recovery(input),
        _ => Ok(()),
    }
}
