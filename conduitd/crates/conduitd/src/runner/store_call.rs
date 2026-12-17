//! A short-lived store program. Only the matching committed call may take
//! the pipe that advertised the extension. There is no Instance or restart.
use super::*;
use crate::Wiped;
use zeroize::{Zeroize, Zeroizing};

const FILE: &str = "example.org/conduit/secrets-file";
const EXT: &str = "io.github.shrav-k.conduit/implementation-interface";
const VERSION: &str = "2026-07-28";
const LIMIT: u64 = 1024 * 1024;

pub(super) struct Pipe {
    _child: Child,
    group: Arc<ProcessGroup>,
    input: ChildStdin,
    output: Replies,
    target: Value,
    selected: Value,
}
impl Drop for Pipe {
    fn drop(&mut self) {
        self.group.stop();
    }
}

/// The program's reply lines, read with no buffer outside this file's control. Every byte
/// lands in `pending`, sized once so it never grows and leaves a copy behind, and zeroed
/// when the pipe drops on any path, a timeout's cancellation included.
struct Replies<R = ChildStdout> {
    output: R,
    pending: Zeroizing<Vec<u8>>,
}

impl<R: tokio::io::AsyncRead + Unpin> Replies<R> {
    fn new(output: R) -> Self {
        Self {
            output,
            pending: Zeroizing::new(Vec::with_capacity(LIMIT as usize)),
        }
    }

    /// The next line with its LF, at most `limit` bytes. A longer line, the end of output
    /// or a read error gives nothing.
    async fn line(&mut self, limit: usize) -> Option<Zeroizing<Vec<u8>>> {
        loop {
            let window = self.pending.len().min(limit);
            if let Some(end) = self.pending[..window].iter().position(|b| *b == b'\n') {
                let mut line = Zeroizing::new(Vec::with_capacity(end + 1));
                line.extend_from_slice(&self.pending[..=end]);
                self.pending.copy_within(end + 1.., 0);
                let rest = self.pending.len() - (end + 1);
                self.pending.truncate(rest);
                return Some(line);
            }
            if self.pending.len() >= limit {
                return None;
            }
            // Never past the capacity, so the buffer is never reallocated.
            let room = self.pending.capacity() - self.pending.len();
            let read = (&mut self.output)
                .take(room as u64)
                .read_buf(&mut *self.pending)
                .await;
            if read.ok()? == 0 {
                return None;
            }
        }
    }
}

/// Zeroes the loader's own copy of a reply, keys included, once it is converted.
fn wipe_nodes(mut pending: Vec<conduit_loader::Node>) {
    while let Some(node) = pending.pop() {
        match node.value {
            conduit_loader::Value::String(mut text) => text.zeroize(),
            conduit_loader::Value::Array(items) => pending.extend(items),
            conduit_loader::Value::Object(members) => {
                for (mut key, item) in members {
                    key.zeroize();
                    pending.push(item);
                }
            }
            _ => {}
        }
    }
}

/// Counts serialized bytes, so the buffer that holds them is allocated once.
struct Counted(usize);

