use crate::{Config, MissingExecutor, Shell, boundary};
use serde_json::{Value, json};
use std::{path::Path, sync::Arc};

const REPO: &str = "https://code.example.org/team/source.git";

fn register(config: Value, ops: Value) -> (tempfile::TempDir, Arc<Shell>, Value) {
    register_project(config, ops, false)
}

fn register_project(
    config: Value,
    ops: Value,
    second: bool,
) -> (tempfile::TempDir, Arc<Shell>, Value) {
    register_with_lease(config, ops, second, None)
}

fn register_with_lease(
    config: Value,
    ops: Value,
    second: bool,
    lease: Option<&str>,
) -> (tempfile::TempDir, Arc<Shell>, Value) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let facts = root.join("conformance/language/contracts/protocol-facts");
    let dir = tempfile::tempdir().unwrap();
    let shell = Arc::new(
        Shell::open(
            &dir.path().join("store"),
            boundary::context(&root).unwrap(),
            Config::default(),
        )
        .unwrap(),
    );
    let mut case = boundary::value(&facts.join("case.yaml")).unwrap();
    if let Some(length) = lease {
        case["steps"][0]["input"]["machine"]["lease"] = json!(length);
    }
    shell
        .submit(
            json!({"kind":"first-start","machine":case["steps"][0]["input"]["machine"]}),
            &MissingExecutor,
        )
        .unwrap();
    let spec = conduit_loader::Specification::read(&root.join("spec")).unwrap();
    let package = boundary::project(&root.join("packages/egress"), &spec).unwrap();
    let read = |name: &str| {
        serde_json::from_slice::<Vec<Value>>(&std::fs::read(facts.join(name)).unwrap()).unwrap()
    };
    let mut docs = read("same-documents.json");
    let mut manifest = boundary::value(&facts.join("same-manifest.json")).unwrap();
    if config["credential"].is_object() {
        manifest["implementations"]["provider"] = json!({"command":["synthetic-provider"],
            "implements":["github.com/shrav-k/conduit/core#get-secret.v1",
                          "github.com/shrav-k/conduit/core#set-secret.v1"]});
        docs.extend([
            json!({"kind":"Type","metadata":{"name":"stored.v1"},"spec":{
                "family":"Resource","machine":{"kinds":["computer"],"platforms":["darwin/arm64"]},
                "offers":["github.com/shrav-k/conduit/core#secret.v1"],
                "implementation":{"github.com/shrav-k/conduit/core#get-secret.v1":"#provider",
                                  "github.com/shrav-k/conduit/core#set-secret.v1":"#provider"},
                "records":{"inputs":false,"outputs":false},"schema":{"type":"object"}}}),
            json!({"kind":"Resource","metadata":{"name":"stored-t"},"spec":{"type":"#stored.v1","config":{}}}),
            json!({"kind":"Resource","metadata":{"name":"stored"},"from":"#stored-t","owner":"core","machine":"lab-host"})
        ].map(|mut d| {d["apiVersion"]=docs[0]["apiVersion"].clone(); d}));
    }
    let mut source = read("source-documents.json");
    let address = "example.org/conduit/egress";
    let digest = conduit_controller::packages::project_digest(&package).unwrap();
    manifest["packages"] = json!({(address):{"version":"0.1.0","digest":digest}});
    source[1]["spec"] = json!({"type":format!("{address}#repository.v1"),"config":config});
    source[3]["spec"]["operations"] = ops;
    if second {
        let mut duplicate = source[4].clone();
        duplicate["metadata"]["name"] = json!("duplicate");
        let mut template = source[1].clone();
        template["metadata"]["name"] = json!("other-t");
        template["spec"]["config"]["repository"] = json!("https://code.example.org/team/other.git");
        let mut other = source[2].clone();
        other["metadata"]["name"] = json!("other");
        other["from"] = json!("#other-t");
        let mut alternate = source[4].clone();
        alternate["metadata"]["name"] = json!("alternate");
        alternate["target"]["name"] = json!("other");
        source.extend([duplicate, template, other, alternate]);
    }
    docs.extend(source.into_iter().skip(1));
    let snapshots = json!([{"source":"preinstalled-snapshot","address":address,"version":"0.1.0","digest":digest,"project":package}]);
    let reply = submit_project(&shell, manifest, docs, snapshots);
    (dir, shell, reply)
}

fn submit_project(shell: &Shell, manifest: Value, docs: Vec<Value>, snapshots: Value) -> Value {
    let state = shell.state().unwrap();
    let id = &state.objects[4]["id"];
    shell.submit(json!({"kind":"register-project","builtin":shell.context.builtin,
        "snapshots":snapshots,"project":{"manifest":manifest,"documents":docs},
        "request":{"sender":id,"caller":id,"conduit":state.objects[5]["id"],
        "target":state.objects[2]["id"],"operation":format!("{}#register.v1",shell.context.core_package)}}), &MissingExecutor).unwrap()
}

#[test]
fn repository_registration() {
    for config in [
        json!({"repository":REPO}),
        json!({"repository":REPO,"credential":null}),
    ] {
        let (_dir, shell, reply) = register(config, json!(["fetch"]));
        assert_eq!(reply["accepted"], true, "{}", reply["diagnostics"]);
        assert!(
            shell
                .state()
                .unwrap()
                .objects
                .iter()
                .any(|o| o["name"] == "checkout"
                    && o["state"] == "registered"
                    && o["open"] != true)
        );
    }
    for config in [
        json!({}),
        json!({"repository":1}),
        json!({"repository":""}),
        json!({"repository":"https://code.example.org"}),
        json!({"repository":"http://code.example.org/team/source.git"}),
        json!({"repository":"https://user@code.example.org/team/source.git"}),
        json!({"repository":"https://code.example.org/team/source.git?ref=head"}),
        json!({"repository":"https://code.example.org/team/source.git#ref"}),
        json!({"repository":"https://code.example.org/team//source.git"}),
        json!({"repository":REPO,"credential":"literal"}),
        json!({"repository":REPO,"extra":true}),
        json!({"repository":"https://code.example.org/team/../source.git"}),
    ] {
        let (_, _, reply) = register(config, json!([]));
        assert_eq!(reply["accepted"], false);
        assert_eq!(reply["reason"], "invalid");
    }
}

fn command(shell: &Shell, tool: &str, args: Value) {
    let root = shell.state().unwrap().objects[4]["id"].clone();
    let reply=shell.submit(json!({"kind":"invoke","request":{"identity":{"kind":"object","id":root},"tool":tool,"arguments":args}}),&MissingExecutor).unwrap();
    assert_eq!(reply["isError"], false, "{}", reply["error"]);
}

fn opened(ops: Value) -> (tempfile::TempDir, Arc<Shell>) {
    let (dir, shell, reply) = register(json!({"repository":REPO}), ops);
    assert_eq!(reply["accepted"], true, "{}", reply["diagnostics"]);
    command(&shell, "access.open.v1", json!({"conduit":"checkout"}));
    (dir, shell)
}

#[test]
fn operation_is_specific_to_one_open_git_grant() {
    let check = |grant: &Value, op: &str| {
        conduit_controller::grants::git_operation(grant, op).map_err(|e| e.diagnostic().1)
    };
    use conduit_controller::grants;
    for (ops, result) in [
        (json!([]), Err("ACC-001")),
        (json!(["fetch"]), Ok(())),
        (json!({"fetch":{"when":"true"}}), Err("ACC-014")),
        (
            json!({"fetch":{"rate":{"calls":1,"per":"1h"}}}),
            Err("ACC-014"),
        ),
    ] {
        let (_dir, shell) = opened(ops);
        let state = shell.state().unwrap();
        let grant = state
            .objects
            .iter()
            .find(|o| o["name"] == "checkout")
            .unwrap();
        assert_eq!(check(grant, "fetch"), result);
        assert!(!grants::includes(grant, "fetch"));
        assert_eq!(check(&state.objects[5], "fetch"), Err("ACC-001"));
        assert_eq!(check(grant, "push"), Err("ACC-001"));
    }
}

#[test]
fn requests_are_checked_separately() {
    use super::{Error, RouteBinding, git};
    use hyper::Request;
    let (_dir, shell) = opened(json!(["fetch", "push"]));
    let state = shell.state().unwrap();
    let id = |name: &str| {
        state
            .objects
            .iter()
            .find(|o| o["name"] == name && o.get("spec").is_none())
            .unwrap()["id"]
            .as_str()
            .unwrap()
    };
    let instance = crate::machine::Instance::fixture(id("worker"), id("lab-host"), "container");
    let route = RouteBinding::resolve(&state, &instance, 1, 1, id("checkout")).unwrap();
    let check = |method: &str, path: &str, host: &str, media: &str| {
        let req = Request::builder()
            .method(method)
            .uri(path)
            .header("host", host)
            .header("content-type", media)
            .body(())
            .unwrap();
        let (op, shape) = git::classify(&req, &route);
        route.decide(&state, op, shape, true)
    };
    let host = "git.conduit.internal";
    let get = "/team/source.git/info/refs?service=git-upload-pack";
    let media = "application/x-git-upload-pack-request";
    assert_eq!(check("GET", get, host, ""), Ok(()));
    assert_eq!(
        check("POST", "/team/other.git/git-upload-pack", host, media),
        Err(Error::Denied)
    );
    assert_eq!(
        check("POST", "/team/source.git/git-upload-pack", host, media),
        Ok(())
    );
    let push_get = "/team/source.git/info/refs?service=git-receive-pack";
    assert_eq!(check("GET", push_get, host, ""), Err(Error::Push));
    assert_eq!(
        check(
            "POST",
            "/team/source.git/git-receive-pack",
            host,
            "application/x-git-receive-pack-request"
        ),
        Err(Error::Push)
    );
    // A listed push takes precedence over the malformed discovery method.
    assert_eq!(check("POST", push_get, host, ""), Err(Error::Push));
    for h in ["code.example.org", "git.conduit.internal:80"] {
        assert_eq!(check("GET", get, h, ""), Err(Error::Denied));
    }
    for path in [
        "/team/../source.git/git-upload-pack",
        "/team%2fsource.git/git-upload-pack",
        "/team/source.git/info/refs?service=git-upload-pack&extra=1",
    ] {
        assert_eq!(check("GET", path, host, ""), Err(Error::Unreadable));
    }
    assert_eq!(
        check(
            "POST",
            "/team/source.git/git-upload-pack",
            host,
            "text/plain"
        ),
        Err(Error::Invalid)
    );
}

