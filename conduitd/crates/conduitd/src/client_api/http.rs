//! The bounded local HTTP adapter for local management. No client identity,
//! grant, outcome or approval is accepted from an operation's JSON inputs.
use super::*;
use axum::{
    body::Body,
    http::{HeaderMap, request::Parts},
    response::Response,
};
use conduit_controller::{Context, explain};
use conduit_loader::{Syntax, read_bytes};

pub const LIMIT: usize = 1 << 20;
const INVALID: &str = "IFC-065: invalid or repeated request metadata";
const UNREADABLE: &str = "IFC-067: expected one bounded JSON object";
const AUTH: &str = "IFC-032: obtain a fresh connection challenge";

fn object(bytes: &[u8]) -> Result<Value> {
    if bytes.len() > LIMIT || bytes.iter().find(|b| !b.is_ascii_whitespace()) != Some(&b'{') {
        return Err(UNREADABLE.into());
    }
    // Bound recursion before the strict loader examines duplicate members and
    // raw number spellings at every depth.
    serde_json::from_slice::<Value>(bytes).map_err(|_| UNREADABLE)?;
    let documents = read_bytes(Syntax::Json, bytes).map_err(|_| UNREADABLE)?;
    let [document] = documents.as_slice() else {
        return Err(UNREADABLE.into());
    };
    Ok(document.to_json())
}

fn encoded(s: &str) -> Result<String> {
    Ok(B64.encode(canonical(&s)?))
}

fn fields(headers: &HeaderMap, path: &str) -> Result<BTreeMap<String, String>> {
    let mut result = BTreeMap::new();
    let operation = path.starts_with("/operations/");
    for name in headers.keys() {
        let k = name.as_str();
        if !k.starts_with("conduit-") {
            continue;
        }
        let valid = match k {
            "conduit-client" | "conduit-interface" => path != "/client/join",
            "conduit-route" | "conduit-correlation" => operation,
            "conduit-client-capabilities" => matches!(
                path,
                "/operations/sign-in.v1" | "/operations/enroll-machine.v1" | "/client/challenge"
            ),
            "conduit-sign-in-login" => {
                matches!(path, "/operations/sign-in.v1" | "/client/challenge")
            }
            "conduit-challenge-id" | "conduit-request-token" => {
                operation
                    || matches!(
                        path,
                        "/client/task" | "/client/secret-read" | "/client/secret-write"
                    )
            }
            "conduit-idempotency-key" => operation || path == "/client/challenge",
            _ => false,
        };
        if !valid {
            return Err(INVALID.into());
        }
        let value = headers[k].to_str().map_err(|_| INVALID)?;
        let raw = B64.decode(value).map_err(|_| INVALID)?;
        if matches!(k, "conduit-client-capabilities" | "conduit-sign-in-login") {
            let data: Value = serde_json::from_slice(&raw).map_err(|_| INVALID)?;
            if !data.is_object() || canonical(&data)? != raw || B64.encode(&raw) != value {
                return Err(INVALID.into());
            }
            result.insert(k.to_owned(), String::from_utf8(raw).map_err(|_| INVALID)?);
            continue;
        }
        let s: String = serde_json::from_slice(&raw).map_err(|_| INVALID)?;
        if s.is_empty() || encoded(&s)? != value {
            return Err(INVALID.into());
        }
        result.insert(k.to_owned(), s);
    }
    if result.contains_key("conduit-challenge-id") != result.contains_key("conduit-request-token")
        || operation && !result.contains_key("conduit-route")
    {
        return Err(INVALID.into());
    }
    Ok(result)
}

#[derive(Clone)]
pub(super) struct Release {
    pub read: Option<reads::Read>,
    pub who: Principal,
    pub task_id: Option<String>,
    pub waiting: Option<String>,
    pub revision: Option<Value>,
    pub grant: Option<String>,
}