impl std::io::Write for Counted {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0 += bytes.len();
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

// No raw stderr, parser error, echoed diagnostic or protocol message escapes. What this
// does not return is cleared, on every path (SEC-017, SEC-026).
fn reply(bytes: &[u8], id: u64) -> Option<Value> {
    if bytes.last() != Some(&b'\n') {
        return None;
    }
    // The loader rejects duplicate members before conversion to a JSON map.
    if bytes.iter().copied().find(|b| !b.is_ascii_whitespace()) != Some(b'{') {
        return None;
    }
    let nodes = conduit_loader::read_bytes(conduit_loader::Syntax::Json, bytes).ok()?;
    let mut wire = Wiped::new(nodes.last()?.to_json());
    wipe_nodes(nodes);
    if wire["jsonrpc"] != "2.0" || wire["id"].as_u64() != Some(id) || wire.as_object()?.len() != 3 {
        return None;
    }
    if wire["result"].is_object() {
        if matches!(id, 3 | 5) {
            if !valid_result(&mut wire["result"]) {
                return None;
            }
            // Nothing reads a store's text once it is valid, and a failure may reflect input.
            crate::wipe(&mut wire["result"]["content"]);
            wire["result"]["content"] = json!([]);
        }
        let mut result = json!({"kind":"result"});
        result["result"] = wire["result"].take();
        return Some(result);
    }
    let e = &wire["error"];
    let code = e["code"].as_i64()?;
    e["message"].as_str()?;
    if code == -32020 {
        return Some(json!({"kind":"protocol-error","code":code}));
    }
    if code == -32021
        && e["data"]["requiredCapabilities"]
            .as_object()?
            .values()
            .all(Value::is_object)
        && e["data"]["requiredCapabilities"]["extensions"]
            .as_object()?
            .values()
            .all(Value::is_object)
        && e["data"]["requiredCapabilities"]["extensions"][EXT]["revision"].is_string()
    {
        return Some(
            json!({"kind":"protocol-error","code":code,"data":{"requiredCapabilities":{"extensions":{EXT:{"revision":"v0"}}}}}),
        );
    }
    None
}

impl Pipe {
    async fn request(&mut self, id: u64, mut request: Wiped) -> Option<Value> {
        request["jsonrpc"] = json!("2.0");
        request["id"] = json!(id);
        let mut size = Counted(1);
        serde_json::to_writer(&mut size, &*request).ok()?;
        let mut bytes = Zeroizing::new(Vec::with_capacity(size.0));
        serde_json::to_writer(&mut *bytes, &*request).ok()?;
        // The request, a replacement value among it, is cleared before anything waits.
        drop(request);
        bytes.push(b'\n');
        self.input.write_all(&bytes).await.ok()?;
        #[allow(unused_mut)]
        let mut line = self.output.line(LIMIT as usize).await?;
        // The Rust test harness writes a banner before the stdio fixture starts.
        #[cfg(feature = "store-checks")]
        if id == 1 && line.as_slice() == b"\n" {
            if self.output.line(64).await?.as_slice() != b"running 1 test\n" {
                return None;
            }
            line = self.output.line(LIMIT as usize).await?;
        }
        reply(&line, id)
    }

    async fn call(&mut self, request: Wiped, read: bool) -> Option<Value> {
        // Keep a repair copy only for an effect-free read (IFC-046).
        let retry = read.then(|| Wiped::new(request.clone()));
        let mut first = Wiped::new(self.request(3, request).await?);
        if first["code"] != -32020 || !read {
            return Some(first.take());
        }
        let mut list = self
            .request(4, Wiped::new(json!({"method":"tools/list","params":{}})))
            .await?;
        let tools =
            serde_json::from_value::<rmcp::model::ListToolsResult>(list["result"].take()).ok()?;
        let retry = retry?;
        if !tools
            .tools
            .iter()
            .any(|t| retry["params"]["name"] == t.name.as_ref())
        {
            return None;
        }
        self.request(5, retry).await
    }

    async fn initialize(&mut self) -> Option<()> {
        let init=self.request(1,Wiped::new(json!({"method":"initialize","params":{
            "protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"conduitd","version":"0.1.0"}
        }}))).await?;
        serde_json::from_value::<rmcp::model::InitializeResult>(init["result"].clone()).ok()?;
        self.input
            .write_all(b"{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n")
            .await
            .ok()?;
        Some(())
    }