#[test]
fn failed_refusal_record_is_unavailable_and_kept_late() {
    use super::{Audit, Error, RouteBinding};
    let (_dir, shell) = opened(json!(["fetch"]));
    let state = shell.state().unwrap();
    let id = |name: &str| {
        state
            .objects
            .iter()
            .find(|o| o["name"] == name && o.get("spec").is_none())
            .unwrap()["id"]
            .as_str()
            .unwrap()
    };
    let instance = crate::machine::Instance::fixture(id("worker"), id("lab-host"), "container");
    let route = RouteBinding::resolve(&state, &instance, 1, 1, id("checkout")).unwrap();
    let audit = Audit::new(&shell, &route, "push");
    shell
        .writer
        .lock()
        .unwrap()
        .store
        .faults
        .borrow_mut()
        .extend([crate::store::WriteFault::Write; 2]);
    assert_eq!(audit.decision(Err(Error::Denied)), Err(Error::Record));
    assert_eq!(shell.state().unwrap().records.len(), state.records.len());
    assert_eq!(
        Audit::new(&shell, &route, "push").decision(Err(Error::Denied)),
        Err(Error::Denied)
    );
    let after = shell.state().unwrap();
    let records = &after.records[state.records.len()..];
    assert_eq!(records.len(), 4);
    let c = &shell.context;
    let schema = &c.core_environment.scopes["core"].contracts["record.v1"]["spec"];
    for (i, r) in records.iter().enumerate() {
        assert!(
            c.core_environment
                .valid("core", schema, r, &c.core_package)
                .unwrap()
        );
        assert_eq!(r["data"]["gitOperation"], "push");
        assert_eq!(
            r["data"]["ruleId"],
            if i < 2 { "REC-007" } else { "ACC-001" }
        );
        assert_eq!(
            r["data"]["refusalTier"],
            if i < 2 { Value::Null } else { json!(1) }
        );
        assert_eq!(r["data"]["instance"], instance.id.to_string());
    }
}

fn credentialed() -> (tempfile::TempDir, Arc<Shell>) {
    credentialed_with(json!(["fetch"]))
}

fn credentialed_with(ops: Value) -> (tempfile::TempDir, Arc<Shell>) {
    let (dir, shell, reply) = register(
        json!({"repository":REPO,
        "credential":{"kind":"Resource","name":"stored"}}),
        ops,
    );
    assert_eq!(reply["accepted"], true, "{}", reply["diagnostics"]);
    command(&shell, "access.open.v1", json!({"conduit":"checkout"}));
    (dir, shell)
}

#[test]
fn delivery_needs_a_receiver() {
    let (_dir, shell) = credentialed();
    let state = shell.state().unwrap();
    let (start, grant) = start_and_grant(&state);
    let b = super::RouteBinding::resolve(&state, &start, 1, 1, &grant).unwrap();
    assert_eq!(
        b.decide(&state, "fetch", Ok(()), false),
        Err(super::Error::Missing)
    );
}

fn start_and_grant(state: &conduit_controller::State) -> (crate::machine::Instance, String) {
    let id = |name: &str| {
        state
            .objects
            .iter()
            .find(|o| o["name"] == name && o.get("spec").is_none())
            .unwrap()["id"]
            .as_str()
            .unwrap()
    };
    (
        crate::machine::Instance::fixture(id("worker"), id("lab-host"), "container"),
        id("checkout").into(),
    )
}

#[derive(Clone)]
pub(super) struct Peer(std::net::SocketAddr, Option<Arc<Gate>>, bool);

// A single durable write and its test-store readback can exceed 20 s under
// load. Only the next expected checkpoint starts a fresh inactivity guard.
const GATE_IDLE: std::time::Duration = std::time::Duration::from_secs(20);
const COMMIT_IDLE: std::time::Duration = std::time::Duration::from_secs(60);

struct Gate {
    stop: &'static str,
    reached: std::sync::mpsc::Sender<&'static str>,
    resume: std::sync::Mutex<std::sync::mpsc::Receiver<Signal>>,
}

enum Signal {
    Recovering,
    Resume,
}

struct Barrier {
    stop: &'static str,
    waiting: std::sync::mpsc::Receiver<&'static str>,
    signal: std::sync::mpsc::Sender<Signal>,
}

impl Barrier {
    fn wait(&self) {
        for next in ["decision", "record", "dispatch", "application", "write"] {
            let idle = match next {
                "record" | "dispatch" => COMMIT_IDLE,
                _ => GATE_IDLE,
            };
            let at = self.waiting.recv_timeout(idle).unwrap_or_else(|error| {
                panic!(
                    "git request missed {next} while waiting for the {} pause ({error})",
                    self.stop
                )
            });
            assert_eq!(at, next);
            if at == self.stop {
                return;
            }
        }
        panic!("unknown git pause point {}", self.stop);
    }

    fn resume(&self) {
        self.signal.send(Signal::Resume).unwrap();
    }
}

impl Peer {
    fn gated(addr: std::net::SocketAddr, stop: &'static str) -> (Self, Barrier) {
        let (reached, waiting) = std::sync::mpsc::channel();
        let (signal, rx) = std::sync::mpsc::channel();
        let gate = Gate {
            stop,
            reached,
            resume: std::sync::Mutex::new(rx),
        };
        (
            Self(addr, Some(Arc::new(gate)), false),
            Barrier {
                stop,
                waiting,
                signal,
            },
        )
    }

    pub(super) fn pause(&self, at: &'static str) {
        let Some(gate) = &self.1 else { return };
        gate.reached.send(at).unwrap();
        if gate.stop == at {
            let rx = gate.resume.lock().unwrap();
            if let Signal::Recovering = rx.recv_timeout(GATE_IDLE).unwrap() {
                assert!(matches!(
                    rx.recv_timeout(COMMIT_IDLE).unwrap(),
                    Signal::Resume
                ));
            }
        }
    }
    pub(super) async fn connect(&self, host: &str) -> Result<tokio::net::TcpStream, super::Error> {
        assert!(self.0.ip().is_loopback());
        let socket = tokio::net::TcpStream::connect(self.0)
            .await
            .map_err(|_| super::Error::Transport)?;
        if self.2 {
            super::git::verify(host, socket).await?;
            panic!("untrusted synthetic peer accepted");
        }
        Ok(socket)
    }
}

#[test]
fn addresses_and_trust() {
    for addr in [
        "127.0.0.1",
        "169.254.1.2",
        "::1",
        "::ffff:127.0.0.1",
        "fc00::2",
        "192.168.12.3",
        "2001:db8::5",
    ] {
        assert!(!super::git::public(addr.parse().unwrap()))
    }
    // Cover both bounds of the shared address range and the adjacent networks.
    for octet in 63..=128 {
        let ip = std::net::IpAddr::from([100, octet, 0, 0]);
        assert_eq!(super::git::public(ip), !(64..128).contains(&octet));
    }
    assert!(super::git::trust().is_ok());
    runtime().block_on(async {
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let live = listener.local_addr().unwrap();
        let closed = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap()
            .local_addr()
            .unwrap();
        let socket = super::git::dial(&[closed, live]).await.unwrap();
        assert_eq!(socket.peer_addr().unwrap(), live);
    });
}

use super::{
    Delivery, Error,
    receiver::{ApplyError, Credentialer, UpstreamRequest},
};
use axum::body::{Body, Bytes, to_bytes};
use hyper::{Request, Response};
use std::{
    io::Write,
    process::{Command, Stdio},
    sync::atomic::{AtomicUsize, Ordering::SeqCst},
};
use tokio::sync::{mpsc, oneshot};

const MARKER: &[u8] = b"test-only-synthetic-marker";
struct Marker(Arc<AtomicUsize>, bool);
impl Credentialer for Marker {
    fn apply(
        &self,
        b: &super::RouteBinding,
        req: &mut UpstreamRequest<'_>,
    ) -> Result<(), ApplyError> {
        assert_eq!(b.repository.as_str(), REPO);
        self.0.fetch_add(1, SeqCst);
        req(MARKER)?;
        if self.1 { Err(ApplyError) } else { Ok(()) }
    }
}

type Ingress = mpsc::Sender<(Request<Bytes>, oneshot::Sender<Response<Body>>)>;
fn deliver(
    runner: &crate::runner::Runner,
    shell: &Shell,
    peer: Peer,
    receiver: Option<Box<dyn Credentialer>>,
) -> Ingress {
    let state = shell.state().unwrap();
    let (instance, grant) = start_and_grant(&state);
    *runner.inner.controlled.lock().unwrap() = Some(instance.clone());
    let b = super::RouteBinding::resolve(&state, &instance, 1, 1, &grant).unwrap();
    deliver_binding(runner, peer, receiver, &b).unwrap()
}

fn deliver_binding(
    runner: &crate::runner::Runner,
    peer: Peer,
    receiver: Option<Box<dyn Credentialer>>,
    b: &super::RouteBinding,
) -> Result<Ingress, Error> {
    deliver_with_limits(runner, peer, receiver, b, super::ReplyLimits::default())
}

fn deliver_with_limits(
    runner: &crate::runner::Runner,
    peer: Peer,
    receiver: Option<Box<dyn Credentialer>>,
    b: &super::RouteBinding,
    limits: super::ReplyLimits,
) -> Result<Ingress, Error> {
    let instance = runner.inner.controlled.lock().unwrap().clone().unwrap();
    let (ready, rx) = oneshot::channel();
    let d = Delivery {
        instance,
        grant: b.grant.clone(),
        epoch: b.epoch,
        generation: b.generation,
        revision: b.revision.clone(),
        target: b.target.clone(),
        target_revision: b.target_revision.clone(),
        limits,
        peer,
        receiver,
        ready,
    };
    assert!(
        runner
            .git
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .blocking_send(d)
            .is_ok()
    );
    rx.blocking_recv().unwrap()
}

async fn listen<F, Fut, B>(handler: F) -> std::net::SocketAddr
where
    F: Fn(Request<Bytes>) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Response<B>> + Send + 'static,
    B: Into<Body> + Send + 'static,
{
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let addr = listener.local_addr().unwrap();
    let handler = Arc::new(handler);
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let handler = handler.clone();
            tokio::spawn(async move {
                let svc = hyper::service::service_fn(move |req: Request<hyper::body::Incoming>| {
                    let handler = handler.clone();
                    async move {
                        let (parts, body) = req.into_parts();
                        let bytes = to_bytes(Body::new(body), 16 * 1024 * 1024).await.unwrap();
                        let reply = handler(Request::from_parts(parts, bytes)).await;
                        Ok::<_, std::convert::Infallible>(reply.map(Into::into))
                    }
                });
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(hyper_util::rt::TokioIo::new(stream), svc)
                    .await;
            });
        }
    });
    addr
}

fn git(dir: &Path, args: &[&str], input: &[u8]) -> std::process::Output {
    git_with_protocol(dir, args, input, None)
}

fn git_command(dir: &Path, args: &[&str]) -> Command {
    let mut command = Command::new("git");
    command
        .env_clear()
        .current_dir(dir)
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_ASKPASS", "/bin/false")
        .env("GIT_ALLOW_PROTOCOL", "http")
        .args([
            "-c",
            "credential.helper=",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "protocol.version=0",
            "-c",
            "http.extraHeader=Host: git.conduit.internal",
        ])
        .args(args);
    command
}

