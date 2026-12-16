use crate::request_key::Unavailable;
use std::fmt;

/// A missing reply to a read leaves no effect to reconcile.
#[derive(PartialEq, Eq)]
pub enum Error {
    Unavailable {
        check: &'static str,
    },
    Replaced {
        check: &'static str,
    },
    Stale,
    JoinUncertain,
    Confirmation(crate::confirmer_key::Error),
    Challenge {
        check: &'static str,
    },
    Proof(Unavailable),
    Input {
        check: &'static str,
        path: Option<String>,
    },
    Unread {
        check: &'static str,
    },
    Uncertain {
        repair: &'static str,
        check: &'static str,
        correlation: Option<String>,
    },
}

impl Error {
    pub(crate) fn input(check: &'static str) -> Self {
        Self::Input { check, path: None }
    }
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::JoinUncertain => f.write_str("CLT-010 join reply lost or invalid. Discard the reservation and request a fresh invitation."),
            Self::Stale => f.write_str("IFC-070/073 review expired or superseded. Obtain a fresh challenge or input state before continuing."),
            Self::Confirmation(cause) => write!(f, "IFC-070 confirmation not produced. {cause}"),
            Self::Unavailable { check } => write!(f, "IFC-061 local connection unavailable. {check} Check the private socket and controller. No call sent."),
            Self::Replaced { check } => write!(f, "IFC-061 {check} Verify the installation and create a new Client. No call sent."),
            Self::Challenge { check } => write!(f, "IFC-066 {check} Check the installation and clock. No call sent."),
            Self::Proof(e) => e.fmt(f),
            Self::Input { check, path } => {
                write!(f, "{check}")?;
                if let Some(path) = path {
                    write!(f, " JSON Pointer {path:?}.")?;
                }
                f.write_str(" No call sent.")
            }
            Self::Unread { check } => write!(f, "{check} controller reply lost or invalid. No effect. Read again. Nothing to reconcile."),
            Self::Uncertain { check, repair, .. } => write!(f, "{check} controller reply lost or invalid. The effect is uncertain. {repair}"),
        }
    }
}
// The opaque reconciliation value is only for the initiating caller.
impl fmt::Debug for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}
impl std::error::Error for Error {}

use crate::{
    operation::{
        Decoder, Diagnostic, Id, InterfaceId, InvocationId, Object, Qualified, TaskId, decode,
        ordinary, strict,
    },
    task::Task,
    transport::{Response, Wire},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use hyper::HeaderMap;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::num::NonZeroU64;

/// The operation and supplied references identify the request. Only the reply
/// supplies a verified Interface, invocation, outcome or refusal.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Reply<T> {
    /// The caller's label. HTTP sends only its export, so this cannot
    /// establish which operation the route selected. Only
    /// `LookupResult.authority.operation` reports the verified operation.
    pub operation: Option<String>,
    pub correlation: Option<String>,
    pub idempotency_key: Option<String>,
    pub interface: Option<InterfaceId>,
    pub invocation: Option<InvocationId>,
    pub restriction: Option<Restriction>,
    pub unanswered: Option<NonZeroU64>,
    pub pending_action: Option<Vec<Id>>,
    pub sign_in_login: Option<crate::task::Login>,
    pub observation: Observation<T>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Restriction {
    pub requirement: Qualified,
    pub arguments: Object,
}

#[derive(Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Observation<T> {
    Succeeded(T),
    Accepted(Task<T>),
    Progress(T),
    Unauthenticated(Problem),
    Frozen(Problem),
    Paused(Problem),
    Refused(Problem),
    Invalid(Problem),
    Conflict(Problem),
    Unavailable(Problem),
    Failed(Problem),
    Unknown(Problem),
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Accepted {
    task_id: TaskId,
}

/// RFC 9457 extensions are descriptive only. Preserve the controller's
/// locations, disclosure tier, window and reset without interpreting prose.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Problem {
    #[serde(rename = "type")]
    pub kind: String,
    pub title: String,
    pub status: u16,
    pub detail: String,
    diagnostic: Diagnostic,
    pub extensions: Object,
    pub retry_after: Option<String>,
}