    async fn discover(&mut self, call: Value) -> Option<Value> {
        let response = self.request(2, Wiped::new(call)).await?;
        let result = &response["result"];
        serde_json::from_value::<rmcp::model::DiscoverResult>(result.clone()).ok()?;
        if result["resultType"] != "complete"
            || !result["supportedVersions"]
                .as_array()?
                .contains(&json!(VERSION))
            || result["capabilities"]["extensions"][EXT]["revision"] != "v0"
        {
            return None;
        }
        Some(
            json!({"kind":"result","result":{"capabilities":{"extensions":{EXT:{"revision":"v0"}}}}}),
        )
    }
}

impl Inner {
    fn open_store(
        &self,
        state: &conduit_controller::State,
        target: &Value,
        selected: &Value,
        invocation: &str,
    ) -> Option<Pipe> {
        let object = state
            .objects
            .iter()
            .find(|o| o["id"] == *target && o["kind"] == "Resource")?;
        let machine = crate::daemon::reference_id(&object["machine"]);
        if !state.objects.iter().any(|m| {
            m["id"] == *machine
                && m["kind"] == "Machine"
                && m["first_start"] == true
                && m.get("spec").is_none()
        }) {
            return None;
        }
        let name = selected["selection"].as_str()?;
        let file = name == format!("{FILE}#provider");
        let (program, args) = if file {
            let (pkg, original) = state.selected_package_item(object, selected)?;
            let held = &object["held"]["contexts"][selected["scope"].as_str()?];
            if pkg.package.version != "0.1.0"
                || held["address"] != FILE
                || original["command"] != json!(["bin/secrets-file"])
                || held["implementations"]["provider"] != selected["item"]
                || object["type"] != format!("{FILE}#file-secret.v1")
                || self.secrets.is_none()
            {
                return None;
            }
            let root = self.materialize_package(pkg).ok()?;
            (program_path(&root, "bin/secrets-file").ok()?, vec![])
        } else {
            self.command(&selected["item"], target.as_str()?, state)
                .ok()?
        };
        let mode = if file {
            SpawnMode::FileStore
        } else {
            SpawnMode::Standard
        };
        let (mut child, group, _) = self
            .spawn(
                &program,
                &args,
                Path::new("/"),
                &BTreeMap::new(),
                (invocation, None, Launch::Store),
                mode,
            )
            .ok()?;
        Some(Pipe {
            input: child.stdin.take()?,
            output: Replies::new(child.stdout.take()?),
            _child: child,
            group,
            target: target.clone(),
            selected: selected.clone(),
        })
    }

    pub(super) fn store_later(
        self: &Arc<Self>,
        key: Attempt,
        intent: Value,
        generation: u64,
    ) -> Result<Execution> {
        let discovery = intent["call"]["method"] == "server/discover";
        let plain = intent["implementation"]["item"]["plain"] == true;
        let pending = if !discovery {
            self.stores.lock().unwrap().remove(&key)
        } else {
            None
        };
        let this = self.clone();
        let shell = self.shell.upgrade().ok_or("shell stopped")?;
        self.handle.spawn(async move {
            let execute = async {
                let state = shell.state().ok()?;
                if this.check(false) != Some(generation)
                    || !conduit_controller::requests::store_instruction(&state, &intent, &shell.context)
                {
                    return None;
                }
                let mut pipe = if discovery || plain {
                    let mut pipe = this.open_store(&state, &intent["target"], &intent["implementation"], &key.0)?;
                    pipe.initialize().await?;
                    pipe
                } else {
                    pending?
                };
                if pipe.target != intent["target"] || pipe.selected != intent["implementation"]
                    || this.check(false) != Some(generation) {
                    return None;
                }
                if discovery {
                    let response = pipe.discover(intent["call"].clone()).await?;
                    this.stores.lock().unwrap().insert(key.clone(), pipe);
                    Some(response)
                } else {
                    let state=shell.state().ok()?;
                    if !conduit_controller::requests::store_instruction(&state,&intent,&shell.context) {return None;}
                    let read = state.invocations.iter().any(|v|v["id"]==key.0 && v["secret_read"].is_object());
                    // A value read for a launch that no longer counts is cleared here.
                    let mut result = Wiped::new(pipe.call(Wiped::new(intent["call"].clone()),read).await?);
                    (this.check(false)==Some(generation)).then(|| result.take())
                }
            };
            let answer = tokio::time::timeout(shell.config.call_timeout, execute)
                .await.ok().flatten().unwrap_or_else(||json!({"kind":"missing"}));
            let executor = this.completion_executor.lock().unwrap().as_ref().and_then(Weak::upgrade);
            let mut input = json!({"kind":"complete","invocation":key.0,"attempt":key.1});
            input["completion"] = answer;
            let committed = shell.commit_input(input,true).and_then(|next| {
                shell.drive_committed(next.intents,next.notifications,next.guard_asks,
                    next.fault_endings.is_some(), executor.as_deref().unwrap_or(&this))
            });
            if committed.is_err() {
                this.errors.lock().unwrap().push("SEC-016: store completion could not be recorded. Inspect the request before acting.".into());
            }
            if discovery {
                this.stores.lock().unwrap().remove(&key);
            }
        });
        Ok(Execution::Deferred)
    }
}

// This capability is move-only. The private client boundary will own proof,
// confirmation, consumption and durable recording. No production constructor
// or public tool exists until that boundary is joined.
#[allow(dead_code)]
mod private {
    use super::*;