fn git_with_protocol(
    dir: &Path,
    args: &[&str],
    input: &[u8],
    protocol: Option<&str>,
) -> std::process::Output {
    let mut child = git_command(dir, args)
        .envs(protocol.map(|value| ("GIT_PROTOCOL", value)))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    child.wait_with_output().unwrap()
}

// These fixtures have one request source and no other writer. Git may see
// no bytes until all three records are durable, even as the store advances.
async fn while_committing<T>(shell: &Shell, operation: impl Future<Output = T>) -> T {
    let mut commits = shell.writer.lock().unwrap().store.publications.subscribe();
    tokio::pin!(operation);
    loop {
        tokio::select! {
            result = &mut operation => return result,
            changed = commits.changed() => changed.unwrap(),
            _ = tokio::time::sleep(COMMIT_IDLE) => panic!("git operation stalled without a store publication"),
        }
    }
}

async fn git_client(shell: &Shell, dir: &Path, args: &[&str]) -> std::process::Output {
    let mut command = tokio::process::Command::from(git_command(dir, args));
    command.stdin(Stdio::null()).kill_on_drop(true);
    while_committing(shell, command.output()).await.unwrap()
}

fn ok(dir: &Path, args: &[&str], input: &[u8]) -> String {
    successful(args, git(dir, args, input))
}

fn successful(args: &[&str], out: std::process::Output) -> String {
    assert!(out.status.success(), "git {} failed", args[0]);
    String::from_utf8(out.stdout).unwrap().trim().into()
}
fn repo(root: &Path, name: &str) -> (String, String) {
    let dir = root.join(name);
    std::fs::create_dir(&dir).unwrap();
    ok(&dir, &["init", "--bare", "--template="], b"");
    let blob = ok(&dir, &["hash-object", "-w", "--stdin"], name.as_bytes());
    let tree = ok(
        &dir,
        &["mktree"],
        format!("100644 blob {blob}\tfile\n").as_bytes(),
    );
    let author = "Test <test@example.invalid> 1000000000 +0000";
    let id = ok(
        &dir,
        &["hash-object", "-w", "-t", "commit", "--stdin"],
        format!("tree {tree}\nauthor {author}\ncommitter {author}\n\n{name}\n").as_bytes(),
    );
    ok(&dir, &["update-ref", "HEAD", &id], b"");
    (id, tree)
}

fn serve_repo(root: &Path, req: Request<Bytes>) -> Response<Bytes> {
    let path = req.uri().path();
    let name = path.split('/').nth(2).unwrap();
    assert!(matches!(name, "source.git" | "other.git"));
    let mut args = vec!["upload-pack", "--stateless-rpc"];
    let protocol = req.headers().get("git-protocol").map(|value| {
        assert_eq!(value, "version=2");
        "version=2"
    });
    let discovery = path.ends_with("/info/refs");
    let mut body = vec![];
    if discovery {
        args.push("--advertise-refs");
        if protocol.is_none() {
            body.extend_from_slice(b"001e# service=git-upload-pack\n0000");
        }
    }
    args.push(name);
    let mut decoded = Vec::new();
    let input = if let Some(encoding) = req.headers().get("content-encoding") {
        use std::io::Read;
        assert_eq!(encoding, "gzip");
        flate2::read::GzDecoder::new(req.body().as_ref())
            .read_to_end(&mut decoded)
            .unwrap();
        &decoded[..]
    } else {
        req.body().as_ref()
    };
    let out = git_with_protocol(root, &args, input, protocol);
    assert!(out.status.success());
    body.extend(out.stdout);
    let media = if discovery {
        "application/x-git-upload-pack-advertisement"
    } else {
        "application/x-git-upload-pack-result"
    };
    Response::builder()
        .header("content-type", media)
        .body(body.into())
        .unwrap()
}

async fn streaming(tx: &Ingress, req: Request<Bytes>) -> Response<Body> {
    let (reply, rx) = oneshot::channel();
    tx.send((req, reply)).await.unwrap();
    rx.await.unwrap()
}

async fn send(tx: &Ingress, req: Request<Bytes>) -> Response<Bytes> {
    let (parts, body) = streaming(tx, req).await.into_parts();
    Response::from_parts(parts, to_bytes(body, super::git::LIMIT).await.unwrap())
}
fn contains_marker(bytes: &[u8]) -> bool {
    bytes.windows(MARKER.len()).any(|s| s == MARKER)
}
fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap()
}

#[test]
fn thirty_branch_fetch_forwards_gzip_unchanged() {
    let (dir, shell) = credentialed();
    let root = dir.path();
    let remote = root.join("source.git");
    let init = |repo: &Path| {
        std::fs::create_dir(repo).unwrap();
        ok(repo, &["init", "--bare", "--template="], b"");
    };
    init(&remote);
    // Each branch needs its own want to make Git compress the POST.
    let commits: String = (0..30)
        .map(|n| format!("commit refs/heads/b{n}\ncommitter Test <test@example.invalid> 1000000000 +0000\ndata 3\n{n:02}\n\n"))
        .collect();
    ok(&remote, &["fast-import", "--quiet"], commits.as_bytes());
    let ids = |path: &Path| ok(path, &["for-each-ref", "--format=%(objectname)"], b"");
    let expected = ids(&remote);
    assert_eq!(expected.lines().count(), 30);

    let runner = crate::runner::Runner::for_test(&shell, root.join("unused")).unwrap();
    let runtime = runtime();
    let compressed = Arc::new(std::sync::Mutex::new(None));
    let original = compressed.clone();
    let gzipped = Arc::new(AtomicUsize::new(0));
    let gzip_count = gzipped.clone();
    let requests = Arc::new(AtomicUsize::new(0));
    let count = requests.clone();
    let origin = root.to_owned();
    let peer = runtime.block_on(listen(move |req| {
        count.fetch_add(1, SeqCst);
        assert!(req.headers()["authorization"].as_bytes() == MARKER);
        if req.headers().contains_key("content-encoding") {
            assert_eq!(req.method(), "POST");
            assert_eq!(req.headers().get_all("content-encoding").iter().count(), 1);
            assert_eq!(req.headers()["content-encoding"], "gzip");
            assert_eq!(original.lock().unwrap().take().as_ref(), Some(req.body()));
            gzip_count.fetch_add(1, SeqCst);
        }
        std::future::ready(serve_repo(&origin, req))
    }));
    let calls = Arc::new(AtomicUsize::new(0));
    let tx = deliver(
        &runner,
        &shell,
        Peer(peer, None, false),
        Some(Box::new(Marker(calls.clone(), false))),
    );
    let front = runtime.block_on(listen(move |req| {
        if req.headers().contains_key("content-encoding") {
            assert_eq!(req.method(), "POST");
            assert_eq!(req.headers().get_all("content-encoding").iter().count(), 1);
            assert_eq!(req.headers()["content-encoding"], "gzip");
            *compressed.lock().unwrap() = Some(req.body().clone());
        }
        let tx = tx.clone();
        async move { send(&tx, req).await }
    }));
    let url = format!("http://{front}/team/source.git");
    // Version 2 adds an uncompressed ls-refs POST before the fetch POST.
    for (version, legs) in [("0", 2), ("2", 3)] {
        let work = root.join(format!("client-v{version}"));
        init(&work);
        let before = shell.state().unwrap().records.len();
        let args = [
            "-c",
            &format!("protocol.version={version}"),
            "fetch",
            &url,
            "refs/heads/*:refs/remotes/o/*",
        ];
        successful(&args, runtime.block_on(git_client(&shell, &work, &args)));
        assert_eq!(ids(&work), expected);
        assert_eq!(requests.swap(0, SeqCst), legs);
        assert_eq!(calls.swap(0, SeqCst), legs);
        assert_eq!(gzipped.swap(0, SeqCst), 1);
        let state = shell.state().unwrap();
        let records = &state.records[before..];
        assert_eq!(records.len(), legs * 3);
        for leg in records.chunks_exact(3) {
            assert_request(
                leg,
                &["access-decision", "invocation-dispatched", "request-ended"],
            );
            assert_eq!(leg[0]["data"]["permitted"], true);
            assert_eq!(leg[2]["data"]["outcome"], "succeeded");
        }
    }
}