impl Release {
    pub fn check(
        &self,
        state: &State,
        turns: &turn::Turns,
        ctx: &Context,
        now: Time,
    ) -> Result<()> {
        self.who.recheck(state)?;
        if let Some(read) = &self.read {
            read.check(state, ctx, &self.who, now)?;
        }
        if let Some(id) = &self.task_id {
            let (i, _) = task::locate(state, ctx, &self.who, now, |v| v["id"] == *id, true)?;
            if let Some(expected) = &self.revision
                && turns.revision(&state.invocations[i], now) != *expected
            {
                return Err("IFC-073: task input was superseded before delivery".into());
            }
        }
        if let Some(grant) = &self.grant
            && !state.objects.iter().any(|p| {
                p["id"] == *grant
                    && p["state"] == "ready"
                    && p["open"] == true
                    && conduit_controller::access::unexpired(p, &timestamp(now))
            })
        {
            return Err("ACC-001: the original grant is no longer open".into());
        }
        Ok(())
    }
}

pub(super) struct ResponseBody {
    status: u16,
    reason: Option<&'static str>,
    outcome: Option<&'static str>,
    metadata: Vec<(&'static str, Value)>,
    value: Value,
    invocation: Option<String>,
}

impl ResponseBody {
    pub(super) fn private(
        problem: Option<(&'static str, &'static str)>,
        outcome: &'static str,
        id: String,
        value: Value,
    ) -> Self {
        let mut body = Self::success(value);
        body.invocation = Some(id);
        if let Some((rule, detail)) = problem {
            body.status = 502;
            body.outcome = Some(outcome);
            body.value = json!({"type":format!("/problems/{outcome}"),"title":"Private delivery did not complete","status":502,
                "detail":detail,"diagnostic":{"level":"error","ruleId":rule,"message":{"text":detail}}});
        }
        body
    }
    pub(super) fn success(value: Value) -> Self {
        Self {
            status: 200,
            reason: None,
            outcome: Some("succeeded"),
            metadata: vec![],
            value,
            invocation: None,
        }
    }
    pub(super) fn feed(context: &Context, path: &str, reply: feed::Reply) -> Self {
        match reply {
            Ok(value) => Self::success(value),
            Err(problem) => {
                let mut body = Self::problem(context, path, &problem.message);
                if let Some(range) = problem.gap {
                    body.value["gap"] = range;
                }
                body
            }
        }
    }

    pub(super) fn classification(why: &str) -> (u16, &str, &'static str) {
        // Never send a backend error, a request fragment, or an unverified
        // identifier to the caller. Only public diagnostics cross this edge.
        let rule = why.split_once(':').map(|(r, _)| r).unwrap_or("");
        let (status, rule) = match rule {
            "IFC-076" if why == feed::CONFLICT => (409, rule),
            "IFC-076" if matches!(why, feed::GAP | feed::TOO_LARGE) => (503, rule),
            "IFC-076" | "IFC-074" => (400, rule),
            "PKG-023" | "PKG-026" => (400, rule),
            "PKG-025" | "PKG-029" => (409, rule),
            "PKG-024" => (503, rule),
            "IFC-065" | "IFC-067" | "IFC-070" | "IFC-068" | "IFC-071" | "IFC-072" | "IFC-080"
            | "IFC-073" | "IFC-049" | "OPS-023" => (400, rule),
            "CLT-004" if why == lifecycle::UNKNOWN_CLIENT => (400, rule),
            "CLT-001" if why == lifecycle::DUPLICATE_NAME => (409, rule),
            "CLT-004" | "CNF-006" | "IFC-032" => (401, rule),
            "OPS-010" | "OPS-032" | "OPS-034" => (409, rule),
            "CLT-003" | "CNF-003" | "CNF-005" if why.contains("conflict") => (409, rule),
            "CLT-003" | "CLT-001" | "CNF-005" => (400, rule),
            "SEC-007" | "SEC-026" | "PND-009" | "REC-008" | "PND-017" | "IFC-016" | "ACC-001"
            | "CLT-009" | "CLT-010" | "CNF-001" | "ACC-032" | "ACC-033" => (403, rule),
            "IFC-064" if why.contains("invalid") => (400, "OPS-023"),
            "CON-024" | "ACC-014" | "OPS-037" | "ACC-037" | "IFC-064" | "REC-007" | "SEC-016" => {
                (503, rule)
            }
            _ => (503, "REC-007"),
        };
        let reason = match status {
            400 => "invalid",
            401 | 403 => "refused",
            409 => "conflict",
            _ => "unavailable",
        };
        (status, rule, reason)
    }