    pub(super) enum Action {
        Read,
        Replace(Zeroizing<String>),
    }
    pub(super) struct Committed {
        pub installation: Weak<Shell>,
        pub epoch: u64,
        pub requester: Uuid,
        pub exchange: Uuid,
        pub root: Value,
        pub invocation: Uuid,
        pub resource: Value,
        pub action: Action,
    }
    pub(super) enum Answer {
        Read(Zeroizing<String>),
        Replaced,
        Failed,
        ExtensionRejected { extension_revision: &'static str },
        ClientCredential,
        Unavailable,
        Unknown,
    }

    impl Committed {
        fn current(&self, shell: &Arc<Shell>) -> Option<Arc<conduit_controller::State>> {
            if !Weak::ptr_eq(&self.installation, &Arc::downgrade(shell))
                || shell.epoch().ok()? != self.epoch
                || self.requester.is_nil()
                || self.exchange.is_nil()
                || self.invocation.is_nil()
                || self.resource["state"] != "ready"
                || self.resource.get("runtime").is_some()
            {
                return None;
            }
            let state = shell.state().ok()?;
            if !state.objects.contains(&self.resource)
                || !state.objects.iter().any(|o| {
                    o["id"] == self.root
                        && o["kind"] == "Interface"
                        && o["name"] == "root"
                        && o.get("spec").is_none()
                })
            {
                return None;
            }
            Some(state)
        }
    }

    pub(super) fn interpret(answer: Value, write: bool) -> Answer {
        // Whatever this does not move into the answer, the value included, is cleared.
        let mut answer = Wiped::new(answer);
        if answer["kind"] == "protocol-error" && answer["code"] == -32021 {
            return Answer::ExtensionRejected {
                extension_revision: "v0",
            };
        }
        let r = &mut answer["result"];
        if !valid_result(r) {
            return Answer::Unknown;
        }
        let meta = &r["_meta"];
        if meta.get("io.github.shrav-k.conduit/reason").is_some()
            || meta.get("io.github.shrav-k.conduit/restriction").is_some()
        {
            return Answer::Unknown;
        }
        match (
            meta["io.github.shrav-k.conduit/outcome"].as_str(),
            r["isError"] == true,
        ) {
            (Some("failed"), true) if r.get("structuredContent").is_none() => Answer::Failed,
            (Some("succeeded"), false) if write && r.get("structuredContent").is_none() => {
                Answer::Replaced
            }
            (Some("succeeded"), false)
                if !write
                    && r["structuredContent"]
                        .as_object()
                        .is_some_and(|m| m.len() == 1) =>
            {
                match r["structuredContent"]["value"].take() {
                    Value::String(value) => Answer::Read(Zeroizing::new(value)),
                    _ => Answer::Unknown,
                }
            }
            _ => Answer::Unknown,
        }
    }