#[test]
fn ordinary_git() {
    for (auth, listed, null) in [
        (false, false, false),
        (false, false, true),
        (true, false, false),
        (true, true, false),
    ] {
        let ops = if listed {
            json!(["fetch", "push"])
        } else {
            json!(["fetch"])
        };
        let (dir, shell) = if auth {
            credentialed_with(ops)
        } else if null {
            let (dir, shell, reply) = register(json!({"repository":REPO,"credential":null}), ops);
            assert_eq!(reply["accepted"], true);
            command(&shell, "access.open.v1", json!({"conduit":"checkout"}));
            (dir, shell)
        } else {
            opened(ops)
        };
        let runner = crate::runner::Runner::for_test(&shell, dir.path().join("unused")).unwrap();
        let runtime = runtime();
        let root = dir.path();
        let (id, tree) = repo(root, "source.git");
        let other = repo(root, "other.git");
        assert_ne!(id, other.0);
        let work = root.join("client");
        std::fs::create_dir(&work).unwrap();
        ok(&work, &["init", "--bare", "--template="], b"");
        let remote = root.to_owned();
        let seen = Arc::new(AtomicUsize::new(0));
        let count = seen.clone();
        let state = shell.clone();
        let peer = runtime.block_on(listen(move |req| {
            assert_eq!(req.headers()["host"], "code.example.org");
            let mut values = req.headers().get_all("authorization").iter();
            if auth {
                assert!(values.next().is_some_and(|v| v.as_bytes() == MARKER));
            }
            assert!(values.next().is_none());
            assert!(
                !req.headers().contains_key("cookie")
                    && !req.headers().contains_key("proxy-authorization")
            );
            let snapshot = state.state().unwrap();
            assert_eq!(
                snapshot.records.last().unwrap()["type"],
                "invocation-dispatched"
            );
            count.fetch_add(1, SeqCst);
            std::future::ready(serve_repo(&remote, req))
        }));
        let calls = Arc::new(AtomicUsize::new(0));
        let receiver =
            auth.then(|| Box::new(Marker(calls.clone(), false)) as Box<dyn Credentialer>);
        let tx = deliver(&runner, &shell, Peer(peer, None, false), receiver);
        let direct = tx.clone();
        let front = runtime.block_on(listen(move |mut req| {
            let tx = tx.clone();
            async move {
                assert!(!contains_marker(req.body()));
                assert!(
                    req.headers()
                        .values()
                        .all(|v| !contains_marker(v.as_bytes()))
                );
                for header in ["cookie", "authorization", "proxy-authorization"] {
                    req.headers_mut()
                        .insert(header, "inert-worker-value".parse().unwrap());
                }
                let reply = send(&tx, req).await;
                assert!(!contains_marker(reply.body()));
                assert!(
                    reply
                        .headers()
                        .values()
                        .all(|v| !contains_marker(v.as_bytes()))
                );
                reply
            }
        }));
        let url = format!("http://{front}/team/source.git");
        let before = shell.state().unwrap().records.len();
        let out = runtime.block_on(git_client(&shell, &work, &["fetch", &url, "HEAD"]));
        assert!(!contains_marker(&out.stderr));
        assert!(
            out.status.success(),
            "fetch failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(ok(&work, &["rev-parse", "FETCH_HEAD"], b""), id);
        assert_eq!(ok(&work, &["rev-parse", "FETCH_HEAD^{tree}"], b""), tree);
        assert_eq!(ok(&work, &["show", "FETCH_HEAD:file"], b""), "source.git");
        let state = shell.state().unwrap();
        let records = &state.records[before..];
        assert_eq!(records.len(), 6);
        assert!(!contains_marker(&serde_json::to_vec(records).unwrap()));
        let c = &shell.context;
        let schema = &c.core_environment.scopes["core"].contracts["record.v1"]["spec"];
        for group in records.chunks_exact(3) {
            for (r, event) in
                group
                    .iter()
                    .zip(["access-decision", "invocation-dispatched", "request-ended"])
            {
                assert_eq!(r["type"], event);
                assert_eq!(r["data"]["invocation"], group[0]["data"]["invocation"]);
                assert!(
                    c.core_environment
                        .valid("core", schema, r, &c.core_package)
                        .unwrap()
                );
            }
            assert_eq!(group[0]["data"]["permitted"], true);
            assert_eq!(group[2]["data"]["outcome"], "succeeded");
        }
        for args in [
            vec!["fetch", &url.replace("source.git", "other.git"), "HEAD"],
            vec!["push", &url, &format!("{id}:refs/heads/test")],
        ] {
            let previous = shell.state().unwrap().records.len();
            let out = runtime.block_on(git_client(&shell, &work, &args));
            assert!(!out.status.success());
            assert!(!contains_marker(&out.stderr));
            let err = String::from_utf8_lossy(&out.stderr);
            let records = shell.state().unwrap();
            assert_eq!(records.records.len(), previous + 2);
            let data = &records.records.last().unwrap()["data"];
            assert_eq!(records.records[previous]["type"], "access-decision");
            assert_eq!(records.records[previous + 1]["type"], "request-ended");
            assert_eq!(
                records.records[previous]["data"]["invocation"],
                data["invocation"]
            );
            let rule = if listed && args[0] == "push" {
                "PROTO-013"
            } else {
                "ACC-001"
            };
            let cause = if rule == "PROTO-013" {
                "The gateway cannot verify every ref update under refs/heads/. Push is disabled."
            } else {
                DENIED_CAUSE
            };
            for r in &records.records[previous..] {
                assert_eq!(r["data"]["ruleId"], rule);
                assert_eq!(r["data"]["cause"], cause);
                assert_eq!(r["data"]["refusalTier"], 1);
            }
            assert_eq!(data["gitOperation"], args[0]);
            assert!(
                err.contains(&format!("remote: refused ({rule})"))
                    && err.contains(cause)
                    && err.contains("checkout"),
                "{err}"
            );
        }
        // A successful discovery cannot authorize a POST to the other repository.
        let previous = shell.state().unwrap().records.len();
        let changed = Request::post("/team/other.git/git-upload-pack")
            .header("host", "git.conduit.internal")
            .header("content-type", "application/x-git-upload-pack-request")
            .body(Bytes::from_static(b"0000"))
            .unwrap();
        let denied = runtime.block_on(send(&direct, changed));
        assert_eq!(denied.status(), 403);
        assert!(String::from_utf8_lossy(denied.body()).contains(DENIED_CAUSE));
        let state = shell.state().unwrap();
        let records = &state.records[previous..];
        assert_request(records, &["access-decision", "request-ended"]);
        assert!(records.iter().all(|r| r["data"]["ruleId"] == "ACC-001"));
        // Git stops at denied discovery. Exercise receive-pack POST independently.
        let post = Request::post("/team/source.git/git-receive-pack")
            .header("host", "git.conduit.internal")
            .header("content-type", "application/x-git-receive-pack-request")
            .body(Bytes::from_static(b"0000"))
            .unwrap();
        let refusal = runtime.block_on(send(&direct, post));
        let rule = if listed { "PROTO-013" } else { "ACC-001" };
        assert_eq!(refusal.status(), 403);
        assert!(String::from_utf8_lossy(refusal.body()).contains(rule));
        assert_eq!(
            shell.state().unwrap().records.last().unwrap()["data"]["ruleId"],
            rule
        );
        assert_eq!(seen.load(SeqCst), 2);
        assert_eq!(calls.load(SeqCst), if auth { 2 } else { 0 });
    }
}

fn discovery() -> Request<Bytes> {
    Request::get(format!("/team/source.git{}", super::git::GET))
        .header("host", "git.conduit.internal")
        .body(Bytes::new())
        .unwrap()
}

#[test]
fn close_and_deadlines() {
    for mode in ["close", "wall", "elapsed", "stale"] {
        let (dir, shell) = credentialed();
        let runner = crate::runner::Runner::for_test(&shell, dir.path().join("unused")).unwrap();
        let runtime = runtime();
        let count = Arc::new(AtomicUsize::new(0));
        let received = count.clone();
        let addr = runtime.block_on(listen(move |_| {
            received.fetch_add(1, SeqCst);
            std::future::ready(Response::new(Bytes::new()))
        }));
        let calls = Arc::new(AtomicUsize::new(0));
        let tx = deliver(
            &runner,
            &shell,
            Peer(addr, None, false),
            Some(Box::new(Marker(calls.clone(), false))),
        );
        let (rule, cause) = match mode {
            "close" => {
                command(&shell, "access.close.v1", json!({"conduit":"checkout"}));
                ("ACC-001", DENIED_CAUSE)
            }
            "stale" => {
                runner.inner.controlled.lock().unwrap().take();
                ("IFC-022", "The request does not identify a live Instance.")
            }
            _ => {
                assert!(!runner.test_renewal(
                    if mode == "wall" { 86400 } else { 0 },
                    if mode == "elapsed" { 86400 } else { 0 },
                    false
                ));
                assert!(
                    shell
                        .state()
                        .unwrap()
                        .objects
                        .iter()
                        .any(|o| o["name"] == "checkout" && o["open"] == true)
                );
                ("ACC-001", EXPIRED_CAUSE)
            }
        };
        let reply = runtime.block_on(send(&tx, discovery()));
        assert_eq!(reply.status(), 403);
        assert!(String::from_utf8_lossy(reply.body()).contains(cause));
        let state = shell.state().unwrap();
        assert!(state.records.iter().any(|r| r["type"] == "request-ended"
            && r["data"]["ruleId"] == rule
            && r["data"]["cause"] == cause));
        assert_eq!(calls.load(SeqCst), 0);
        assert_eq!(count.load(SeqCst), 0);
    }
}

#[test]
fn withdrawal_fences_first_write_and_cuts_the_stream() {
    use std::sync::mpsc::channel;
    use std::time::Duration;
    let (dir, shell) = credentialed();
    let runtime = runtime();
    let wait = Duration::from_secs(20);
    let (_, grant) = start_and_grant(&shell.state().unwrap());
    for stop in ["decision", "record", "dispatch", "application", "write"] {
        let runner = crate::runner::Runner::for_test(&shell, dir.path().join("unused")).unwrap();
        // Observe the complete bytes through EOF. A high-level HTTP service
        // may discard the request if the close arrives in the same poll.
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let (peer, barrier) = Peer::gated(addr, stop);
        let tx = deliver(
            &runner,
            &shell,
            peer,
            Some(Box::new(Marker(calls.clone(), false))),
        );
        let pending = runtime.spawn(async move { send(&tx, discovery()).await });
        barrier.wait();
        let sent = matches!(stop, "application" | "write");
        std::thread::scope(|scope| {
            if sent {
                let (started, rx) = channel();
                let git = &shell.git;
                let grant = &grant;
                let writer = scope.spawn(move || {
                    started.send(()).unwrap();
                    git.withdraw(grant)
                });
                rx.recv_timeout(wait).unwrap();
                assert!(shell.writer.try_lock().is_err());
                assert!(!writer.is_finished());
            } else {
                shell.git.withdraw(&grant);
            }
            barrier.resume();
        });
        let reply = runtime.block_on(pending).unwrap();
        assert_eq!(reply.status(), 403);
        assert_eq!(calls.load(SeqCst), usize::from(sent));
        if sent || stop == "dispatch" {
            use std::io::Read;
            let (socket, _) = listener.accept().unwrap();
            socket.set_nonblocking(false).unwrap();
            socket.set_read_timeout(Some(wait)).unwrap();
            let mut bytes = Vec::new();
            socket.take(8192).read_to_end(&mut bytes).unwrap();
            if sent {
                assert!(bytes.starts_with(
                    b"GET /team/source.git/info/refs?service=git-upload-pack HTTP/1.1"
                ));
                assert!(contains_marker(&bytes));
                assert_eq!(bytes.windows(4).filter(|w| *w == b"\r\n\r\n").count(), 1);
                assert!(bytes.ends_with(b"\r\n\r\n"));
            } else {
                assert!(bytes.is_empty());
            }
        }
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
        let state = shell.state().unwrap();
        let end = state.records.last().unwrap();
        assert_eq!(end["data"]["ruleId"], "ACC-001");
        assert_eq!(
            end["data"][if sent { "outcome" } else { "reason" }],
            if sent { "unknown" } else { "refused" }
        );
    }
}

// A deliberately unverifiable certificate. No private material or working signer.
#[derive(Debug)]
struct InvalidSignature;
impl rcgen::PublicKeyData for InvalidSignature {
    fn der_bytes(&self) -> &[u8] {
        &[0; 32]
    }
    fn algorithm(&self) -> &'static rcgen::SignatureAlgorithm {
        &rcgen::PKCS_ED25519
    }
}
impl rcgen::SigningKey for InvalidSignature {
    fn sign(&self, _: &[u8]) -> Result<Vec<u8>, rcgen::Error> {
        Ok(vec![0; 64])
    }
}
impl rustls::sign::SigningKey for InvalidSignature {
    fn choose_scheme(
        &self,
        _: &[rustls::SignatureScheme],
    ) -> Option<Box<dyn rustls::sign::Signer>> {
        Some(Box::new(InvalidSignature))
    }
    fn algorithm(&self) -> rustls::SignatureAlgorithm {
        rustls::SignatureAlgorithm::ED25519
    }
}
impl rustls::sign::Signer for InvalidSignature {
    fn sign(&self, _: &[u8]) -> Result<Vec<u8>, rustls::Error> {
        Ok(vec![0; 64])
    }
    fn scheme(&self) -> rustls::SignatureScheme {
        rustls::SignatureScheme::ED25519
    }
}