// "value" is ordinary application data on other routes. For protected
// exchanges, apply the same boundary to extensions, diagnostics and restrictions.
fn public_fields(wire: &Wire, v: &Value) -> bool {
    fn contains_value(v: &Value) -> bool {
        match v {
            Value::Object(m) => m
                .iter()
                .any(|(k, v)| k.eq_ignore_ascii_case("value") || contains_value(v)),
            Value::Array(items) => items.iter().any(contains_value),
            _ => false,
        }
    }
    let protected = match wire.path.as_str() {
        "/client/secret-read" | "/client/secret-write" | "/client/evidence" | "/client/task" => {
            true
        }
        "/client/challenge" => {
            #[derive(Deserialize)]
            struct Ask<'a> {
                exchange: Option<&'a str>,
            }
            serde_json::from_slice::<Ask>(&wire.body).map_or(true, |ask| {
                matches!(ask.exchange, Some("secret-read" | "secret-write" | "task"))
            })
        }
        _ => false,
    };
    ordinary(v) && !(protected && contains_value(v))
}

impl Problem {
    pub fn diagnostic(&self) -> &Diagnostic {
        &self.diagnostic
    }

    pub fn rule(&self) -> &str {
        self.diagnostic.value()["ruleId"]
            .as_str()
            .expect("checked deciding rule")
    }

    fn read(response: &Response, wire: &Wire) -> Option<Self> {
        let mut parsed = crate::exchange::Protected(strict(&response.body)?);
        if !public_fields(wire, &parsed.0) {
            return None;
        }
        let m = parsed.0.as_object_mut()?;
        if m.remove("status")?.as_u64()? != u64::from(response.status)
            || [
                "outputs",
                "content",
                "result",
                "caller",
                "invocation",
                "outcome",
                "reason",
                "interface",
                "restriction",
            ]
            .iter()
            .any(|k| m.contains_key(*k))
        {
            return None;
        }
        if wire.path == "/client/task" && response.status == 502 {
            #[derive(Deserialize)]
            struct Request {
                #[serde(rename = "taskId")]
                task: String,
            }
            let request: Request = serde_json::from_slice(&wire.body).ok()?;
            if m.get("taskId")?.as_str()? != request.task || m.get("state")? != "ended" {
                return None;
            }
        } else if m.contains_key("taskId") {
            return None;
        }
        let mut text = |key: &str| {
            let Value::String(s) = m.remove(key)? else {
                return None;
            };
            (!s.trim().is_empty()).then_some(s)
        };
        let kind = text("type")?;
        let title = text("title")?;
        let detail = text("detail")?;
        let (code, expected) = match response.status {
            400 => ("invalid", "Invalid request"),
            401 | 403 => ("refused", "Request refused"),
            409 => ("conflict", "Request conflict"),
            503 => ("unavailable", "Service unavailable"),
            502 if response.headers.get("conduit-outcome")? == "failed" => {
                ("failed", "Operation failed")
            }
            502 => ("unknown", "Outcome unknown"),
            _ => return None,
        };
        if kind != format!("/problems/{code}") || title != expected {
            return None;
        }
        let diagnostic = Diagnostic::try_from(m.remove("diagnostic")?).ok()?;
        let d = diagnostic.value();
        if d["level"] != "error" || !d["ruleId"].is_string() {
            return None;
        }
        if matches!(response.status, 401 | 403) != d.pointer("/properties/refusal").is_some() {
            return None;
        }
        let retry_after = response
            .headers
            .get("retry-after")
            .map(|v| v.to_str().map(str::to_owned))
            .transpose()
            .ok()?;
        if d["ruleId"] == "PROTO-007" {
            let rate = d.pointer("/properties/rate")?;
            let _: crate::operation::Name =
                serde_json::from_value(rate.get("conduit")?.clone()).ok()?;
            let _: Qualified = serde_json::from_value(rate.get("operation")?.clone()).ok()?;
            let _: crate::operation::Time =
                serde_json::from_value(rate.get("reset")?.clone()).ok()?;
            let _: NonZeroU64 =
                serde_json::from_value(rate.pointer("/window/calls")?.clone()).ok()?;
            let per = rate.pointer("/window/per")?.as_str()?;
            if response.status != 503
                || !per.ends_with(['s', 'm', 'h'])
                || per.starts_with('0')
                || !per[..per.len() - 1].bytes().all(|b| b.is_ascii_digit())
                || per.len() == 1
                || retry_after.as_ref()?.parse::<u64>().is_err()
            {
                return None;
            }
        }
        Some(Self {
            kind,
            title,
            status: response.status,
            detail,
            diagnostic,
            extensions: std::mem::take(m),
            retry_after,
        })
    }
}