    impl Runner {
        pub(super) async fn consume(&self, mut decision: Committed) -> Answer {
            let Some(shell) = self.inner.shell.upgrade() else {
                return Answer::Unavailable;
            };
            let Some(generation) = self.inner.check(false) else {
                return Answer::Unavailable;
            };
            let write = matches!(decision.action, Action::Replace(_));
            let tool = if write {
                "set-secret.v1"
            } else {
                "get-secret.v1"
            };
            let op = format!("{}#{tool}", shell.context.core_package);
            let resource = &decision.resource;
            let item = &resource["resolved_implementations"][&op];
            let ext = json!({"extensions":{EXT:{"revision":"v0"}}});
            let ready = async {
                let state = decision.current(&shell)?;
                if item["item"]["plain"] == true {
                    return None;
                }
                let mut pipe = self.inner.open_store(
                    &state,
                    &resource["id"],
                    item,
                    &decision.invocation.to_string(),
                )?;
                pipe.initialize().await?;
                pipe.discover(json!({"method":"server/discover","params":{"_meta":{
                    "io.modelcontextprotocol/protocolVersion":VERSION,
                    "io.modelcontextprotocol/clientCapabilities":ext
                }}}))
                .await?;
                Some(pipe)
            };
            let Ok(Some(mut pipe)) = tokio::time::timeout(shell.config.call_timeout, ready).await
            else {
                return Answer::Unavailable;
            };
            if decision.current(&shell).is_none() || self.inner.check(false) != Some(generation) {
                return Answer::Unavailable;
            }
            let mut call = Wiped::new(
                json!({"method":"tools/call","params":{"name":tool,"arguments":{},"_meta":{
                    "io.modelcontextprotocol/clientCapabilities":ext,
                    "io.github.shrav-k.conduit/object":resource["id"],
                    "io.github.shrav-k.conduit/revision":resource["revision"],
                    "io.github.shrav-k.conduit/config":resource["config"],
                    "io.github.shrav-k.conduit/invocation":decision.invocation.to_string(),
                    "io.github.shrav-k.conduit/caller":decision.root,
                    "io.github.shrav-k.conduit/operation":op,
                    "io.github.shrav-k.conduit/filters":[]
                }}}),
            );
            if let Action::Replace(value) = &mut decision.action {
                call["params"]["arguments"]["value"] = Value::String(std::mem::take(&mut **value));
            }
            // A fresh pipe has exactly one attempt. Nothing following this send retries it.
            let Ok(Some(answer)) =
                tokio::time::timeout(shell.config.call_timeout, pipe.call(call, !write)).await
            else {
                return Answer::Unknown;
            };
            // Interpreted first, so a value read for a stale generation is cleared.
            let answer = interpret(answer, write);
            if self.inner.check(false) != Some(generation) {
                return Answer::Unknown;
            }
            match answer {
                Answer::Read(s) if shell.authority.is_client_token(&s) => Answer::ClientCredential,
                answer => answer,
            }
        }
    }
}

// Keep the stricter envelope and required-content checks, then decode as the controller
// does (IFC-009). A failure on either side settles unknown, and a set is never resent.
fn valid_result(r: &mut Value) -> bool {
    r.get("resultType").is_none_or(|v| v == "complete")
        && r.get("isError").is_none_or(Value::is_boolean)
        && r.get("_meta").is_none_or(Value::is_object)
        && r["content"].as_array().is_some_and(|blocks| {
            blocks.iter().all(|b| {
                b["type"] == "text"
                    && b["text"].is_string()
                    && b.get("_meta").is_none_or(Value::is_object)
                    && b.get("annotations").is_none_or(Value::is_object)
            })
        })
        && conduit_controller::requests::decodes_as_tool_result(r)
}

#[cfg(test)]
mod archive;
#[cfg(test)]
mod tests {
    use super::archive::archive;
    use super::*;
    use private::{Action, Answer, Committed, interpret};