#[test]
fn bad_certificate_precedes_application() {
    let (dir, shell) = credentialed();
    let runner = crate::runner::Runner::for_test(&shell, dir.path().join("unused")).unwrap();
    let runtime = runtime();
    let certificate = rcgen::CertificateParams::new(vec!["other.example.org".into()])
        .unwrap()
        .self_signed(&InvalidSignature)
        .unwrap();
    let invalid = rustls::sign::CertifiedKey::new(
        vec![certificate.der().clone()],
        Arc::new(InvalidSignature),
    );
    let server = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_no_client_auth()
    .with_cert_resolver(Arc::new(rustls::sign::SingleCertAndKey::from(invalid)));
    let listener = runtime
        .block_on(tokio::net::TcpListener::bind(("127.0.0.1", 0)))
        .unwrap();
    let peer = Peer(listener.local_addr().unwrap(), None, true);
    let task = runtime.spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let tls = tokio_rustls::TlsAcceptor::from(Arc::new(server));
        assert!(tls.accept(socket).await.is_err());
    });
    let calls = Arc::new(AtomicUsize::new(0));
    let tx = deliver(
        &runner,
        &shell,
        peer,
        Some(Box::new(Marker(calls.clone(), false))),
    );
    let response = runtime.block_on(send(&tx, discovery()));
    assert_eq!(response.status(), 502);
    runtime.block_on(task).unwrap();
    assert_eq!(calls.load(SeqCst), 0);
    assert_eq!(
        shell.state().unwrap().records.last().unwrap()["data"]["reason"],
        "unavailable"
    );
}

#[test]
fn local_failure_redirect_challenge_and_wrong_media_do_not_retry() {
    let (dir, shell) = credentialed();
    let runtime = runtime();
    for status in [0, 302, 401, 200] {
        let runner = crate::runner::Runner::for_test(&shell, dir.path().join("unused")).unwrap();
        let count = Arc::new(AtomicUsize::new(0));
        let seen = count.clone();
        let peer = runtime.block_on(listen(move |req| {
            assert!(
                req.headers()
                    .get("authorization")
                    .is_some_and(|v| v.as_bytes() == MARKER)
            );
            seen.fetch_add(1, SeqCst);
            std::future::ready(
                Response::builder()
                    .status(status)
                    .header("location", "/other.git")
                    .header("www-authenticate", "Basic")
                    .header("content-type", "text/plain")
                    .body(Bytes::from_static(MARKER))
                    .unwrap(),
            )
        }));
        let calls = Arc::new(AtomicUsize::new(0));
        let tx = deliver(
            &runner,
            &shell,
            Peer(peer, None, false),
            Some(Box::new(Marker(calls.clone(), status == 0))),
        );
        let result = runtime.block_on(send(&tx, discovery()));
        assert_eq!(calls.load(SeqCst), 1);
        assert_eq!(result.status(), if status == 0 { 503 } else { 502 });
        assert_eq!(count.load(SeqCst), usize::from(status != 0));
        assert!(!contains_marker(result.body()));
        assert!(!result.headers().contains_key("location"));
        let state = shell.state().unwrap();
        assert!(!contains_marker(
            &serde_json::to_vec(&state.records).unwrap()
        ));
        assert_ne!(
            state.records.last().unwrap()["data"]["outcome"],
            "succeeded"
        );
    }
}

#[test]
fn one_closed_grant_does_not_redirect_to_another() {
    let (dir, shell, reply) = register_project(json!({"repository":REPO}), json!(["fetch"]), true);
    assert_eq!(reply["accepted"], true, "{}", reply["diagnostics"]);
    for name in ["checkout", "alternate", "duplicate"] {
        command(&shell, "access.open.v1", json!({"conduit":name}))
    }
    let runner = crate::runner::Runner::for_test(&shell, dir.path().join("unused")).unwrap();
    let runtime = runtime();
    let requests = Arc::new(AtomicUsize::new(0));
    let seen = requests.clone();
    let peer = Peer(
        runtime.block_on(listen(move |_| {
            seen.fetch_add(1, SeqCst);
            std::future::ready(
                Response::builder()
                    .header(
                        "content-type",
                        "application/x-git-upload-pack-advertisement",
                    )
                    .body(Bytes::from_static(b"0000"))
                    .unwrap(),
            )
        })),
        None,
        false,
    );
    let first = deliver(&runner, &shell, peer.clone(), None);
    let state = shell.state().unwrap();
    let instance = runner.inner.controlled.lock().unwrap().clone().unwrap();
    let duplicate = state
        .objects
        .iter()
        .find(|o| o["name"] == "duplicate")
        .unwrap()["id"]
        .as_str()
        .unwrap();
    let conflict = super::RouteBinding::resolve(&state, &instance, 1, 1, duplicate).unwrap();
    let refusal = deliver_binding(&runner, peer.clone(), None, &conflict).unwrap_err();
    assert_eq!(refusal, Error::AmbiguousPath);
    assert_eq!(
        refusal.diagnostic(),
        (
            "conflict",
            "PROTO-002",
            "This Instance already has a live git route for the repository path.",
        )
    );
    let alt = state
        .objects
        .iter()
        .find(|o| o["name"] == "alternate")
        .unwrap()["id"]
        .as_str()
        .unwrap();
    let b = super::RouteBinding::resolve(&state, &instance, 1, 1, alt).unwrap();
    for field in ["epoch", "generation", "target", "grant"] {
        let mut wrong = b.clone();
        match field {
            "epoch" => wrong.epoch += 1,
            "generation" => wrong.generation += 1,
            "target" => wrong.target_revision.push('0'),
            _ => wrong.revision.push('0'),
        }
        assert!(deliver_binding(&runner, peer.clone(), None, &wrong).is_err());
    }
    let other = deliver_binding(&runner, peer.clone(), None, &b).unwrap();
    let (_, original) = start_and_grant(&state);
    assert_eq!(runtime.block_on(send(&first, discovery())).status(), 200);
    command(&shell, "access.close.v1", json!({"conduit":"checkout"}));
    assert_eq!(runtime.block_on(send(&first, discovery())).status(), 403);
    let mut request = discovery();
    *request.uri_mut() = format!("/team/other.git{}", super::git::GET)
        .parse()
        .unwrap();
    assert_eq!(runtime.block_on(send(&other, request)).status(), 200);
    assert_eq!(requests.load(SeqCst), 2);

    let closed = shell.state().unwrap();
    let stone = closed
        .tombstones
        .values()
        .find(|s| s["object"]["id"] == original)
        .unwrap();
    command(&shell, "access.lift.v1", json!({"id":stone["id"]}));
    let facts = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../conformance/language/contracts/protocol-facts");
    let docs: Vec<Value> =
        serde_json::from_slice(&std::fs::read(facts.join("source-documents.json")).unwrap())
            .unwrap();
    let reply = submit_project(
        &shell,
        boundary::value(&facts.join("source-manifest.json")).unwrap(),
        vec![docs[4].clone()],
        json!([]),
    );
    assert_eq!(reply["accepted"], true, "{}", reply["diagnostics"]);
    command(&shell, "access.open.v1", json!({"conduit":"checkout"}));
    let state = shell.state().unwrap();
    let (_, new_id) = start_and_grant(&state);
    assert_ne!(original, new_id);
    let fresh = super::RouteBinding::resolve(&state, &instance, 1, 1, &new_id).unwrap();
    let reopened = deliver_binding(&runner, peer, None, &fresh).unwrap();
    assert_eq!(runtime.block_on(send(&first, discovery())).status(), 403);
    let denied = shell.state().unwrap();
    let end = &denied.records.last().unwrap()["data"];
    assert_eq!(end["conduit"], original);
    assert_eq!(end["ruleId"], "ACC-001");
    assert_eq!(runtime.block_on(send(&reopened, discovery())).status(), 200);
    assert_eq!(
        shell.state().unwrap().records.last().unwrap()["data"]["conduit"],
        new_id
    );
    assert_eq!(requests.load(SeqCst), 3);
}

#[test]
fn renewal_never_revives_an_expired_delivery() {
    let (dir, shell) = credentialed();
    let runner = crate::runner::Runner::for_test(&shell, dir.path().join("unused")).unwrap();
    let runtime = runtime();
    let calls = Arc::new(AtomicUsize::new(0));
    let requests = Arc::new(AtomicUsize::new(0));
    let seen = requests.clone();
    let peer = Peer(
        runtime.block_on(listen(move |req| {
            assert!(
                req.headers()
                    .get("authorization")
                    .is_some_and(|v| v.as_bytes() == MARKER)
            );
            seen.fetch_add(1, SeqCst);
            std::future::ready(
                Response::builder()
                    .header(
                        "content-type",
                        "application/x-git-upload-pack-advertisement",
                    )
                    .body(Bytes::from_static(b"0000"))
                    .unwrap(),
            )
        })),
        None,
        false,
    );
    let receiver = || Some(Box::new(Marker(calls.clone(), false)) as Box<dyn Credentialer>);
    let old = deliver(&runner, &shell, peer.clone(), receiver());
    assert!(runner.test_renewal(86400, 86400, true));
    assert_eq!(runtime.block_on(send(&old, discovery())).status(), 200);
    assert!(!runner.test_renewal(86400, 86400, false));
    let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !runner.test_renewal(86401, 86401, true) {
        assert!(
            std::time::Instant::now() < until,
            "waiting for lease cleanup"
        );
        std::thread::yield_now();
    }
    assert_eq!(runtime.block_on(send(&old, discovery())).status(), 403);
    let state = shell.state().unwrap();
    let (instance, grant) = start_and_grant(&state);
    let b = super::RouteBinding::resolve(&state, &instance, 2, 1, &grant).unwrap();
    *runner.inner.controlled.lock().unwrap() = Some(instance);
    let fresh = deliver_binding(&runner, peer, receiver(), &b).unwrap();
    assert_eq!(runtime.block_on(send(&fresh, discovery())).status(), 200);
    assert_eq!(runtime.block_on(send(&old, discovery())).status(), 403);
    assert_eq!(calls.load(SeqCst), 2);
    assert_eq!(requests.load(SeqCst), 2);
}

#[test]
fn recovery_ends_a_request_before_it_can_send() {
    recover_at_gate("record");
}

#[test]
fn recovery_after_dispatch_keeps_one_unknown_end() {
    recover_at_gate("dispatch");
}