    pub(super) fn problem(context: &Context, path: &str, why: &str) -> Self {
        let (id, text) = why.split_once(": ").unwrap_or_default();
        let erasure = conduit_controller::cleanup::repair(id)
            .filter(|repair| path == "/client/task" && text == *repair);
        let conflict = conduit_controller::cleanup::conflict(id, text);
        let (status, rule, reason) = if erasure.is_some() {
            (503, id, "unavailable")
        } else if conflict.is_some() {
            (409, id, "conflict")
        } else {
            Self::classification(why)
        };
        let (title, repair) = match reason {
            "invalid" => (
                "Invalid request",
                "Check the request encoding, fields and operation inputs.",
            ),
            "refused" => (
                "Request refused",
                "Obtain current authorization for this request.",
            ),
            "conflict" => (
                "Request conflict",
                "Resolve the earlier request or conflicting change.",
            ),
            _ => (
                "Service unavailable",
                "The controller cannot serve this request. Check availability before retrying.",
            ),
        };
        // Only fixed management names may appear in an unavailability diagnostic.
        let cause = explain::cause(reason, rule).unwrap_or(repair);
        let detail = if rule == "IFC-076" {
            match why {
                feed::CONFLICT => "Open a new history read for this scope.",
                feed::GAP | feed::TOO_LARGE => &why[9..],
                _ => "Send the cursor exactly as issued.",
            }
        } else if rule == "IFC-074" {
            "Supply the Fleet, a valid filter and bounded page or poll. Use HTTP/2 for a stream."
        } else if let Some(repair) = erasure.or(conflict) {
            repair
        } else if why == lifecycle::LAST_ROOT {
            "The last root client cannot be removed. Admit another root client first or freeze instead."
        } else if why == lifecycle::DUPLICATE_NAME {
            "An admitted client already uses this name. Choose another name."
        } else if why == lifecycle::UNKNOWN_CLIENT {
            "Unknown client for this Interface. Check the client ID."
        } else if rule == "IFC-064"
            && why
                .strip_prefix("IFC-064: ")
                .and_then(|s| s.strip_suffix(" has no implementation yet. Nothing was dispatched."))
                .is_some_and(|name| {
                    matches!(
                        name,
                        "change-steward.v1" | "transfer-root.v1" | "resume-approval.v1"
                    )
                })
        {
            why.strip_prefix("IFC-064: ").unwrap_or(repair)
        } else if rule == "PND-017" {
            "This evidence is unavailable. No repair is safe to disclose."
        } else if rule == "IFC-016" {
            "Continue from an active client of the initiating Interface. No other Interface can."
        } else {
            cause
        };
        let detail = if rule == "CLT-004" && status == 401 {
            format!(
                "{detail} Another active client of the same Interface or root may thaw it with the required signature."
            )
        } else {
            detail.to_owned()
        };
        let mut diagnostic = json!({"level":"error","ruleId":rule,"message":{"text":detail}});
        if reason == "refused" {
            let operation = path
                .strip_prefix("/operations/")
                .map(|op| format!("{}#{op}", context.core_package))
                .unwrap_or_else(|| path.into());
            diagnostic["properties"] = json!({"refusal":{"tier":1,"operation":operation,
                "named":{"tool":path},"cause":if rule=="CLT-004"{cause}else{&detail}}});
        }
        let value = json!({"type":format!("/problems/{reason}"),"status":status,
                "title":title,"detail":detail,"diagnostic":diagnostic});
        Self {
            status,
            reason: Some(reason),
            outcome: None,
            metadata: vec![],
            invocation: None,
            value,
        }
    }
    fn pending(value: Value) -> Self {
        Self {
            status: 202,
            outcome: None,
            ..Self::success(value)
        }
    }