    #[test]
    fn reply_lines_stay_in_one_buffer_that_never_grows() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let long = vec![b'x'; LIMIT as usize];
        let stream = [b"one\ntwo\n".as_slice(), b"\nthree", b"\n", &long, b"\n"].concat();
        let mut replies = Replies::new(stream.as_slice());
        let start = replies.pending.as_ptr();
        let capacity = replies.pending.capacity();
        runtime.block_on(async {
            let lines: [&[u8]; 4] = [b"one\n", b"two\n", b"\n", b"three\n"];
            for expected in lines {
                assert_eq!(
                    replies.line(LIMIT as usize).await.unwrap().as_slice(),
                    expected
                );
            }
            // A line without its LF inside the limit, and then the end of output, give nothing.
            assert!(replies.line(LIMIT as usize).await.is_none());
            let mut short = Replies::new(b"abc".as_slice());
            assert!(short.line(64).await.is_none());
            let mut banner = Replies::new(b"running 1 test\n".as_slice());
            assert!(banner.line(8).await.is_none());
        });
        assert!(replies.pending.as_ptr() == start && replies.pending.capacity() == capacity);
    }

    #[test]
    fn a_deeply_nested_reply_is_cleared_without_recursion() {
        // Built by moving each level in, since `json!` would serialize the value again.
        let mut value = Value::String("synthetic".into());
        for depth in 0..200_000 {
            value = if depth % 2 == 0 {
                Value::Array(vec![value])
            } else {
                Value::Object(serde_json::Map::from_iter([("k".to_owned(), value)]))
            };
        }
        // A recursive walk or drop would overflow the test thread's stack here.
        drop(Wiped::new(value));
        let mut nested = json!([[["synthetic"]]]);
        crate::wipe(&mut nested);
        assert!(nested.is_null());
    }

    #[test]
    fn malformed_content_annotation_cannot_settle_a_set_or_a_read() {
        const OUT: &str = "io.github.shrav-k.conduit/outcome";
        let typed = |r: &Value| serde_json::from_value::<rmcp::model::CallToolResult>(r.clone());
        for write in [true, false] {
            let mut valid = json!({"isError":false,"content":[],"_meta":{OUT:"succeeded"}});
            if !write {
                valid["structuredContent"] = json!({"value":"synthetic"});
            }
            let mut malformed = valid.clone();
            malformed["content"] =
                json!([{"type":"text","text":"ack","annotations":{"audience":17}}]);
            // The pinned SDK's decoder is the control for both shapes.
            assert!(typed(&valid).is_ok() && typed(&malformed).is_err());
            for id in [3, 5] {
                let wire = |r: &Value| format!("{}\n", json!({"jsonrpc":"2.0","id":id,"result":r}));
                let settled = interpret(reply(wire(&valid).as_bytes(), id).unwrap(), write);
                assert!(matches!(
                    (write, settled),
                    (true, Answer::Replaced) | (false, Answer::Read(_))
                ));
                assert!(
                    reply(wire(&malformed).as_bytes(), id)
                        .is_none_or(|v| matches!(interpret(v, write), Answer::Unknown))
                );
            }
            // The private path decodes on its own, even for an answer no reader checked.
            let unread = json!({"kind":"result","result":malformed});
            assert!(matches!(interpret(unread, write), Answer::Unknown));
        }
    }

    #[test]
    fn a_failed_reply_keeps_no_reflected_text() {
        let marker = "reflected-marker";
        let wire = format!(
            "{}\n",
            json!({"jsonrpc":"2.0","id":3,"result":{
            "content":[{"type":"text","text":marker}],"isError":true,
            "_meta":{"io.github.shrav-k.conduit/outcome":"failed"}}})
        );
        let parsed = reply(wire.as_bytes(), 3).unwrap();
        assert!(!parsed.to_string().contains(marker));
        let completion: conduit_controller::requests::Completion =
            serde_json::from_value(parsed.clone()).unwrap();
        assert!(!format!("{completion:?}").contains(marker));
        let input: conduit_controller::Input = serde_json::from_value(json!({"kind":"complete",
            "evidence":{"time":"2026-01-01T00:00:00Z","ids":[]},"invocation":"read","attempt":1,
            "completion":parsed.clone()}))
        .unwrap();
        assert!(!format!("{input:?}").contains(marker));
        assert!(matches!(interpret(parsed, true), Answer::Failed));
    }