fn recover_at_gate(stop: &'static str) {
    use futures_util::StreamExt;
    let runtime = runtime();
    for withdraw in [true, false] {
        let (dir, shell) = opened(json!(["fetch"]));
        let runner = crate::runner::Runner::for_test(&shell, dir.path().join("unused")).unwrap();
        let requests = Arc::new(AtomicUsize::new(0));
        let count = requests.clone();
        let addr = runtime.block_on(listen(move |_| {
            count.fetch_add(1, SeqCst);
            std::future::ready(
                Response::builder()
                    .header(
                        "content-type",
                        "application/x-git-upload-pack-advertisement",
                    )
                    .body(Bytes::from_static(b"0000"))
                    .unwrap(),
            )
        }));
        let (peer, barrier) = Peer::gated(addr, stop);
        let tx = deliver(&runner, &shell, peer, None);
        let pending = runtime.spawn(async move { streaming(&tx, discovery()).await });
        barrier.wait();
        let state = shell.state().unwrap();
        let last = state.records.last().unwrap();
        let dispatched = stop == "dispatch";
        assert_eq!(
            last["type"],
            if dispatched {
                "invocation-dispatched"
            } else {
                "access-decision"
            }
        );
        let id = last["data"]["invocation"].as_str().unwrap();
        if withdraw {
            shell.git.withdraw_all(false);
        }
        barrier.signal.send(Signal::Recovering).unwrap();
        shell
            .submit(json!({"kind":"recover"}), &MissingExecutor)
            .unwrap();
        barrier.resume();
        let reply = runtime.block_on(pending).unwrap();
        let sent = dispatched && !withdraw;
        assert_eq!(reply.status(), if sent { 200 } else { 503 });
        let frames = runtime.block_on(reply.into_body().into_data_stream().collect::<Vec<_>>());
        if sent {
            assert_eq!(frames[0].as_ref().unwrap().as_ref(), b"0000");
            assert!(frames.last().is_some_and(Result::is_err));
        } else {
            assert!(frames.iter().all(Result::is_ok));
        }
        assert_eq!(requests.load(SeqCst), usize::from(sent));
        let state = shell.state().unwrap();
        if dispatched {
            assert_recovered_dispatch(&state, id);
        } else {
            let records = git_records(&state, id);
            assert_eq!(records.len(), 2);
            assert_eq!(records[1]["type"], "request-ended");
            assert_eq!(records[1]["data"]["reason"], "unavailable");
            assert_eq!(records[1]["data"]["ruleId"], "REC-007");
        }
    }
}

fn assert_recovered_dispatch(state: &conduit_controller::State, id: &str) {
    let records = git_records(state, id);
    assert_eq!(records.len(), 3);
    assert_eq!(records[0]["type"], "access-decision");
    assert_eq!(records[1]["type"], "invocation-dispatched");
    assert_eq!(records[2]["type"], "request-ended");
    assert_eq!(records[2]["data"]["ruleId"], "IMP-007");
    assert_eq!(records[2]["data"]["outcome"], "unknown");
}

#[test]
fn recovery_mid_stream_interrupts_the_body_and_keeps_one_unknown_end() {
    use futures_util::{StreamExt, stream};
    let (dir, shell) = opened(json!(["fetch"]));
    let runner = crate::runner::Runner::for_test(&shell, dir.path().join("unused")).unwrap();
    let runtime = runtime();
    let requests = Arc::new(AtomicUsize::new(0));
    let count = requests.clone();
    let release = Arc::new(tokio::sync::Notify::new());
    let gate = release.clone();
    let addr = runtime.block_on(listen(move |_| {
        count.fetch_add(1, SeqCst);
        let gate = gate.clone();
        let frames = stream::once(async { Ok::<_, std::io::Error>(Bytes::from_static(b"0000")) })
            .chain(stream::once(async move {
                gate.notified().await;
                Ok(Bytes::from_static(b"0001"))
            }));
        std::future::ready(
            Response::builder()
                .header(
                    "content-type",
                    "application/x-git-upload-pack-advertisement",
                )
                .body(Body::from_stream(frames))
                .unwrap(),
        )
    }));
    let tx = deliver(&runner, &shell, Peer(addr, None, false), None);
    let reply = runtime.block_on(streaming(&tx, discovery()));
    assert_eq!(reply.status(), 200);
    let mut body = reply.into_body().into_data_stream();
    assert_eq!(runtime.block_on(body.next()).unwrap().unwrap(), b"0000"[..]);
    let state = shell.state().unwrap();
    let last = state.records.last().unwrap();
    assert_eq!(last["type"], "invocation-dispatched");
    let id = last["data"]["invocation"].as_str().unwrap();
    shell
        .submit(json!({"kind":"recover"}), &MissingExecutor)
        .unwrap();
    release.notify_one();
    let rest = runtime.block_on(body.collect::<Vec<_>>());
    assert_eq!(rest[0].as_ref().unwrap().as_ref(), b"0001");
    assert!(rest.last().is_some_and(Result::is_err));
    assert_eq!(requests.load(SeqCst), 1);
    assert_recovered_dispatch(&shell.state().unwrap(), id);
}

#[test]
fn interrupted_git_requests_settle_once() {
    let (dir, shell) = opened(json!(["fetch"]));
    let state = shell.state().unwrap();
    let (instance, grant) = start_and_grant(&state);
    let b = super::RouteBinding::resolve(&state, &instance, 1, 1, &grant).unwrap();
    let mut requests = vec![];
    for dispatched in [false, true] {
        let audit = super::Audit::new(&shell, &b, "fetch");
        audit.decision(Ok(())).unwrap();
        if dispatched {
            audit.keep(super::Event::Dispatch).unwrap();
        }
        requests.push((audit.data.invocation, dispatched));
    }
    drop(shell);
    for _ in 0..2 {
        let shell = Shell::open(
            &dir.path().join("store"),
            boundary::context(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")).unwrap(),
            Config::default(),
        )
        .unwrap();
        shell
            .submit(json!({"kind":"recover"}), &MissingExecutor)
            .unwrap();
        let state = shell.state().unwrap();
        for (id, dispatched) in &requests {
            let records = git_records(&state, id);
            assert_eq!(records.len(), if *dispatched { 3 } else { 2 });
            assert_eq!(records[0]["type"], "access-decision");
            let end = records.last().unwrap();
            assert_eq!(end["type"], "request-ended");
            let data = &end["data"];
            if *dispatched {
                assert_eq!(records[1]["type"], "invocation-dispatched");
                assert_eq!(data["outcome"], "unknown");
                assert_eq!(data["ruleId"], "IMP-007");
            } else {
                assert_eq!(data["reason"], "unavailable");
                assert_eq!(data["ruleId"], "REC-007");
            }
        }
    }
}

#[test]
fn missing_delivery_and_failed_decision_do_not_send_and_lost_reply_is_unknown() {
    use tokio::io::AsyncReadExt;
    let (dir, shell) = credentialed();
    let runtime = runtime();
    let listener = runtime
        .block_on(tokio::net::TcpListener::bind(("127.0.0.1", 0)))
        .unwrap();
    let peer = Peer(listener.local_addr().unwrap(), None, false);
    let calls = Arc::new(AtomicUsize::new(0));
    {
        let runner = crate::runner::Runner::for_test(&shell, dir.path().join("unused")).unwrap();
        let tx = deliver(&runner, &shell, peer.clone(), None);
        let result = runtime.block_on(send(&tx, discovery()));
        assert_eq!(result.status(), 503);
        assert!(String::from_utf8_lossy(result.body()).contains("SEC-010"));
    }
    let runner = crate::runner::Runner::for_test(&shell, dir.path().join("unused")).unwrap();
    let tx = deliver(
        &runner,
        &shell,
        peer,
        Some(Box::new(Marker(calls.clone(), false))),
    );
    shell
        .writer
        .lock()
        .unwrap()
        .store
        .faults
        .borrow_mut()
        .push_back(crate::store::WriteFault::Write);
    let result = runtime.block_on(send(&tx, discovery()));
    assert_eq!(result.status(), 503);
    assert!(String::from_utf8_lossy(result.body()).contains("REC-007"));
    assert_eq!(calls.load(SeqCst), 0);
    let task = runtime.spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut data = Vec::new();
        while !data.ends_with(b"\r\n\r\n") {
            assert!(data.len() < 8192);
            data.push(socket.read_u8().await.unwrap());
        }
        assert!(contains_marker(&data));
    });
    let result = runtime.block_on(send(&tx, discovery()));
    assert_eq!(result.status(), 502);
    runtime.block_on(task).unwrap();
    assert_eq!(calls.load(SeqCst), 1);
    assert_eq!(
        shell.state().unwrap().records.last().unwrap()["data"]["outcome"],
        "unknown"
    );
}

#[test]
fn landed_refusal_keeps_one_end() {
    use crate::store::WriteFault;
    let (_dir, shell) = opened(json!(["fetch"]));
    let before = shell.state().unwrap();
    let (instance, grant) = start_and_grant(&before);
    let binding = super::RouteBinding::resolve(&before, &instance, 1, 1, &grant).unwrap();
    for (fault, landed) in [
        (WriteFault::DirectorySync, true),
        (WriteFault::Write, false),
    ] {
        let audit = super::Audit::new(&shell, &binding, "push");
        shell
            .writer
            .lock()
            .unwrap()
            .store
            .faults
            .borrow_mut()
            .push_back(fault);
        assert_eq!(audit.decision(Err(Error::Denied)), Err(Error::Record));
        let state = shell.state().unwrap();
        let records = git_records(&state, &audit.data.invocation);
        assert_eq!(records.len(), 2);
        let decision = records[0];
        assert_eq!(decision["type"], "access-decision");
        assert_eq!(decision["data"]["permitted"], false);
        assert_eq!(
            decision["data"]["ruleId"],
            if landed { "ACC-001" } else { "REC-007" }
        );
        let endings: Vec<_> = records
            .iter()
            .filter(|r| r["type"] == "request-ended")
            .map(|r| {
                (
                    r["data"]["reason"].as_str().unwrap(),
                    r["data"]["ruleId"].as_str().unwrap(),
                )
            })
            .collect();
        assert_eq!(endings, vec![("unavailable", "REC-007")]);
        assert!(records[1]["data"].get("refusalTier").is_none());
        assert!(records[1]["data"].get("restriction").is_none());
    }
}

#[test]
fn git_fault_replay_is_idempotent() {
    use conduit_controller::{RecordFault, requests::git_record};
    let (_dir, shell) = opened(json!(["fetch"]));
    let state = shell.state().unwrap();
    let (instance, grant) = start_and_grant(&state);
    let binding = super::RouteBinding::resolve(&state, &instance, 1, 1, &grant).unwrap();
    let facts = super::Audit::new(&shell, &binding, "push").data;
    let id = facts.invocation.clone();
    let evidence =
        serde_json::from_value(crate::evidence("role-git", "2026-01-01T00:00:00Z", 8).unwrap())
            .unwrap();
    let mut trial = git_record(
        (*state).clone(),
        &evidence,
        &shell.context,
        super::Event::Decision(Some(Error::Denied)),
        facts,
    )
    .unwrap();
    let fault = RecordFault::git(evidence.clone(), &trial).unwrap();
    for start in [(*state).clone(), trial.state.clone()] {
        let once = fault.step(start, &shell.context).unwrap().state;
        let twice = fault.step(once.clone(), &shell.context).unwrap().state;
        assert_eq!(once.records, twice.records);
        let records = git_records(&twice, &id);
        assert_eq!(records.len(), 2);
        assert_eq!(records[0]["type"], "access-decision");
        assert_eq!(records[1]["type"], "request-ended");
        assert_eq!(records[1]["data"]["ruleId"], "REC-007");
    }
    trial.records[0] = json!({"type":"other","data":{}});
    assert!(RecordFault::git(evidence.clone(), &trial).is_err());
    trial.records.clear();
    assert!(RecordFault::git(evidence, &trial).is_err());
}