    pub(super) fn task(view: task::View) -> Self {
        let mut response = if view.pending {
            ResponseBody::pending(view.body)
        } else if view.body["result"]["outcome"] == "succeeded" {
            ResponseBody::success(view.body)
        } else {
            ResponseBody::ended_task(view.body, view.stopped, view.partial_erasure)
        };
        if let Some(login) = view.login {
            response.metadata.push(("conduit-sign-in-login", login));
        }
        response.invocation = Some(view.invocation);
        response
    }
    fn ended_task(value: Value, stopped: bool, partial_erasure: bool) -> Self {
        let (outcome, title, rule, detail) = if partial_erasure
            && value["result"]["outcome"] == "failed"
        {
            (
                "failed",
                "Partial erasure",
                "LIF-035",
                conduit_controller::cleanup::PARTIAL_ERASURE,
            )
        } else if value["result"]["outcome"] == "failed" {
            (
                "failed",
                "Operation failed",
                "OPS-003",
                "The implementation confirmed failure.",
            )
        } else {
            (
                "unknown",
                "Outcome unknown",
                "OPS-027",
                "The controller cannot establish the outcome. Check the original invocation before retrying.",
            )
        };
        let (rule, detail) = if stopped {
            (
                "OPS-037",
                "The controller stopped before the call ended. Check the original invocation before retrying.",
            )
        } else {
            (rule, detail)
        };
        Self {
            status: 502,
            reason: None,
            outcome: Some(outcome),
            metadata: vec![],
            invocation: None,
            value: json!({"type":format!("/problems/{outcome}"),"title":title,"status":502,"taskId":value["taskId"],"state":"ended",
            "detail":detail,"diagnostic":{"level":"error","ruleId":rule,"message":{"text":detail}}}),
        }
    }
    fn common(ctx: &Context, reply: &Value) -> Result<Self> {
        let field = |k: &str| dispatch::meta(reply, ctx, k);
        let mut body = if reply["pending"] == true {
            Self::pending(json!({"taskId":reply["invocation"]}))
        } else if field("outcome") == "succeeded" {
            Self::success(
                reply
                    .get("structuredContent")
                    .cloned()
                    .unwrap_or_else(|| json!({})),
            )
        } else {
            let (status, kind, title) = match field("reason")
                .as_str()
                .or_else(|| field("outcome").as_str())
            {
                Some("invalid") => (400, "invalid", "Invalid request"),
                Some("refused") => (403, "refused", "Request refused"),
                Some("conflict") => (409, "conflict", "Request conflict"),
                Some("unavailable") => (503, "unavailable", "Service unavailable"),
                Some("failed") => (502, "failed", "Operation failed"),
                Some("unknown") => (502, "unknown", "Outcome unknown"),
                _ => return Err("REC-007: missing operation result".into()),
            };
            let diag = reply
                .pointer("/structuredContent/diagnostics/0")
                .or_else(|| reply.pointer("/error/data/diagnostics/0"))
                .ok_or("REC-007: missing deciding diagnostic")?;
            let detail = diag["message"]["text"]
                .as_str()
                .ok_or("REC-007: missing diagnostic text")?;
            Self {
                status,
                reason: (status != 502).then_some(kind),
                outcome: (status == 502).then_some(kind),
                value: json!({"type":format!("/problems/{kind}"),"title":title,"detail":detail,"status":status,"diagnostic":diag}),
                invocation: None,
                metadata: vec![],
            }
        };
        body.invocation = field("invocation")
            .as_str()
            .or_else(|| reply["invocation"].as_str())
            .map(str::to_owned);
        for (key, name) in [
            ("restriction", "conduit-restriction"),
            ("unanswered", "conduit-unanswered"),
            ("pendingAction", "conduit-pending-action"),
            ("signInLogin", "conduit-sign-in-login"),
        ] {
            if !field(key).is_null() {
                body.metadata.push((name, field(key).clone()));
            }
        }
        Ok(body)
    }
    pub(super) fn response(self, nonce: String, actor: Option<&Principal>) -> Result<Response> {
        let mut builder = Response::builder()
            .status(self.status)
            .header("cache-control", "no-store");
        if !nonce.is_empty() {
            builder = builder.header("www-authenticate", nonce);
        }
        builder = builder.header(
            "content-type",
            if self.status >= 400 {
                "application/problem+json"
            } else {
                "application/json"
            },
        );
        for (name, value) in self.metadata {
            builder = builder.header(name, B64.encode(canonical(&value)?));
        }
        if let Some(reason) = self.reason {
            builder = builder.header("conduit-reason", reason);
        } else if let Some(outcome) = self.outcome {
            builder = builder.header("conduit-outcome", outcome);
        }
        if let Some(actor) = actor {
            builder = builder.header("conduit-interface", encoded(actor.interface())?);
        }
        if let Some(id) = self.invocation {
            builder = builder.header("conduit-invocation", encoded(&id)?);
        }
        let bytes = serde_json::to_vec(&self.value).map_err(|_| "IFC-067: invalid result")?;
        if bytes.len() > LIMIT {
            return Err("IFC-067: response exceeds the local limit".into());
        }
        builder
            .body(Body::from(bytes))
            .map_err(|_| "IFC-067: invalid response".into())
    }
}

impl Writer<'_> {
    /// The listener supplies one connection per verified peer. Read the body
    /// with the same byte limit before taking the writer.
    pub fn http(
        &mut self,
        context: &Context,
        connection: &mut Connection,
        parts: &Parts,
        body: &[u8],
        now: Time,
    ) -> Result<Response> {
        self.http_with(context, connection, parts, body, now, None)
    }