    #[test]
    fn only_a_complete_matching_reply_settles_the_single_attempt() {
        const OUT: &str = "io.github.shrav-k.conduit/outcome";
        let success = json!({"isError":false,"content":[],"_meta":{OUT:"succeeded"}});
        let wire = |r: Value| format!("{}\n", json!({"jsonrpc":"2.0","id":3,"result":r}));
        for (name, bad) in [
            ("isError", json!("false")),
            ("isError", json!(true)),
            ("resultType", json!("input_required")),
            ("content", json!([{}])),
            ("content", json!([{"type":"text","text":3}])),
            (
                "content",
                json!([{"type":"text","text":"ack","annotations":{"audience":17}}]),
            ),
            ("content", Value::Null),
            ("structuredContent", json!({"value":"echo"})),
            ("_meta", json!({OUT:"failed"})),
        ] {
            let mut r = success.clone();
            r[name] = bad;
            let w = wire(r);
            assert!(reply(w.trim_end().as_bytes(), 3).is_none());
            assert!(reply(w.as_bytes(), 4).is_none());
            assert!(
                reply(w.as_bytes(), 3)
                    .is_none_or(|v| matches!(interpret(v, true), Answer::Unknown))
            );
        }
        let rejected = format!(
            "{}\n",
            json!({"jsonrpc":"2.0","id":3,"error":{"code":-32021,"message":"echo",
          "data":{"requiredCapabilities":{"extensions":{EXT:{"revision":"v1"}}}}}})
        );
        let parsed = reply(rejected.as_bytes(), 3).unwrap();
        assert!(!parsed.to_string().contains("echo"));
        assert!(matches!(
            interpret(parsed, true),
            Answer::ExtensionRejected {
                extension_revision: "v0"
            }
        ));
        for w in [
            "",
            "{}\n",
            "[]\n",
            "{\n",
            "{\"id\":3,\"jsonrpc\":\"2.0\",\"result\":{},\"error\":{}}\n",
        ] {
            assert!(reply(w.as_bytes(), 3).is_none());
        }
        assert!(matches!(
            interpret(reply(wire(success).as_bytes(), 3).unwrap(), true),
            Answer::Replaced
        ));
    }