#[test]
fn unavailable_restrictions_are_named() {
    for (names, ops) in [
        (json!(["when"]), json!({"fetch":{"when":"true"}})),
        (
            json!(["rate"]),
            json!({"fetch":{"rate":{"calls":1,"per":"1h"}}}),
        ),
        (
            json!(["when", "rate"]),
            json!({"fetch":{"when":"true","rate":{"calls":1,"per":"1h"}}}),
        ),
    ] {
        let (dir, shell) = opened(ops);
        let runner = crate::runner::Runner::for_test(&shell, dir.path().join("unused")).unwrap();
        let runtime = runtime();
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let tx = deliver(
            &runner,
            &shell,
            Peer(listener.local_addr().unwrap(), None, false),
            None,
        );
        let before = shell.state().unwrap().records.len();
        let reply = runtime.block_on(send(&tx, discovery()));
        assert_eq!(reply.status(), 503);
        assert!(String::from_utf8_lossy(reply.body()).contains("ACC-014"));
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
        let after = shell.state().unwrap();
        let records = &after.records[before..];
        assert_eq!(records.len(), 2);
        assert!(records.iter().all(|r| r["data"]["ruleId"] == "ACC-014"));
        assert_eq!(records[0]["type"], "access-decision");
        assert_eq!(records[1]["type"], "request-ended");
        assert_eq!(
            records[0]["data"]["invocation"],
            records[1]["data"]["invocation"]
        );
        for record in records {
            assert_eq!(record["data"]["restriction"], names);
            assert_eq!(record["data"]["reason"], "unavailable");
            assert_eq!(
                record["data"]["cause"],
                "The enforcer cannot evaluate the git operation's restrictions."
            );
        }
        let encoded = serde_json::to_string(records).unwrap();
        for value in ["\"true\"", "\"1h\"", "\"calls\"", "\"per\""] {
            assert!(!encoded.contains(value));
        }
    }
}

#[test]
fn first_write_after_lease_end_sends_nothing() {
    use std::time::{Duration, Instant};
    let (dir, shell, reply) = register_with_lease(
        json!({"repository":REPO}),
        json!(["fetch"]),
        false,
        Some("12s"),
    );
    assert_eq!(reply["accepted"], true);
    command(&shell, "access.open.v1", json!({"conduit":"checkout"}));
    let lease = crate::machine::Computer::stored(&shell.state().unwrap(), &shell.context)
        .unwrap()
        .lease;
    assert_eq!(lease, Duration::from_secs(12));
    let runner = crate::runner::Runner::for_test(&shell, dir.path().join("unused")).unwrap();
    let clock = Arc::new(std::sync::OnceLock::new());
    runner.start_lease_clock_at(clock.clone());
    let runtime = runtime();
    let received = Arc::new(AtomicUsize::new(0));
    let count = received.clone();
    let addr = runtime.block_on(listen(move |_| {
        count.fetch_add(1, SeqCst);
        std::future::ready(
            Response::builder()
                .header(
                    "content-type",
                    "application/x-git-upload-pack-advertisement",
                )
                .body(Bytes::from_static(b"0000"))
                .unwrap(),
        )
    }));
    let (peer, barrier) = Peer::gated(addr, "application");
    let tx = deliver(&runner, &shell, peer, None);
    let before = shell.state().unwrap().records.len();
    let task = runtime.spawn(async move { send(&tx, discovery()).await });
    barrier.wait();
    let start = Instant::now();
    clock.set(start).unwrap();
    std::thread::sleep(lease + Duration::from_millis(200));
    assert!(start.elapsed() > lease);
    assert!(shell.writer.try_lock().is_err());
    barrier.resume();
    let response = runtime.block_on(task).unwrap();
    assert_eq!(
        received.load(SeqCst),
        0,
        "post-check pause exceeded the full lease before first write, status {}",
        response.status()
    );
    assert_eq!(response.status(), 403);
    assert!(String::from_utf8_lossy(response.body()).contains(EXPIRED_CAUSE));
    let state = shell.state().unwrap();
    let records = &state.records[before..];
    assert_eq!(records.len(), 3);
    assert_eq!(records[0]["type"], "access-decision");
    assert_eq!(records[1]["type"], "invocation-dispatched");
    assert_eq!(records[2]["type"], "request-ended");
    let end = &records[2]["data"];
    assert!(
        records
            .iter()
            .all(|r| r["data"]["invocation"] == end["invocation"])
    );
    assert_eq!(end["ruleId"], "ACC-001");
    assert_eq!(end["reason"], "refused");
    assert_eq!(end["cause"], EXPIRED_CAUSE);
    assert!(end.get("outcome").is_none());
}

const DENIED_CAUSE: &str = "No open Conduit lists this operation for the requested repository.";
const EXPIRED_CAUSE: &str = "The machine role's lease expired, which ended this Instance's git route (MCH-033). Start the Instance again.";

fn git_records<'a>(state: &'a conduit_controller::State, id: &str) -> Vec<&'a Value> {
    state
        .records
        .iter()
        .filter(|r| r["data"]["invocation"] == id)
        .collect()
}

fn assert_request(records: &[Value], events: &[&str]) {
    assert_eq!(records.len(), events.len());
    let id = records[0]["data"]["invocation"].as_str().unwrap();
    for (record, event) in records.iter().zip(events) {
        assert_eq!(record["type"], *event);
        assert_eq!(record["data"]["invocation"], id);
    }
}

#[test]
fn ingress_rejects_invalid_and_ungranted_requests_before_connecting() {
    const HOST: &str = "git.conduit.internal";
    const GET: &str = "/team/source.git/info/refs?service=git-upload-pack";
    const POST: &str = "/team/source.git/git-upload-pack";
    const UPLOAD: &str = "application/x-git-upload-pack-request";
    const INVALID: &str = "Use the smart HTTP method and media type for this request.";
    const UNREADABLE: &str = "The git request target is unreadable or ambiguous.";
    let runtime = runtime();
    for empty in [false, true] {
        let (dir, shell) = credentialed_with(if empty { json!([]) } else { json!(["fetch"]) });
        let runner = crate::runner::Runner::for_test(&shell, dir.path().join("unused")).unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let tx = deliver(
            &runner,
            &shell,
            Peer(listener.local_addr().unwrap(), None, false),
            Some(Box::new(Marker(calls.clone(), false))),
        );
        let deny = |req, status: u16, rule: &str, cause: &str| {
            let before = shell.state().unwrap().records.len();
            let reply = runtime.block_on(send(&tx, req));
            assert_eq!(reply.status(), status);
            let message = String::from_utf8_lossy(reply.body());
            assert!(message.contains(rule) && message.contains(cause));
            let state = shell.state().unwrap();
            let records = &state.records[before..];
            if matches!(
                cause,
                UNREADABLE | "Current access could not be established."
            ) {
                assert_request(records, &["request-ended"]);
            } else {
                assert_request(records, &["access-decision", "request-ended"]);
                assert_eq!(records[0]["data"]["permitted"], false);
            }
            for r in records {
                assert_eq!(r["data"]["ruleId"], rule);
                assert_eq!(r["data"]["cause"], cause);
                assert!(r["data"].get("outcome").is_none());
            }
            assert_eq!(calls.load(SeqCst), 0);
            assert_eq!(
                listener.accept().unwrap_err().kind(),
                std::io::ErrorKind::WouldBlock
            );
        };
        let request = |method: &str, path: &str, host: &str, media: &str| {
            Request::builder()
                .method(method)
                .uri(path)
                .header("host", host)
                .header("content-type", media)
                .body(Bytes::new())
                .unwrap()
        };
        let bad_method = || request("POST", GET, HOST, "");
        if empty {
            deny(bad_method(), 403, "ACC-001", DENIED_CAUSE);
            shell.outcome_unknown.cancel();
            shell
                .writer
                .lock()
                .unwrap()
                .store
                .faults
                .borrow_mut()
                .push_back(crate::store::WriteFault::Write);
            deny(
                bad_method(),
                503,
                "ACC-037",
                "Current access could not be established.",
            );
            continue;
        }
        for req in [
            request("POST", "/team/other.git/git-upload-pack", HOST, UPLOAD),
            request("GET", GET, "other.example.org", ""),
            request("GET", GET, "git.conduit.internal:80", ""),
            request(
                "GET",
                "/team/source.git/info/refs?service=unknown",
                HOST,
                "",
            ),
            request("GET", "/team/source.git/HEAD", HOST, ""),
            request(
                "GET",
                "http://other.example.org/team/source.git/info/refs?service=git-upload-pack",
                HOST,
                "",
            ),
        ] {
            deny(req, 403, "ACC-001", DENIED_CAUSE);
        }
        for path in [
            "/team/source.git/info/refs?service=git-upload-pack&service=git-upload-pack",
            "/team/source.git/info/refs?service=git-upload-pack&more=1",
            "/team/../source.git/git-upload-pack",
            "/team%2fsource.git/git-upload-pack",
        ] {
            deny(request("GET", path, HOST, ""), 400, "OPS-023", UNREADABLE);
        }
        for (mut req, encodings) in [
            (discovery(), vec!["gzip"]),
            (request("POST", POST, HOST, UPLOAD), vec!["deflate"]),
            (request("POST", POST, HOST, UPLOAD), vec!["gzip", "gzip"]),
            (request("POST", POST, HOST, UPLOAD), vec!["gzip, gzip"]),
        ] {
            for value in encodings {
                req.headers_mut()
                    .append("content-encoding", value.parse().unwrap());
            }
            deny(
                req,
                400,
                "OPS-023",
                "Only an upload-pack POST may use Content-Encoding, with one gzip value.",
            );
        }
        let mut upgrade = discovery();
        upgrade
            .headers_mut()
            .insert("upgrade", "websocket".parse().unwrap());
        let mut large = request("POST", POST, HOST, UPLOAD);
        *large.body_mut() = Bytes::from(vec![0; super::git::LIMIT + 1]);
        for req in [
            bad_method(),
            request("CONNECT", GET, HOST, ""),
            request(
                "GET",
                "http://git.conduit.internal/team/source.git/info/refs?service=git-upload-pack",
                HOST,
                "",
            ),
            request("POST", POST, HOST, "text/plain"),
            upgrade,
            large,
        ] {
            deny(req, 400, "OPS-023", INVALID);
        }
    }
}