    pub(super) fn http_with(
        &mut self,
        context: &Context,
        connection: &mut Connection,
        parts: &Parts,
        body: &[u8],
        now: Time,
        receiver: Option<&mut Vec<Intent>>,
    ) -> Result<Response> {
        let path = parts.uri.path();
        if connection.join_only && path != "/client/join" {
            return Err("IFC-061: no admission for this program. Re-admission is required.".into());
        }
        let mut job = None;
        let mut read = None;
        let mut terminal = false;
        let mut actor = None;
        let mut conflict = None;
        let mut waiting = None;
        let mut task_id = None;
        let mut bind_revision = false;
        let mut route = None;
        let mut supplied_key = None;
        let mut common = false;
        let feed = matches!(path, "/client/history" | "/client/stream");
        let stream = path == "/client/stream";
        let response = (|| -> Result<ResponseBody> {
            let headers = &parts.headers;
            if parts.method != "POST"
                || parts.uri.query().is_some()
                || if parts.version == axum::http::Version::HTTP_2 {
                    !feed
                        || parts.uri.scheme_str() != Some("http")
                        || parts.uri.authority().is_none_or(|a| a != "localhost")
                } else {
                    parts.uri.scheme().is_some() || parts.uri.authority().is_some()
                }
                || headers.contains_key("content-encoding")
                || headers
                    .keys()
                    .any(|k| headers.get_all(k).iter().count() != 1)
            {
                return Err(INVALID.into());
            }
            let auth = headers.get("authorization");
            if auth.is_none() && body.is_empty() {
                return Err(AUTH.into());
            }
            if !headers
                .get("content-type")
                .and_then(|h| h.to_str().ok())
                .is_some_and(|s| s.eq_ignore_ascii_case("application/json"))
            {
                return Err(UNREADABLE.into());
            }
            let input = object(body)?;
            // The client may be between the initial 202 and its wait when
            // stop begins. Waiting for that accepted invocation is part of
            // the work in progress (OPS-037). It never starts another
            // attempt. IFC-072 still checks the admission and original grant.
            if self.store.snapshot()?.stop.is_some()
                && !(path == "/client/task" && input["action"] == "wait")
            {
                return Err("OPS-037: the controller is stopping".into());
            }
            let fields = fields(headers, path)?;
            if path == "/client/join" {
                if auth.is_some() {
                    return Err(INVALID.into());
                }
                let result = if input.get("proof").is_some() {
                    self.prove(
                        connection.peer,
                        serde_json::from_value(input).map_err(|_| UNREADABLE)?,
                        now,
                    )?
                } else {
                    self.redeem(
                        connection.peer,
                        serde_json::from_value(input).map_err(|_| UNREADABLE)?,
                        now,
                    )?
                };
                return Ok(ResponseBody::success(result));
            }
            let pairs = fields
                .keys()
                .map(|k| (k.clone(), headers[k].to_str().unwrap().to_owned()))
                .collect::<Vec<_>>();
            let request = Request {
                method: "POST",
                path,
                body,
                headers: &pairs,
                authorization: auth.and_then(|v| v.to_str().ok()).ok_or(AUTH)?,
            };
            let who = actor.insert(self.authenticate(connection, now, request)?);
            let get = |name: &str| fields.get(name).map(String::as_str);
            let key = get("conduit-idempotency-key");
            supplied_key = key.map(str::to_owned);
            route = get("conduit-route").map(str::to_owned);
            if feed {
                let opened = self.open_feed(context, who, &input, parts, now);
                let (delivery, open) = self.feed_reply(Some(who), stream, now, opened)?;
                read = open.map(reads::Read::feed);
                return Ok(ResponseBody::feed(context, path, delivery));
            }
            if path == "/client/answer" {
                return self
                    .answer(context, who, input, now)
                    .map(ResponseBody::success);
            }
            let proof = get("conduit-challenge-id")
                .zip(get("conduit-request-token"))
                .map(|(challenge, token)| Proof { challenge, token });
            if matches!(path, "/client/export" | "/client/inbox") {
                let (value, guard) = self.read(context, who, path, &input, now)?;
                read = Some(guard);
                return Ok(ResponseBody::success(value));
            }
            if matches!(path, "/client/secret-read" | "/client/secret-write") {
                if receiver.is_none() {
                    return Err("CON-024: no private delivery channel".into());
                }
                job = Some(self.authorize_private(
                    context,
                    who,
                    &path["/client/".len()..],
                    input,
                    proof,
                    now,
                )?);
                // The service consumes the committed dispatch before replying.
                return Ok(ResponseBody::success(json!({})));
            }
            if path == "/client/evidence" {
                let result = self.private_evidence(who, &input, now);
                if input.get("action").is_some()
                    && result.as_ref().is_err_and(|e| e.starts_with("PND-017:"))
                {
                    // read_action has already recorded this refusal once.
                    common = true;
                }
                let output = result?;
                read = reads::Read::evidence(&input, &output)?;
                return Ok(ResponseBody::success(output));
            }
            if path == "/client/lookup" {
                let found = self.update_with_feed(|state, batch| {
                    let found = task::lookup(state, context, who, &input, now)?;
                    let i = state
                        .invocations
                        .iter()
                        .position(|v| v["id"] == found["invocation"])
                        .ok_or(INVALID)?;
                    audit::continuation(state, batch, who, i, "lookup", None, now)?;
                    Ok(found)
                })?;
                read = Some(reads::Read::lookup(input, &found)?);
                task_id = found["invocation"].as_str().map(str::to_owned);
                return Ok(ResponseBody::success(found));
            }
            if path == "/client/task" {
                let action = input["action"].as_str().unwrap_or("").to_owned();
                let view = self.task(context, who, input, proof, now, receiver)?;
                if let Some(reply) = &view.correction {
                    common = true;
                    return ResponseBody::common(context, reply);
                }
                task_id = Some(view.invocation.clone());
                if view.pending
                    && (action == "listen" || (action == "wait" && view.body["state"] == "pending"))
                {
                    waiting = Some(action);
                }
                bind_revision = waiting.is_some() || view.body["state"] == "input";
                return Ok(ResponseBody::task(view));
            }
            let metadata = |k: &str| {
                get(k)
                    .map(serde_json::from_str)
                    .transpose()
                    .map_err(|_| INVALID)
            };
            let call = dispatch::Call {
                correlation: get("conduit-correlation").map(str::to_owned),
                capabilities: metadata("conduit-client-capabilities")?,
                login: metadata("conduit-sign-in-login")?,
            };
            if path == "/client/challenge" {
                if matches!(
                    input["exchange"].as_str(),
                    Some("secret-read" | "secret-write")
                ) {
                    if key.is_some() || call.login.is_some() || call.capabilities.is_some() {
                        return Err(INVALID.into());
                    }
                    return self
                        .ask_private(context, who, input, now)
                        .map(ResponseBody::success);
                }
                let operation = if input["exchange"] == "task" {
                    let mut fields = input;
                    fields.as_object_mut().ok_or(INVALID)?.remove("exchange");
                    task::cancellation(fields)?
                } else {
                    let op: Operation =
                        serde_json::from_value(input).map_err(|_| "IFC-070: invalid challenge")?;
                    if op.route.is_empty() {
                        return Err(INVALID.into());
                    }
                    op
                };
                if call.login.is_some() && operation.operation != "sign-in.v1"
                    || call.capabilities.is_some()
                        && !matches!(
                            operation.operation.as_str(),
                            "sign-in.v1" | "enroll-machine.v1"
                        )
                {
                    return Err(INVALID.into());
                }
                return self
                    .ask_with(
                        Confirmation {
                            context,
                            who,
                            operation: &operation,
                            key,
                        },
                        now,
                        call,
                    )
                    .map(ResponseBody::success);
            }
            let name = path.strip_prefix("/operations/").ok_or(INVALID)?;
            let operation = Operation {
                operation: name.into(),
                route: get("conduit-route").ok_or(INVALID)?.into(),
                inputs: input,
            };
            if !operation.identity() {
                let reply = self.call(
                    Confirmation {
                        context,
                        who,
                        operation: &operation,
                        key,
                    },
                    proof,
                    call,
                    now,
                    receiver,
                )?;
                common = true;
                return ResponseBody::common(context, &reply);
            }
            if let Some(key) = key {
                let state = self.store.snapshot()?;
                let plan = operation.plan(&state, context, who, now)?;
                conflict = plan
                    .lookup(&state, key)
                    .and_then(|v| v["id"].as_str())
                    .map(str::to_owned);
            }
            let execution = self.execute(
                Confirmation {
                    context,
                    who,
                    operation: &operation,
                    key,
                },
                proof,
                get("conduit-correlation"),
                now,
            )?;
            terminal = matches!(name, "freeze-client.v1" | "remove-client.v1")
                && operation.inputs["clientId"] == who.client();
            let mut response = ResponseBody::success(execution.output);
            response.invocation = Some(execution.invocation);
            if let Some(codes) = execution.codes {
                codes.into_response(&mut response.value);
            }
            Ok(response)
        })();
        let attempted = !body.is_empty() || parts.headers.contains_key("authorization");
        let response = match response {
            Ok(response) => response,
            // IFC-062. A failed proof has no caller. The empty challenge
            // request that precedes a read has no result of its own.
            Err(why) if feed && attempted && actor.is_none() => {
                let (reply, _) = self.feed_reply(None, stream, now, Err(why))?;
                ResponseBody::feed(context, path, reply)
            }
            Err(why) => {
                let mut response = ResponseBody::problem(context, path, &why);
                if response.status == 409 {
                    response.invocation = conflict;
                }
                response
            }
        };
        // Common invokes and feed reads already recorded their decisions.
        if !common
            && !feed
            && let Some(reason) = response.reason
            && (actor.is_some() || response.status == 401 && attempted)
        {
            self.update_with_feed(|state, batch| {
                audit::Denial {
                    actor: actor.as_ref(),
                    path,
                    route: route.as_deref(),
                    reason,
                    rule: &response.value["diagnostic"]["ruleId"],
                    key: supplied_key.as_deref(),
                }
                .record(state, batch, context, now)
            })?;
        }
        let state = self.store.snapshot()?;
        let nonce = connection.challenge(&state, now)?;
        let mut result = response.response(nonce, actor.as_ref())?;
        if terminal && result.status().is_success() {
            // IFC-062. Only the terminal receipt uses the check at commit.
            result
                .headers_mut()
                .insert("connection", axum::http::HeaderValue::from_static("close"));
        } else if let Some(who) = actor
            && (result.status().is_success()
                || read.as_ref().and_then(reads::Read::follow).is_some())
        {
            let grant = route.and_then(|route| {
                state
                    .objects
                    .iter()
                    .find(|o| {
                        o["kind"] == "Conduit"
                            && o["local_name"] == route
                            && o["consumer"].get("id").unwrap_or(&o["consumer"]) == who.interface()
                    })
                    .and_then(|p| p["id"].as_str())
                    .map(str::to_owned)
            });
            let revision = if bind_revision {
                let id = task_id.as_deref().ok_or(INVALID)?;
                let v = state
                    .invocations
                    .iter()
                    .find(|v| v["id"] == id)
                    .ok_or(INVALID)?;
                Some(self.store.turns.revision(v, now))
            } else {
                None
            };
            result.extensions_mut().insert(Release {
                revision,
                read,
                who,
                task_id,
                waiting,
                grant,
            });
        }
        if let Some(job) = job {
            result.extensions_mut().insert(job);
        }
        Ok(result)
    }
}