    #[test]
    fn committed_private_calls_bind_the_held_program_and_pinned_directory() {
        use crate::{MissingExecutor, boundary};
        use sha2::{Digest, Sha256};
        let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../..")
            .canonicalize()
            .unwrap();
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().canonicalize().unwrap();
        let store = base.join("store");
        let dir = base.join("store-secrets");
        crate::daemon::secrets(&dir, true).unwrap();
        let shell = Arc::new(
            Shell::open(
                &store,
                boundary::context(&repo).unwrap(),
                crate::Config::default(),
            )
            .unwrap(),
        );
        let submit = |input| shell.submit(input, &MissingExecutor).unwrap();
        submit(
            json!({"kind":"first-start","machine":crate::local_machine(BTreeMap::new()).unwrap()}),
        );
        let (read_only, _) = archive(&repo, &base, super::archive::READ_ONLY);
        let err = boundary::install_package(&shell, &repo, &read_only).unwrap_err();
        assert!(
            err.contains("SEC-005") && err.contains("set-secret.v1"),
            "{err}"
        );
        let (file, digest) = archive(&repo, &base, "secrets-file");
        boundary::install_package(&shell, &repo, &file).unwrap();
        let locate = |kind: &str, name: &str| {
            shell
                .state()
                .unwrap()
                .objects
                .iter()
                .find(|o| o["kind"] == kind && o["name"] == name && o.get("spec").is_none())
                .unwrap()
                .clone()
        };
        let root = locate("Interface", "root")["id"].clone();
        let state = shell.state().unwrap();
        let grant = state
            .objects
            .iter()
            .find(|o| o["consumer"] == root && o["local_name"] == "management")
            .unwrap();
        let api = &shell.context.templates["root-management"]["apiVersion"];
        let registered = submit(
            json!({"kind":"register-project","snapshots":[],"builtin":shell.context.builtin,
          "project":{"directory":null,"manifest":{"apiVersion":api,"address":"example.org/test/store","packages":{FILE:{"version":"0.1.0","digest":digest}}},
          "documents":[{"apiVersion":api,"kind":"Resource","metadata":{"name":"fixed-t"},
          "spec":{"type":format!("{FILE}#file-secret.v1"),"config":{"entry":"fixed"}}},
          {"apiVersion":api,"kind":"Resource","metadata":{"name":"fixed"},"from":"#fixed-t","machine":"local","owner":"core"}]},
          "request":{"sender":root,"caller":root,"conduit":grant["id"],"target":grant["target"],"operation":format!("{}#register.v1",shell.context.core_package)}}),
        );
        assert_eq!(registered["accepted"], true, "{registered}");
        let setup = submit(
            json!({"kind":"invoke","request":{"identity":{"kind":"object","id":root},
            "tool":"core.set-up.v1","arguments":{"object":{"kind":"Resource","name":"fixed"}}}}),
        );
        assert_eq!(setup["isError"], false, "{setup}");
        let resource = locate("Resource", "fixed");
        let guard = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("conduit");
        let runner = Runner::for_test(&shell, guard).unwrap();
        let pinned = base.join("pinned");
        fs::rename(&dir, &pinned).unwrap();
        crate::daemon::secrets(&dir, true).unwrap();
        fs::write(dir.join("fixed"), b"other").unwrap();
        let decision = |action| Committed {
            installation: Arc::downgrade(&shell),
            epoch: shell.epoch().unwrap(),
            requester: Uuid::new_v4(),
            exchange: Uuid::new_v4(),
            root: root.clone(),
            invocation: Uuid::new_v4(),
            resource: resource.clone(),
            action,
        };
        let call = |d| runner._runtime.block_on(runner.consume(d));
        let before = shell.state().unwrap();
        for field in [
            "machine",
            "config",
            "id",
            "revision",
            "held",
            "resolved_implementations",
        ] {
            let mut stale = decision(Action::Replace(Zeroizing::new("wrong".into())));
            stale.resource[field] = Value::Null;
            assert!(matches!(call(stale), Answer::Unavailable));
            assert!(!pinned.join("fixed").exists());
        }
        let mut markers = vec![];
        for value in [
            format!("λ-{}\r\n\n", Uuid::new_v4()),
            format!("β-{}", Uuid::new_v4()),
        ] {
            assert!(matches!(
                call(decision(Action::Replace(Zeroizing::new(value.clone())))),
                Answer::Replaced
            ));
            assert!(matches!(call(decision(Action::Read)),Answer::Read(v) if *v==value));
            assert!(fs::read(pinned.join("fixed")).unwrap() == value.as_bytes());
            assert_eq!(fs::read(dir.join("fixed")).unwrap(), b"other");
            assert_eq!(
                locate("Resource", "fixed")["revision"],
                resource["revision"]
            );
            assert_eq!(runner.running_count(), 0);
            markers.push(value[3..19].to_owned());
            markers.push(format!("{:x}", Sha256::digest(value.as_bytes())));
            fn scan(p: &Path, markers: &[String]) {
                for entry in fs::read_dir(p).unwrap() {
                    let path = entry.unwrap().path();
                    if path.is_dir() {
                        scan(&path, markers);
                    } else if path.is_file() {
                        let bytes = fs::read(path).unwrap();
                        for marker in markers {
                            assert!(!bytes.windows(marker.len()).any(|w| w == marker.as_bytes()));
                        }
                    }
                }
            }
            scan(&store, &markers);
            // Even derived data like the byte length would change this snapshot.
            assert!(
                serde_json::to_vec(&*before).unwrap()
                    == serde_json::to_vec(&*shell.state().unwrap()).unwrap()
            );
        }
        assert_eq!(before.records, shell.state().unwrap().records);
        runner.shutdown();
    }
}
