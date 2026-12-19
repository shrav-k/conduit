//! Test peer for the real HTTP boundary. The fixture binary alone opts in.
use super::*;
use axum::{
    body::{Body, to_bytes},
    http::{HeaderMap, Request as Frame},
};
use hyper::client::conn::http1;
use hyper_util::rt::TokioIo;
use std::sync::OnceLock;

const META: &str = "io.github.shrav-k.conduit/";
static ENABLED: OnceLock<()> = OnceLock::new();
// Value tests simulate one lost or changed reply in the originating task.
tokio::task_local! {
    pub static RESPONSE:Box<dyn Fn(&str,Value)->Value+Send+Sync>;
}
static PEER: OnceLock<&'static str> = OnceLock::new();
pub fn activate() {
    ENABLED.get_or_init(|| ());
}
pub fn via_program(prog: &'static str) {
    activate();
    PEER.get_or_init(|| prog);
}
pub(crate) async fn send(dir: &Path, tool: Option<&str>, args: Value) -> Result<Value> {
    let Some(prog) = PEER.get() else {
        return call(dir, tool, args, None).await;
    };
    let mut cmd = tokio::process::Command::new(prog);
    cmd.env(
        "CONDUIT_CONFIG_DIR",
        dir.parent()
            .ok_or("missing fixture directory")?
            .join("config"),
    )
    .arg(if tool.is_some() { "call" } else { "tools" })
    .arg("--store")
    .arg(dir)
    .kill_on_drop(true);
    if let Some(tool) = tool {
        cmd.arg(tool).arg(args.to_string());
    }
    let output = cmd.output().await.map_err(|e| e.to_string())?;
    let reply: Value = serde_json::from_slice(&output.stdout).map_err(|_| {
        format!(
            "fixture peer failed: {}",
            String::from_utf8_lossy(&output.stderr)
        )
    })?;
    if let Some(name) = tool
        && let Ok(changed) = RESPONSE.try_with(|f| f(name, reply.clone()))
    {
        return Ok(changed);
    }
    Ok(reply)
}
pub(crate) fn enabled(dir: &Path) -> bool {
    ENABLED.get().is_some() && dir.join("fixture.json").is_file()
}