#[test]
fn dispatch_fault_sends_no_bytes() {
    use crate::store::WriteFault;
    use std::{io::Read, time::Duration};
    let (dir, shell) = credentialed();
    let runtime = runtime();
    for (fault, landed) in [
        (WriteFault::Write, false),
        (WriteFault::DirectorySync, true),
    ] {
        let runner = crate::runner::Runner::for_test(&shell, dir.path().join("unused")).unwrap();
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let (peer, barrier) = Peer::gated(listener.local_addr().unwrap(), "record");
        let calls = Arc::new(AtomicUsize::new(0));
        let tx = deliver(
            &runner,
            &shell,
            peer,
            Some(Box::new(Marker(calls.clone(), false))),
        );
        let before = shell.state().unwrap().records.len();
        let task = runtime.spawn(async move { send(&tx, discovery()).await });
        barrier.wait();
        shell
            .writer
            .lock()
            .unwrap()
            .store
            .faults
            .borrow_mut()
            .push_back(fault);
        barrier.resume();
        let reply = runtime.block_on(task).unwrap();
        assert_eq!(reply.status(), 503);
        assert!(String::from_utf8_lossy(reply.body()).contains("REC-007"));
        assert_eq!(calls.load(SeqCst), 0);
        let (mut socket, _) = listener.accept().unwrap();
        socket.set_nonblocking(false).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        assert_eq!(socket.read(&mut [0]).unwrap(), 0);
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
        let state = shell.state().unwrap();
        let records = &state.records[before..];
        if landed {
            assert_request(
                records,
                &["access-decision", "invocation-dispatched", "request-ended"],
            );
        } else {
            assert_request(records, &["access-decision", "request-ended"]);
        }
        let data = &records.last().unwrap()["data"];
        assert_eq!(data["reason"], "unavailable");
        assert_eq!(data["ruleId"], "REC-007");
        assert!(data.get("outcome").is_none());
    }
}

#[test]
fn large_pack_streams_before_the_peer_finishes() {
    use futures_util::{StreamExt, stream};
    use std::time::Duration;
    let (dir, shell) = opened(json!(["fetch"]));
    let root = dir.path();
    ok(root, &["init", "--bare", "--template="], b"");
    std::fs::File::create(root.join("blob"))
        .unwrap()
        .set_len(64 * 1024 * 1024)
        .unwrap();
    let id = ok(root, &["hash-object", "-w", "blob"], b"");
    let packed = git(
        root,
        &[
            "pack-objects",
            "--stdout",
            "--compression=0",
            "--no-reuse-object",
        ],
        format!("{id}\n").as_bytes(),
    );
    assert!(packed.status.success());
    let pack = Bytes::from(packed.stdout);
    assert!(pack.starts_with(b"PACK") && pack.len() > 64 * 1024 * 1024);
    let runtime = runtime();
    let runner = crate::runner::Runner::for_test(&shell, root.join("unused")).unwrap();
    let received = Arc::new(AtomicUsize::new(0));
    let count = received.clone();
    let release = Arc::new(tokio::sync::Notify::new());
    let gate = release.clone();
    let outgoing = pack.clone();
    let addr = runtime.block_on(listen(move |_| {
        count.fetch_add(1, SeqCst);
        let gate = gate.clone();
        let rest = outgoing.slice(4..);
        let body = stream::once(async { Ok::<_, std::io::Error>(Bytes::from_static(b"PACK")) })
            .chain(stream::once(async move {
                gate.notified().await;
                Ok(rest)
            }));
        std::future::ready(
            Response::builder()
                .header("content-type", "application/x-git-upload-pack-result")
                .body(Body::from_stream(body))
                .unwrap(),
        )
    }));
    let tx = deliver(&runner, &shell, Peer(addr, None, false), None);
    let before = shell.state().unwrap().records.len();
    let req = Request::post("/team/source.git/git-upload-pack")
        .header("host", "git.conduit.internal")
        .header("content-type", "application/x-git-upload-pack-request")
        .body(Bytes::from_static(b"0000"))
        .unwrap();
    runtime.block_on(async {
        let mut body = tokio::time::timeout(Duration::from_secs(60), async {
            let response = streaming(&tx, req).await;
            assert_eq!(response.status(), 200);
            let mut body = response.into_body().into_data_stream();
            assert_eq!(body.next().await.unwrap().unwrap(), b"PACK"[..]);
            body
        })
        .await
        .expect("first bytes must arrive while the peer holds the pack");
        assert_eq!(
            shell.state().unwrap().records.last().unwrap()["type"],
            "invocation-dispatched"
        );
        release.notify_one();
        let mut offset = 4;
        while let Some(data) = body.next().await {
            let data = data.unwrap();
            assert_eq!(data, pack.slice(offset..offset + data.len()));
            offset += data.len();
        }
        assert_eq!(offset, pack.len());
    });
    assert_eq!(received.load(SeqCst), 1);
    let state = shell.state().unwrap();
    let records = &state.records[before..];
    assert_request(
        records,
        &["access-decision", "invocation-dispatched", "request-ended"],
    );
    assert_eq!(records[2]["data"]["outcome"], "succeeded");
}

// Drive the real route on its own clock. Keep Tokio from advancing on idle
// while the loopback peer or the store is busy. The test advances just the
// selected deadline after receiving the first frame. Its guard uses real time.
fn route_clock(
    runtime: &tokio::runtime::Runtime,
    runner: &crate::runner::Runner,
) -> oneshot::Sender<std::time::Duration> {
    let (advance, when) = oneshot::channel();
    let (tx, deliveries) = mpsc::channel(1);
    *runner.git.lock().unwrap() = Some(tx);
    let owner = Arc::downgrade(&runner.inner);
    runtime.spawn_blocking(move || {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .start_paused(true)
            .build()
            .unwrap()
            .block_on(async {
                let (done, wait) = std::sync::mpsc::channel::<()>();
                tokio::task::spawn_blocking(move || wait.recv());
                tokio::spawn(async move {
                    if let Ok(step) = when.await {
                        tokio::time::advance(step).await;
                    }
                });
                super::serve(owner, deliveries).await;
                drop(done);
            });
    });
    advance
}

#[test]
fn interrupted_stream_has_one_unknown_end_and_no_retry() {
    use futures_util::{StreamExt, stream};
    use std::time::Duration;
    let runtime = runtime();
    for stop in ["withdraw", "lease", "size", "idle", "total"] {
        let (dir, shell) = credentialed();
        let runner = crate::runner::Runner::for_test(&shell, dir.path().join("unused")).unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let requests = Arc::new(AtomicUsize::new(0));
        let count = requests.clone();
        let addr = runtime.block_on(listen(move |_| {
            count.fetch_add(1, SeqCst);
            let frames =
                stream::once(async { Ok::<_, std::io::Error>(Bytes::from_static(b"0000")) }).chain(
                    stream::once(async move {
                        if stop != "size" {
                            std::future::pending::<()>().await;
                        }
                        Ok(Bytes::from_static(b"extra"))
                    }),
                );
            std::future::ready(
                Response::builder()
                    .header(
                        "content-type",
                        "application/x-git-upload-pack-advertisement",
                    )
                    .body(Body::from_stream(frames))
                    .unwrap(),
            )
        }));
        let mut limits = super::ReplyLimits::default();
        match stop {
            "size" => limits.max_bytes = 4,
            "idle" => limits.idle = Duration::from_secs(5),
            "total" => {
                limits.total = Duration::from_secs(20);
                // Only the total deadline may interrupt this stream before the hang guard.
                limits.idle = Duration::from_secs(90);
            }
            _ => {}
        }
        let advance = (stop == "total").then(|| route_clock(&runtime, &runner));
        let state = shell.state().unwrap();
        let (instance, grant) = start_and_grant(&state);
        let b = super::RouteBinding::resolve(&state, &instance, 1, 1, &grant).unwrap();
        *runner.inner.controlled.lock().unwrap() = Some(instance);
        let tx = deliver_with_limits(
            &runner,
            Peer(addr, None, false),
            Some(Box::new(Marker(calls.clone(), false))),
            &b,
            limits,
        )
        .unwrap();
        runtime.block_on(while_committing(&shell, async {
            let reply = streaming(&tx, discovery()).await;
            assert_eq!(reply.status(), 200);
            let mut body = reply.into_body().into_data_stream();
            assert_eq!(body.next().await.unwrap().unwrap(), b"0000"[..]);
            if let Some(advance) = advance {
                advance
                    .send(limits.total + Duration::from_millis(1))
                    .unwrap();
            }
            match stop {
                "withdraw" => shell.git.withdraw(&grant),
                "lease" => assert!(!runner.test_renewal(86400, 0, false)),
                _ => {}
            }
            assert!(body.next().await.unwrap().is_err(), "{stop}");
        }));
        assert_eq!(calls.load(SeqCst), 1);
        assert_eq!(requests.load(SeqCst), 1);
        let after = shell.state().unwrap();
        let id = after.records[state.records.len()]["data"]["invocation"]
            .as_str()
            .unwrap();
        let records = git_records(&after, id);
        assert_eq!(records.len(), 3);
        assert_eq!(records[2]["type"], "request-ended");
        assert_eq!(records[2]["data"]["outcome"], "unknown");
        let rule = if matches!(stop, "withdraw" | "lease") {
            "ACC-001"
        } else {
            "PROTO-002"
        };
        assert_eq!(records[2]["data"]["ruleId"], rule);
    }
}

#[test]
fn oversized_and_timed_out_replies_are_not_retried() {
    let (dir, shell) = credentialed();
    let runtime = runtime();
    for timeout in [false, true] {
        let runner = crate::runner::Runner::for_test(&shell, dir.path().join("unused")).unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let received = Arc::new(AtomicUsize::new(0));
        let count = received.clone();
        let addr = runtime.block_on(listen(move |_| {
            count.fetch_add(1, SeqCst);
            async move {
                if timeout {
                    std::future::pending::<()>().await;
                }
                Response::builder()
                    .header(
                        "content-type",
                        "application/x-git-upload-pack-advertisement",
                    )
                    .body(Bytes::from(vec![0; super::git::LIMIT + 1]))
                    .unwrap()
            }
        }));
        let state = shell.state().unwrap();
        let (instance, grant) = start_and_grant(&state);
        let b = super::RouteBinding::resolve(&state, &instance, 1, 1, &grant).unwrap();
        *runner.inner.controlled.lock().unwrap() = Some(instance);
        let tx = deliver_with_limits(
            &runner,
            Peer(addr, None, false),
            Some(Box::new(Marker(calls.clone(), false))),
            &b,
            super::ReplyLimits {
                max_bytes: super::git::LIMIT,
                ..Default::default()
            },
        )
        .unwrap();
        let before = shell.state().unwrap().records.len();
        let start = std::time::Instant::now();
        let reply = runtime.block_on(send(&tx, discovery()));
        if timeout {
            assert!(start.elapsed() >= std::time::Duration::from_secs(30));
        }
        assert_eq!(reply.status(), 502);
        assert!(!contains_marker(reply.body()));
        assert_eq!(calls.load(SeqCst), 1);
        assert_eq!(received.load(SeqCst), 1);
        let state = shell.state().unwrap();
        let records = &state.records[before..];
        assert_request(
            records,
            &["access-decision", "invocation-dispatched", "request-ended"],
        );
        assert_eq!(records[2]["data"]["ruleId"], "PROTO-002");
        assert_eq!(records[2]["data"]["outcome"], "unknown");
    }
}