fn control<T: DeserializeOwned + Serialize>(h: &HeaderMap, key: &str) -> Option<Option<T>> {
    let Some(value) = h.get(key) else {
        return Some(None);
    };
    let bytes = zeroize::Zeroizing::new(B64.decode(value.as_bytes()).ok()?);
    let value: T = serde_json::from_slice(&bytes).ok()?;
    // Re-encoding rejects duplicate keys, noncanonical escapes, and positional structs.
    (zeroize::Zeroizing::new(serde_json_canonicalizer::to_vec(&value).ok()?) == bytes)
        .then_some(Some(value))
}

fn headers(h: &HeaderMap) -> bool {
    h.keys().all(|key| {
        let name = key.as_str();
        h.get_all(key).iter().count() == 1
            && (!name.starts_with("conduit")
                || matches!(
                    name,
                    "conduit-interface"
                        | "conduit-invocation"
                        | "conduit-outcome"
                        | "conduit-reason"
                        | "conduit-correlation"
                        | "conduit-restriction"
                        | "conduit-unanswered"
                        | "conduit-pending-action"
                        | "conduit-sign-in-login"
                ))
    })
}

impl Response {
    pub(crate) fn interpret<T>(
        self,
        wire: &Wire,
        read: impl FnOnce(&[u8]) -> Option<T>,
    ) -> Result<Reply<T>, Error> {
        self.read_reply(wire, None, None, read)
    }

    pub(crate) fn operation<T>(
        self,
        wire: &Wire,
        operation: String,
        idempotency_key: Option<String>,
        decode: Decoder<T>,
    ) -> Result<Reply<T>, Error> {
        self.read_reply(
            wire,
            Some((operation, decode.clone())),
            idempotency_key,
            |body| decode(body),
        )
    }