pub(super) fn ids(dir: &Path) -> Result<Value> {
    serde_json::from_slice(
        &crate::store::private_read(&dir.join("fixture.json"))
            .map_err(|_| "fixture reference is unavailable")?,
    )
    .map_err(|_| "invalid fixture reference".into())
}
struct Wire<'a> {
    path: &'a str,
    input: &'a Value,
    route: Option<&'a str>,
    key: Option<&'a str>,
    issue: Option<&'a Value>,
}
impl<'a> Wire<'a> {
    fn new(path: &'a str, input: &'a Value) -> Self {
        Self {
            path,
            input,
            route: None,
            key: None,
            issue: None,
        }
    }
    fn frame(&self, ids: &Value, nonce: &str) -> Result<Frame<Vec<u8>>> {
        let mut headers = BTreeMap::new();
        let mut field = |name, value: &Value| -> Result<()> {
            headers.insert(name, B64.encode(canonical(value)?));
            Ok(())
        };
        field("conduit-client", &ids["client"])?;
        field("conduit-interface", &ids["interface"])?;
        if let Some(route) = self.route {
            field("conduit-route", &json!(route))?;
        }
        if let Some(key) = self.key {
            field("conduit-idempotency-key", &json!(key))?;
        }
        if let Some(issue) = self.issue {
            field("conduit-challenge-id", &issue["challenge"]["challengeId"])?;
            field("conduit-request-token", &issue["requestToken"])?;
        }
        let mut envelope = json!({"controller":ids["controller"],"client":ids["client"],"interface":ids["interface"],
            "nonce":nonce.split('"').nth(3).ok_or("missing nonce")?,"expires":nonce.split('"').nth(5).ok_or("missing expiry")?});
        let body = canonical(self.input)?;
        let mut data = envelope.clone();
        data["path"] = json!(self.path);
        data["method"] = json!("POST");
        data["bodyHash"] = json!(digest(&body));
        data["headers"] = json!(headers);
        envelope["signature"] = json!(sign("primary", &canonical(&json!(["request-v1", data]))?));
        let mut frame = Frame::post(self.path)
            .header("host", "localhost")
            .header("content-type", "application/json")
            .header(
                "authorization",
                format!("Conduit {}", B64.encode(canonical(&envelope)?)),
            );
        for (name, value) in headers {
            frame = frame.header(name, value);
        }
        frame.body(body).map_err(|e| e.to_string())
    }
}
struct Reply {
    status: u16,
    headers: HeaderMap,
    value: Value,
}
impl Reply {
    async fn read(response: axum::response::Response) -> Result<Self> {
        let (parts, body) = response.into_parts();
        let bytes = to_bytes(body, 64 * 1024 * 1024)
            .await
            .map_err(|e| e.to_string())?;
        if parts
            .headers
            .get("cache-control")
            .is_none_or(|v| v != "no-store")
        {
            return Err("missing private cache policy".into());
        }
        let value = serde_json::from_slice(&bytes)
            .map_err(|_| format!("invalid fixture response ({})", parts.status))?;
        Ok(Self {
            status: parts.status.as_u16(),
            headers: parts.headers,
            value,
        })
    }
    fn success(self) -> Result<Value> {
        if self.status == 200 {
            Ok(self.value)
        } else {
            Err(format!(
                "client request failed: {} {}",
                self.status, self.value["diagnostic"]["ruleId"]
            ))
        }
    }
    // The existing caller assertions use the MCP projection of the result.
    fn project(self) -> Result<Value> {
        let mut meta = json!({});
        for (key, name) in [
            ("invocation", "conduit-invocation"),
            ("pendingAction", "conduit-pending-action"),
            ("unanswered", "conduit-unanswered"),
            ("restriction", "conduit-restriction"),
        ] {
            if let Some(header) = self.headers.get(name) {
                meta[format!("{META}{key}")] = serde_json::from_slice(
                    &B64.decode(header.as_bytes()).map_err(|e| e.to_string())?,
                )
                .map_err(|e| e.to_string())?;
            }
        }
        let header = |name: &str| self.headers.get(name).and_then(|h| h.to_str().ok());
        let failed = self.status >= 400;
        let outcome =
            header("conduit-outcome").unwrap_or(if failed { "rejected" } else { "succeeded" });
        meta[format!("{META}outcome")] = json!(outcome);
        if let Some(reason) = header("conduit-reason") {
            meta[format!("{META}reason")] = json!(reason);
        }
        let output = if failed {
            json!({"diagnostics":[self.value["diagnostic"]]})
        } else {
            self.value
        };
        Ok(json!({"isError":failed,"structuredContent":output,"_meta":meta}))
    }
}
enum Channel<'a> {
    Socket(http1::SendRequest<Body>),
    Local(&'a Shell, Connection),
}
struct Client<'a> {
    channel: Channel<'a>,
    ids: Value,
}
impl Client<'_> {
    async fn connect(dir: &Path) -> Result<Self> {
        let socket = dir.join("client.sock");
        let stream = tokio::net::UnixStream::connect(&socket)
            .await
            .map_err(|e| format!("cannot reach {}: {e}; start conduitd run", socket.display()))?;
        let (send, driver) = http1::handshake(TokioIo::new(stream))
            .await
            .map_err(|e| e.to_string())?;
        tokio::spawn(async move {
            let _ = driver.await;
        });
        Ok(Self {
            channel: Channel::Socket(send),
            ids: ids(dir)?,
        })
    }
    async fn post(&mut self, wire: Wire<'_>) -> Result<Reply> {
        let response = match &mut self.channel {
            Channel::Socket(send) => {
                let discovery = Frame::post(wire.path)
                    .header("host", "localhost")
                    .header("content-type", "application/json")
                    .body(Body::empty())
                    .unwrap();
                // The previous body can reach this task before the HTTP/1
                // driver is ready to accept the next request. Never retry a
                // signed request after handing it to the driver.
                send.ready().await.map_err(|e| e.to_string())?;
                let response = send
                    .send_request(discovery)
                    .await
                    .map_err(|e| e.to_string())?;
                let first = Reply::read(response.map(Body::new)).await?;
                if first.status != 401 {
                    return Err(first.value["detail"]
                        .as_str()
                        .unwrap_or("expected a nonce challenge")
                        .into());
                }
                let nonce = first
                    .headers
                    .get("www-authenticate")
                    .and_then(|v| v.to_str().ok())
                    .ok_or("missing nonce")?;
                let frame = wire.frame(&self.ids, nonce)?;
                send.ready().await.map_err(|e| e.to_string())?;
                send.send_request(frame.map(Body::from))
                    .await
                    .map_err(|e| e.to_string())?
                    .map(Body::new)
            }
            Channel::Local(shell, conn) => {
                let mut guard = shell
                    .writer
                    .lock()
                    .map_err(|_| "fixture writer unavailable")?;
                let mut w = Writer::new(&mut guard, Publisher::Shell(shell));
                let now = Utc::now();
                let nonce = conn.challenge(w.store.snapshot()?.as_ref(), now)?;
                let (parts, body) = wire.frame(&self.ids, &nonce)?.into_parts();
                w.http(&shell.context, conn, &parts, &body, now)?
            }
        };
        Reply::read(response).await
    }
    async fn operation(&mut self, tool: &str, args: &Value, key: Option<&str>) -> Result<Value> {
        // The installation fixture builds approved commits. Walk the same two
        // HTTP operations as a caller, including any separate value challenge.
        // The controller still refuses direct publication in a founded store.
        if tool == "management.register.v1"
            && let Some(documents) = args["documents"].as_array()
            && documents.iter().any(|d| {
                d.get("from").is_some()
                    && matches!(d["kind"].as_str(), Some("Pool" | "Interface" | "Resource"))
            })
        {
            let mut draft = args.clone();
            draft["action"] = json!("propose");
            let interfaces = documents
                .iter()
                .enumerate()
                .filter(|(_, doc)| doc["kind"] == "Interface" && doc.get("from").is_some())
                .map(|(index, _)| {
                    json!({"document":index,"steward":"root","lifetime":"shared",
                    "invitation":{"purpose":"client","expiry":"2099-01-01T00:00:00Z"}})
                })
                .collect::<Vec<_>>();
            if !interfaces.is_empty() {
                draft["interfaces"] = json!(interfaces);
            }
            let proposal_key = key.map(|k| format!("{k}.proposal"));
            let sent = self
                .invoke(
                    "management.propose-creation.v1",
                    &draft,
                    proposal_key.as_deref(),
                )
                .await?;
            if sent["isError"] == true {
                return Ok(sent);
            }
            let held = &sent["structuredContent"];
            let approve = json!({"action":"approve","proposalId":held["proposalId"],"revision":held["revision"]});
            return self
                .invoke("management.approve-creation.v1", &approve, key)
                .await;
        }
        self.invoke(tool, args, key).await
    }

    async fn invoke(&mut self, tool: &str, args: &Value, key: Option<&str>) -> Result<Value> {
        let (route, operation) = tool.split_once('.').ok_or("expected route.operation")?;
        let path = format!("/operations/{operation}");
        let mut wire = Wire {
            path: &path,
            input: args,
            route: Some(route),
            key,
            issue: None,
        };
        let issue;
        if !matches!(
            operation,
            "inspect.v1" | "list.v1" | "pending.v1" | "set-up.v1" | "history.v1"
        ) {
            let input = json!({"route":route,"operation":operation,"inputs":args});
            let challenge = self
                .post(Wire {
                    key,
                    ..Wire::new("/client/challenge", &input)
                })
                .await?;
            if operation == "open.v1" && challenge.status != 200 {
                return Err(format!("open challenge failed: {}", challenge.value));
            }
            if challenge.status == 200 {
                issue = challenge.value;
                let decision = answer(
                    &issue,
                    self.ids["key"].as_str().unwrap(),
                    "first",
                    "approve",
                );
                self.post(Wire::new("/client/answer", &decision))
                    .await?
                    .success()?;
                wire.issue = Some(&issue);
            }
        }
        let mut reply = self.post(wire).await?;
        if reply.status == 202 {
            let wait = json!({"action":"wait","taskId":reply.value["taskId"]});
            loop {
                reply = self.post(Wire::new("/client/task", &wait)).await?;
                if reply.status != 202 {
                    break;
                }
                if reply.value["state"] == "input" {
                    return Err("task requires input".into());
                }
            }
            if reply.status == 200 {
                reply.value = reply.value["result"]
                    .get("outputs")
                    .cloned()
                    .unwrap_or_else(|| json!({}));
            }
        }
        let value = reply.project()?;
        crate::author::note_unanswered(&value);
        Ok(value)
    }
}
// Opening a nested Conduit grants authority of its own. Have the
// disposable client review each grant before requesting setup.
fn openings(state: &conduit_controller::State, args: &Value) -> Vec<Value> {
    let Some(object) = state.objects.iter().find(|o| {
        o["kind"] == args["object"]["kind"]
            && o["name"] == args["object"]["name"]
            && o.get("spec").is_none()
    }) else {
        return vec![];
    };
    state
        .objects
        .iter()
        .filter(|o| {
            o["kind"] == "Conduit"
                && o["nested"]["parent"] == object["id"]
                && o["nested"]["slot"] == "conduits"
                && o["state"] == "registered"
        })
        .map(|o| json!({"conduit":o["name"]}))
        .collect()
}

pub async fn call(dir: &Path, tool: Option<&str>, args: Value, key: Option<&str>) -> Result<Value> {
    if let Some(tool) = tool {
        let mut client = Client::connect(dir).await?;
        if tool.ends_with(".set-up.v1") {
            for open in openings(&crate::store::read_committed(dir)?.state, &args) {
                let reply = client.operation("access.open.v1", &open, None).await?;
                crate::author::ensure_success(&reply, "open setup grant")?;
            }
        }
        return client.operation(tool, &args, key).await;
    }
    // Publication is an oracle on a read-only snapshot. Verify the signed
    // request in memory without appending records or opening a writer.
    let state = crate::store::read_committed(dir)?;
    let reference = ids(dir)?;
    let mut connection = Connection::admitted(program(dir)?, &state.state)?;
    let now = Utc::now();
    let nonce = connection.challenge(&state.state, now)?;
    let empty = json!({});
    let wire = Wire::new("/operations/list.v1", &empty);
    let frame = Wire {
        route: Some("management"),
        ..wire
    }
    .frame(&reference, &nonce)?;
    let headers = fields(&frame);
    let who = connection.verify(
        &state.state,
        now,
        Request {
            method: "POST",
            path: frame.uri().path(),
            body: frame.body(),
            headers: &headers,
            authorization: frame.headers()["authorization"].to_str().unwrap(),
        },
    )?;
    let _socket = tokio::net::UnixStream::connect(dir.join("client.sock"))
        .await
        .map_err(|e| format!("conduitd run must hold this store: {e}"))?;
    let input = json!({"kind":"list-tools","identity":{"kind":"object","id":who.interface(),"client":{"id":who.client(),"name":"primary"}}});
    let ctx = boundary::context(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))?;
    let t = conduit_controller::step_owned(
        state.state,
        serde_json::from_value(input).map_err(|e| e.to_string())?,
        &ctx,
    )?;
    Ok(t.reply)
}
/// Read the current guest evidence over the authenticated client socket.
pub async fn review_guest(dir: &Path, action: &str) -> Result<Value> {
    Client::connect(dir)
        .await?
        .post(Wire::new("/client/evidence", &json!({"action":action})))
        .await?
        .success()
}