    fn read_reply<T>(
        self,
        wire: &Wire,
        operation: Option<(String, Decoder<T>)>,
        idempotency_key: Option<String>,
        read: impl FnOnce(&[u8]) -> Option<T>,
    ) -> Result<Reply<T>, Error> {
        let h = &self.headers;
        let bad = || wire.reply_error("IFC-065");
        if !headers(h)
            || h.get("conduit-correlation").is_some_and(|c| {
                wire.headers
                    .get("conduit-correlation")
                    .is_none_or(|expected| c != expected)
            })
        {
            return Err(bad());
        }
        let interface: Option<InterfaceId> = control(h, "conduit-interface").ok_or_else(bad)?;
        let invocation = control(h, "conduit-invocation").ok_or_else(bad)?;
        let mut restriction: Option<Restriction> =
            control(h, "conduit-restriction").ok_or_else(bad)?;
        let sign_in_login: Option<crate::task::Login> =
            control(h, "conduit-sign-in-login").ok_or_else(bad)?;
        if sign_in_login
            .as_ref()
            .is_some_and(|l| !l.valid(wire) || interface.is_none())
        {
            return Err(bad());
        }
        let unanswered = control(h, "conduit-unanswered").ok_or_else(bad)?;
        let pending_action: Option<Vec<Id>> =
            control(h, "conduit-pending-action").ok_or_else(bad)?;
        if restriction.as_mut().is_some_and(|r| {
            let mut args =
                crate::exchange::Protected(Value::Object(std::mem::take(&mut r.arguments)));
            if !matches!(self.status, 403 | 503) || !public_fields(wire, &args.0) {
                return true;
            }
            r.arguments = std::mem::take(args.0.as_object_mut().expect("arguments object"));
            false
        }) || pending_action.as_ref().is_some_and(Vec::is_empty)
            || interface.is_none()
                && (invocation.is_some()
                    || restriction.is_some()
                    || unanswered.is_some()
                    || pending_action.is_some()
                    || h.contains_key("conduit-correlation"))
        {
            return Err(bad());
        }
        let invalid = || wire.reply_error("IFC-067");
        if wire.path.starts_with("/client/")
            && self.status < 400
            && !h.get("cache-control").is_some_and(|v| v == "no-store")
        {
            return Err(invalid());
        }
        let media = h
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .ok_or_else(invalid)?;
        let mut parts = media.split(';').map(str::trim);
        let expected = if matches!(self.status, 200 | 202) {
            "application/json"
        } else {
            "application/problem+json"
        };
        if !parts
            .next()
            .is_some_and(|p| p.eq_ignore_ascii_case(expected))
            || parts
                .next()
                .is_some_and(|p| !p.eq_ignore_ascii_case("charset=utf-8"))
            || parts.next().is_some()
        {
            return Err(invalid());
        }

        let reason = h.get("conduit-reason").map(|s| s.as_bytes());
        let outcome = h.get("conduit-outcome").map(|s| s.as_bytes());
        if operation.is_some() && outcome.is_some() && invocation.is_none() {
            return Err(bad());
        }
        let observation = match (self.status, reason, outcome) {
            (200, None, Some(b"succeeded")) => {
                Observation::Succeeded(read(&self.body).ok_or_else(invalid)?)
            }
            (202, None, None) if wire.path == "/client/task" => {
                Observation::Progress(read(&self.body).ok_or_else(invalid)?)
            }
            (202, None, None) => {
                let (name, read) = operation.as_ref().ok_or_else(invalid)?;
                let id = decode::<Accepted>(&self.body).ok_or_else(invalid)?.task_id;
                Observation::Accepted(Task::accepted(id, name.clone(), read.clone()))
            }
            _ => {
                let p = Problem::read(&self, wire).ok_or_else(invalid)?;
                match (self.status, reason, outcome) {
                    (400, Some(b"invalid"), None) => Observation::Invalid(p),
                    (401, Some(b"refused"), None) if interface.is_none() => match p.rule() {
                        "CLT-004" => Observation::Frozen(p),
                        "CNF-006" => Observation::Paused(p),
                        _ => Observation::Unauthenticated(p),
                    },
                    (403, Some(b"refused"), None) => Observation::Refused(p),
                    (409, Some(b"conflict"), None)
                        if invocation.is_some() || !matches!(p.rule(), "OPS-032" | "OPS-034") =>
                    {
                        Observation::Conflict(p)
                    }
                    (503, Some(b"unavailable"), None)
                        if interface.is_some() || p.rule() == "ACC-037" =>
                    {
                        Observation::Unavailable(p)
                    }
                    (502, None, Some(b"failed")) => Observation::Failed(p),
                    (502, None, Some(b"unknown")) => Observation::Unknown(p),
                    _ => return Err(invalid()),
                }
            }
        };
        Ok(Reply {
            operation: operation.map(|(name, _)| name),
            correlation: wire.correlation.clone(),
            idempotency_key,
            interface,
            invocation,
            restriction,
            unanswered,
            pending_action,
            sign_in_login,
            observation,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::encode;
    use serde_json::json;
    use zeroize::Zeroizing;

    fn interpret(
        status: u16,
        fields: &[(&'static str, &str)],
        body: &str,
    ) -> Result<Reply<Value>, Error> {
        let mut headers = HeaderMap::new();
        let actor = encode("actor").unwrap();
        headers.insert("conduit-interface", actor.parse().unwrap());
        headers.insert(
            "content-type",
            if status < 400 {
                "application/json"
            } else {
                "application/problem+json"
            }
            .parse()
            .unwrap(),
        );
        for (k, v) in fields {
            headers.append(*k, v.parse().unwrap());
        }
        let response = Response {
            status,
            headers,
            body: Zeroizing::new(body.as_bytes().to_vec()),
        };
        let wire = Wire {
            path: "/operations/start.v1".into(),
            read_only: false,
            headers: std::collections::BTreeMap::from([
                ("conduit-interface".into(), actor),
                ("conduit-correlation".into(), encode("opaque").unwrap()),
            ]),
            body: Default::default(),
            correlation: Some("opaque".into()),
        };
        response.operation(
            &wire,
            "example.org/jobs#start.v1".into(),
            None,
            std::sync::Arc::new(decode),
        )
    }

    #[test]
    fn reject_inconsistent_or_colliding_controls() {
        let value = encode("id").unwrap();
        let invocation = ("conduit-invocation", value.as_str());
        let success = ("conduit-outcome", "succeeded");
        let ok = interpret(
            200,
            &[
                success,
                invocation,
                ("conduit-unanswered", "MQ"),
                ("conduit-pending-action", &B64.encode(br#"["ask"]"#)),
            ],
            "{}",
        )
        .unwrap();
        assert!(
            ok.unanswered.unwrap().get() == 1 && ok.pending_action.unwrap()[0].as_str() == "ask"
        );
        for field in [
            success,
            invocation,
            ("conduit-reason", "invalid"),
            ("conduit-unknown", "x"),
            ("Conduit_Outcome", "succeeded"),
            ("conduit-client", &value),
            ("conduit-interface", &value),
            ("conduit-correlation", &value),
            ("conduit-unanswered", "MA"),
            ("conduit-pending-action", "W10"),
            ("conduit-unanswered", "MQ=="),
            ("conduit-unanswered", "MQ,MQ"),
            ("conduit-unanswered", "IDE"),
            ("content-type", "application/json"),
            (
                "conduit-restriction",
                &B64.encode(br#"{"arguments":{},"requirement":"example.org/files#read.v1"}"#),
            ),
        ] {
            assert!(matches!(
                interpret(200, &[success, invocation, field], "{}"),
                Err(Error::Uncertain { .. })
            ));
        }
        for (status, fields, body) in [
            (200, vec![success], "{}"),
            (200, vec![invocation], "{}"),
            (200, vec![success, invocation], r#"{"a":1,"a":2}"#),
            (
                200,
                vec![success, invocation],
                r#"{"nested":{"a":1,"a":2}}"#,
            ),
            (200, vec![success, invocation], r#"{"reason":"invalid"}"#),
            (
                200,
                vec![invocation, ("conduit-outcome", "succeeded,failed")],
                "{}",
            ),
            (202, vec![success, invocation], r#"{"taskId":"t"}"#),
            (202, vec![], r#"{"taskId":"t","other":1}"#),
            (202, vec![], r#"{"taskId":""}"#),
        ] {
            assert!(matches!(
                interpret(status, &fields, body),
                Err(Error::Uncertain { .. })
            ));
        }
    }

    #[test]
    fn hidden_refusal_and_repeat_conflict_fail_closed() {
        let mut problem = json!({"type":"/problems/refused","title":"Request refused","status":403,"detail":"Access is closed.",
            "diagnostic":{"level":"error","ruleId":"ACC-056","message":{"text":"The grant is closed."},
                "properties":{"refusal":{"tier":1,"named":{},"operation":"start.v1","cause":"Access is closed."}}}});
        let refused = [("conduit-reason", "refused")];
        assert!(interpret(403, &refused, &problem.to_string()).is_ok());
        for field in ["exists", "target", "conduits"] {
            let mut leak = problem.clone();
            leak["diagnostic"]["properties"]["refusal"][field] = json!(true);
            assert!(interpret(403, &refused, &leak.to_string()).is_err());
        }
        for field in [
            "outputs",
            "outcome",
            "caller",
            "taskId",
            "codes",
            "proof",
            "requestToken",
            "matchNumber",
            "invitation",
            "secretValue",
        ] {
            let mut leak = problem.clone();
            leak[field] = json!(format!("marker-{field}"));
            let error = interpret(403, &refused, &leak.to_string()).err().unwrap();
            assert!(
                !format!("{error:?}{error}").contains("marker")
                    && std::error::Error::source(&error).is_none()
            );
        }
        assert!(interpret(400, &[("conduit-reason", "invalid")], &problem.to_string()).is_err());
        problem["status"] = json!(409);
        problem["diagnostic"] =
            json!({"ruleId":"OPS-034","level":"error","message":{"text":"The result expired."}});
        assert!(interpret(409, &[("conduit-reason", "conflict")], &problem.to_string()).is_err());
        problem["status"] = json!(502);
        let id = encode("original").unwrap();
        assert!(
            interpret(
                502,
                &[
                    ("conduit-outcome", "failed"),
                    ("conduit-invocation", &id),
                    ("conduit-reason", "invalid")
                ],
                &problem.to_string()
            )
            .is_err()
        );
    }

    #[test]
    fn secret_problem() {
        for (path, body) in [
            (
                "secret-write",
                json!({"secretRef":{"kind":"Resource","name":"input"},"value":"private-marker"}),
            ),
            (
                "secret-read",
                json!({"secretRef":{"kind":"Resource","name":"input"}}),
            ),
            (
                "challenge",
                json!({"exchange":"secret-write","value":"private-marker"}),
            ),
            ("challenge", json!({"exchange":"secret-read"})),
            ("evidence", json!({"action":"example"})),
            (
                "task",
                json!({"action":"input","response":{"value":"private-marker"}}),
            ),
            (
                "challenge",
                json!({"exchange":"task","action":"input","response":{"value":"private-marker"}}),
            ),
        ] {
            let wire = Wire::private(path, crate::exchange::body(&body).unwrap());
            let send = |extra: Value| {
                let mut p = json!({"status":400,"type":"/problems/invalid","title":"Invalid request","detail":"Rejected.",
                    "diagnostic":{"ruleId":"SEC-026","level":"error","message":{"text":"Rejected."}}});
                p.as_object_mut()
                    .unwrap()
                    .extend(extra.as_object().unwrap().clone());
                let mut headers = HeaderMap::new();
                headers.insert("conduit-reason", "invalid".parse().unwrap());
                headers.insert("content-type", "application/problem+json".parse().unwrap());
                Response {
                    status: 400,
                    headers,
                    body: crate::exchange::body(&p).unwrap(),
                }
                .interpret::<Value>(&wire, |_| None)
            };
            for extra in [
                json!({"value":"private-marker"}),
                json!({"nested":[{"value":"private-marker"}]}),
            ] {
                let result = send(extra);
                if let Ok(reply) = &result {
                    assert!(
                        !serde_json::to_string(reply)
                            .unwrap()
                            .contains("private-marker")
                    );
                }
                if matches!(path, "challenge" | "evidence") {
                    assert!(matches!(result, Err(Error::Unread { .. })));
                } else {
                    assert!(matches!(result, Err(Error::Uncertain { .. })));
                }
                let err = result.err().unwrap();
                assert!(!format!("{err:?}{err}").contains("private-marker"));
            }
            let reply = send(json!({"help":{"retry":false}})).unwrap();
            let Observation::Invalid(p) = reply.observation else {
                panic!("problem")
            };
            assert!(p.extensions["help"]["retry"] == false);
            assert!(
                !serde_json::to_string(&p)
                    .unwrap()
                    .contains("private-marker")
            );
        }
    }

    #[test]
    fn refusal_schema() {
        let send = |refusal: Value| {
            let body = json!({"type":"/problems/refused","title":"Request refused","status":403,"detail":"Refused.",
                "diagnostic":{"ruleId":"ACC-056","level":"error","message":{"text":"Refused."},"properties":{"refusal":refusal}}});
            interpret(403, &[("conduit-reason", "refused")], &body.to_string())
        };
        let base = json!({"tier":1,"named":{"tool":"report","exists":true},"operation":"report.v1","cause":"Access is closed."});
        assert!(matches!(send(base), Err(Error::Uncertain { .. })));
        let allowed = json!({"tier":2,"operation":"report.v1","named":{"tool":"report","objects":[]},"cause":"Access is closed.",
            "exists":true,"target":{"kind":"Resource","name":"sample","id":"resource"},
            "conduits":[{"name":"reports","as":"reports","state":"open","protocol":"mcp","operations":{"#report.v1":{"rate":{"calls":1,"per":"1s"}}}}]});
        assert!(send(allowed.clone()).is_ok());
        for (path, bad) in [
            ("/tier", json!(1)),
            ("/named/tool", json!(true)),
            ("/named/objects", json!({})),
            ("/exists", json!(1)),
            ("/target/id", json!("")),
            ("/target/kind", json!("Other")),
            ("/conduits/0/name", json!("Bad")),
            ("/conduits/0/state", json!("active")),
            ("/conduits/0/protocol", json!("other")),
            ("/conduits/0/operations", json!(["invalid"])),
            ("/conduits/0/operations/#report.v1/rate/calls", json!(0)),
        ] {
            let mut v = allowed.clone();
            *v.pointer_mut(path).unwrap() = bad;
            assert!(send(v).is_err(), "{path}");
        }
        let mut v = allowed;
        v["extra"] = json!(true);
        assert!(send(v).is_err());
    }
}