pub async fn export(dir: &Path) -> Result<Value> {
    let mut client = Client::connect(dir).await?;
    let mut input = json!({"scope":"full"});
    let mut rows = vec![];
    loop {
        let mut page = client
            .post(Wire::new("/client/export", &input))
            .await?
            .success()?;
        rows.append(page["records"].as_array_mut().ok_or("missing records")?);
        let Some(next) = page.get("next") else {
            page["records"] = json!(rows);
            return Ok(page);
        };
        input["after"] = next.clone();
    }
}
pub fn local(shell: &Shell, tool: &str, args: Value) -> Result<Value> {
    let dir = &shell.directory;
    let mut client = Client {
        ids: ids(dir)?,
        channel: Channel::Local(
            shell,
            Connection::admitted(program(dir)?, shell.state()?.as_ref())?,
        ),
    };
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(client.operation(tool, &args, None))
}

fn fields(frame: &Frame<Vec<u8>>) -> Vec<(String, String)> {
    frame
        .headers()
        .iter()
        .filter(|(name, _)| name.as_str().starts_with("conduit-"))
        .map(|(name, value)| (name.to_string(), value.to_str().unwrap().to_owned()))
        .collect()
}

pub fn setup(shell: &Shell, tool: &str, args: &Value) -> Result<Value> {
    for open in openings(shell.state()?.as_ref(), args) {
        let reply = local(shell, "access.open.v1", open)?;
        crate::author::ensure_success(&reply, "open setup grant")?;
    }
    let dir = &shell.directory;
    let reference = ids(dir)?;
    let mut guard = shell
        .writer
        .lock()
        .map_err(|_| "fixture writer unavailable")?;
    let mut w = Writer::new(&mut guard, Publisher::Shell(shell));
    let state = w.store.snapshot()?;
    let mut connection = Connection::admitted(program(dir)?, &state)?;
    let now = Utc::now();
    let nonce = connection.challenge(&state, now)?;
    let route = tool.strip_suffix(".set-up.v1").ok_or("only setup")?;
    let frame = Wire {
        route: Some(route),
        ..Wire::new("/operations/set-up.v1", args)
    }
    .frame(&reference, &nonce)?;
    let headers = fields(&frame);
    let who = w.authenticate(
        &mut connection,
        now,
        Request {
            method: "POST",
            path: frame.uri().path(),
            body: frame.body(),
            headers: &headers,
            authorization: frame.headers()["authorization"].to_str().unwrap(),
        },
    )?;
    Ok(json!({"kind":"object","id":who.interface(),"client":{"id":who.client(),"name":"primary"}}))
}

/// Exercise the private response over the Unix transport. Compare in the
/// reader and return only whether every disclosure check held.
pub async fn private_read(dir: &Path, name: &str, expected: &str, complete: bool) -> Result<bool> {
    let mut client = Client::connect(dir)
        .await
        .map_err(|_| "private connect transport failed")?;
    let body = json!({"secretRef":{"kind":"Resource","name":name}});
    let ask = json!({"exchange":"secret-read","secretRef":body["secretRef"]});
    let issue = client
        .post(Wire::new("/client/challenge", &ask))
        .await
        .map_err(|_| "private challenge transport failed")?
        .success()
        .map_err(|_| "challenge")?;
    let decision = answer(
        &issue,
        client.ids["key"].as_str().unwrap(),
        "first",
        "approve",
    );
    let answered = client
        .post(Wire::new("/client/answer", &decision))
        .await
        .map_err(|_| "private approval transport failed")?
        .success()
        .map_err(|_| "approval")?;
    let wire = || Wire {
        issue: Some(&issue),
        ..Wire::new("/client/secret-read", &body)
    };
    let reply = client
        .post(wire())
        .await
        .map_err(|_| "private dispatch transport failed")?;
    if reply.status != if complete { 200 } else { 502 } {
        return Err("dispatch".into());
    }
    let replay = client
        .post(wire())
        .await
        .map_err(|_| "private replay transport failed")?;
    let id: Value = serde_json::from_slice(
        &B64.decode(
            reply
                .headers
                .get("conduit-invocation")
                .ok_or("missing invocation")?
                .as_bytes(),
        )
        .map_err(|_| "invalid invocation")?,
    )
    .map_err(|_| "invalid invocation")?;
    let task = json!({"action":"get","taskId":id});
    let get = client
        .post(Wire::new("/client/task", &task))
        .await
        .map_err(|_| "private task transport failed")?;
    let lookup = json!({"correlation":id});
    let found = client
        .post(Wire::new("/client/lookup", &lookup))
        .await
        .map_err(|_| "private lookup transport failed")?;
    let absent = |v: &Value| !v.to_string().contains(expected);
    Ok([&answered, &issue, &replay.value, &get.value, &found.value]
        .into_iter()
        .all(absent)
        && replay.status == 403
        && get.status == 403
        && found.status == 403
        && if complete {
            reply.status == 200 && reply.value["value"] == expected
        } else {
            reply.status == 502
                && reply.headers["conduit-outcome"] == "unknown"
                && absent(&reply.value)
        })
}

/// A disposable installation's admitted client. Feed tests use the same proof
/// and peer program as exports, without adding a public command.
pub async fn history(dir: &Path) -> Result<Value> {
    Client::connect(dir)
        .await?
        .post(Wire::new("/client/history", &json!({"fleet":null})))
        .await?
        .success()
}
