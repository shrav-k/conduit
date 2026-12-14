//! The walking skeleton: one call goes from the runner through `__http-bridge`, which proves the
//! gate's certificate, and the provider kit's gate to a container that the `docker` package
//! started for `run.v1`, and its answer comes back; the Agent's retirement then removes all the
//! run made. Opt-in: it needs a running Docker Desktop and runs by hand in a Docker window.
//! The fixture follows `provider_calls.rs` on the default SQLite store. The scripted server
//! and retirement assertions adapt the local-process test from `pre-v0-reset`.
#[allow(dead_code)]
#[path = "../src/fixtures.rs"]
mod fixtures;
mod package_target;
mod wait_support;

use conduitd::{Config, MissingExecutor, Shell, boundary, runner::Runner};
use package_target::package_target_dir;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
    time::Duration,
};

const PACKAGE: &str = "example.org/conduit/docker";
/// The worker image's base, pinned by digest; the provider pulls nothing.
const IMAGE: &str =
    "rust:1.97.1-bookworm@sha256:0e2bcaef56d041a486784e54104a81aebe0da44bd03019bd70bc0401e42e4a97";
const HTTPS: &str = "https://controller.test/mcp";
const IDENTITY_NAMES: [&str; 6] = [
    "ca.crt",
    "controller-id",
    "jwks.json",
    "tls.crt",
    "tls.key",
    "token",
];
const IDENTITY_MARKERS: [&str; 4] = [
    "BEGIN CERTIFICATE",
    "PRIVATE KEY",
    "eyJhbGci",
    "\"identity\":",
];

/// The run's server: a stdio MCP server answering `initialize`, `tools/list` and `ping.v1`,
/// whose answer reports what the container lets it see. It exits at the end of its input.
const SERVER: &str = r#"
import json, os, sys

def up_or_addressed():
    names = set()
    for name in os.listdir('/sys/class/net'):
        try:
            with open('/sys/class/net/%s/flags' % name) as flags:
                if int(flags.read().strip(), 16) & 1:
                    names.add(name)
        except OSError:
            pass
    try:
        with open('/proc/net/if_inet6') as addresses:
            for line in addresses:
                fields = line.split()
                if fields:
                    names.add(fields[-1])
    except OSError:
        pass
    return sorted(names)

def default_route():
    try:
        with open('/proc/net/route') as routes:
            for line in routes.readlines()[1:]:
                fields = line.split()
                if len(fields) > 7 and fields[1] == '00000000' and fields[7] == '00000000':
                    return True
    except OSError:
        pass
    try:
        with open('/proc/net/ipv6_route') as routes:
            for line in routes:
                fields = line.split()
                # The kernel's reject entry on lo is all zeros too; it routes nothing out.
                if (len(fields) == 10 and fields[0] == '0' * 32 and fields[1] == '00'
                        and fields[9] != 'lo'):
                    return True
    except OSError:
        pass
    return False

def root_mount_options():
    options = []
    with open('/proc/self/mountinfo') as mounts:
        for line in mounts:
            fields = line.split()
            if fields[4] == '/':
                options = fields[5].split(',')
    return options

def observe():
    return {
        'user': os.getuid(),
        'dockerenv': os.path.exists('/.dockerenv'),
        'interfaces': up_or_addressed(),
        'defaultRoute': default_route(),
        'rootMountOptions': root_mount_options(),
        'identityNames': sorted(os.listdir(os.environ['CONDUIT_IDENTITY_DIR'])),
        'controllerUrlSet': 'CONDUIT_URL' in os.environ,
    }

for line in sys.stdin:
    try:
        message = json.loads(line)
    except ValueError:
        continue
    if not isinstance(message, dict) or 'id' not in message or 'method' not in message:
        continue
    method, params = message['method'], message.get('params') or {}
    if method == 'initialize':
        result = {'protocolVersion': params.get('protocolVersion'),
                  'serverInfo': {'name': 'docker-skeleton', 'version': '1'},
                  'capabilities': {'tools': {}}}
    elif method == 'tools/list':
        result = {'tools': [{'name': 'ping.v1', 'inputSchema': {'type': 'object'}}]}
    elif method == 'tools/call' and params.get('name') == 'ping.v1':
        result = {'content': [], 'structuredContent': observe()}
    elif method == 'ping':
        result = {}
    else:
        error = {'code': -32601, 'message': 'method not found'}
        print(json.dumps({'jsonrpc': '2.0', 'id': message['id'], 'error': error}), flush=True)
        continue
    print(json.dumps({'jsonrpc': '2.0', 'id': message['id'], 'result': result}), flush=True)
"#;

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()
        .unwrap()
}

/// Docker's socket: `DOCKER_HOST` where it is a `unix://` path, else Docker Desktop's. Never
/// printed: every message that could hold it goes through `Redact`.
fn socket() -> PathBuf {
    std::env::var("DOCKER_HOST")
        .ok()
        .and_then(|host| host.strip_prefix("unix://").map(PathBuf::from))
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").expect("HOME is set"))
                .join(".docker/run/docker.sock")
        })
}

struct Redact(String);
impl Redact {
    fn show(&self, value: impl std::fmt::Display) -> String {
        value.to_string().replace(&self.0, "<socket>")
    }
}

fn docker(socket: &Path, arguments: &[&str]) -> std::process::Output {
    Command::new("docker")
        .arg("--host")
        .arg(format!("unix://{}", socket.display()))
        .args(arguments)
        .output()
        .expect("the docker CLI runs")
}

fn listed(socket: &Path, arguments: &[&str]) -> BTreeSet<String> {
    let output = docker(socket, arguments);
    let redact = Redact(socket.display().to_string());
    assert!(
        output.status.success(),
        "docker {}: {}",
        arguments.join(" "),
        redact.show(String::from_utf8_lossy(&output.stderr))
    );
    String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect()
}

fn containers(socket: &Path, label: &str) -> BTreeSet<String> {
    let filter = format!("label={label}");
    listed(
        socket,
        &["ps", "--all", "--quiet", "--no-trunc", "--filter", &filter],
    )
}

fn volumes(socket: &Path, label: &str) -> BTreeSet<String> {
    let filter = format!("label={label}");
    listed(socket, &["volume", "ls", "--quiet", "--filter", &filter])
}

fn inspected(socket: &Path, arguments: &[&str]) -> Value {
    let output = String::from_utf8(docker(socket, arguments).stdout).unwrap();
    serde_json::from_str::<Value>(&output).unwrap()[0].clone()
}

/// Notes what is labeled `conduit.provider` when the test starts; on any exit, removes by ID
/// each such container and volume that was not among them.
struct Guard {
    socket: PathBuf,
    containers: BTreeSet<String>,
    volumes: BTreeSet<String>,
}
impl Guard {
    fn new(socket: &Path) -> Self {
        Self {
            socket: socket.to_owned(),
            containers: containers(socket, "conduit.provider"),
            volumes: volumes(socket, "conduit.provider"),
        }
    }
}
impl Drop for Guard {
    fn drop(&mut self) {
        let socket = &self.socket;
        let left = |listed: std::process::Output| -> Vec<String> {
            String::from_utf8_lossy(&listed.stdout)
                .lines()
                .map(str::to_owned)
                .collect()
        };
        let all = ["ps", "--all", "--quiet", "--no-trunc"];
        let filter = ["--filter", "label=conduit.provider"];
        for id in left(docker(socket, &[&all[..], &filter[..]].concat())) {
            if !self.containers.contains(&id) {
                docker(socket, &["stop", &id]);
                docker(socket, &["rm", &id]);
            }
        }
        for name in left(docker(
            socket,
            &[&["volume", "ls", "--quiet"][..], &filter[..]].concat(),
        )) {
            if !self.volumes.contains(&name) {
                docker(socket, &["volume", "rm", &name]);
            }
        }
    }
}

/// The archive, packed as `secrets.rs` packs `secrets-file`, offline, and without the variables
/// a test runner sets for this test (`CARGO_MANIFEST_DIR`, `CARGO_PKG_*` and the like): build
/// scripts read them, so with them the packer would rebuild what was built before the window,
/// and a Docker window compiles nothing.
fn pack() -> (String, String) {
    let package = repository().join("packages/docker");
    let mut cargo = Command::new("cargo");
    for name in std::env::vars_os().map(|(name, _)| name) {
        let text = name.to_string_lossy();
        if text.starts_with("CARGO_PKG_")
            || text.starts_with("CARGO_BIN_EXE_")
            || [
                "CARGO_MANIFEST_DIR",
                "CARGO_MANIFEST_PATH",
                "CARGO_MANIFEST_LINKS",
                "CARGO_CRATE_NAME",
                "CARGO_BIN_NAME",
                "CARGO_PRIMARY_PACKAGE",
                "CARGO_TARGET_TMPDIR",
                "CARGO_RUSTC_CURRENT_DIR",
                "OUT_DIR",
            ]
            .contains(&text.as_ref())
        {
            cargo.env_remove(&name);
        }
    }
    let output = cargo
        .current_dir(&package)
        .envs(package_target_dir(&package).map(|dir| ("CARGO_TARGET_DIR", dir)))
        .env("CARGO_NET_OFFLINE", "true")
        .args([
            "run",
            "--offline",
            "--locked",
            "--release",
            "--bin",
            "package",
        ])
        .output()
        .unwrap();
    let tail = output.stderr.len().saturating_sub(3000);
    assert!(
        output.status.success(),
        "packing the docker package failed: {}",
        String::from_utf8_lossy(&output.stderr[tail..])
    );
    let output = String::from_utf8(output.stdout).unwrap();
    let digest = output.trim().rsplit_once("sha256:").unwrap().1.to_owned();
    let archive = package.join("dist/docker.tar.gz");
    (format!("{}#{digest}", archive.display()), digest)
}

#[track_caller]
fn until(what: &str, ready: impl FnMut() -> bool) {
    wait_support::until(what, wait_support::HANG, Duration::from_millis(10), ready);
}

// Fields drop in this order: the runner and its provider first, the store's folder last.
struct Fixture {
    runner: Runner,
    shell: Arc<Shell>,
    redact: Redact,
    _temp: tempfile::TempDir,
}

impl Fixture {
    fn new(socket: &Path) -> Self {
        let (archive, digest) = pack();
        let temp = tempfile::tempdir().unwrap();
        let shell = Arc::new(
            Shell::open(
                &temp.path().join("store"),
                boundary::context(&repository()).unwrap(),
                Config {
                    // A provider run needs an HTTPS address; this placeholder is never reached.
                    controller_https_url: Some(HTTPS.into()),
                    initialize_timeout: wait_support::HANG,
                    call_timeout: wait_support::HANG,
                    ..Config::default()
                },
            )
            .unwrap(),
        );
        shell.submit(json!({"kind":"first-start","machine":conduitd::local_machine(BTreeMap::new()).unwrap()}), &MissingExecutor).unwrap();
        boundary::install_package(&shell, &repository(), &archive).unwrap();
        let base = fixtures::cases().join("conventions/setup/review-relative-provider");
        let documents: Value =
            serde_json::from_slice(&fs::read(base.join("documents.json")).unwrap()).unwrap();
        let mut documents = documents.as_array().unwrap().clone();
        // Keep test.v1's Machine kinds and platforms and both local placements. The Resource
        // still belongs to core, but its template now selects the installed provider.
        documents.retain(|doc| doc["metadata"]["name"] != "provider.v1");
        for doc in &mut documents {
            if doc["metadata"]["name"] == "provider-template" {
                doc["spec"] = json!({
                    "type":format!("{PACKAGE}#docker.v1"),
                    "config":{"socket":socket,"image":IMAGE,"maxLifetime":600}
                });
            }
        }
        let api = documents[0]["apiVersion"].clone();
        documents.extend([
            json!({"apiVersion":api,"kind":"Conduit","metadata":{"name":"test-call"},"spec":{"capability":"#test-cap.v1","operations":["#ping.v1"]}}),
            json!({"apiVersion":api,"kind":"Conduit","metadata":{"name":"runtime-test"},"from":"test-call","consumer":{"kind":"Interface","name":"root"},"target":{"kind":"Agent","name":"a"}}),
        ]);
        let mut manifest = boundary::value(&base.join("manifest.json")).unwrap();
        manifest["packages"] =
            json!({PACKAGE:{"version":"0.1.0","digest":format!("sha256:{digest}")}});
        manifest["implementations"]
            .as_object_mut()
            .unwrap()
            .remove("provider-server");
        manifest["implementations"]["relative"] = json!({
            "implements":["#ping.v1"], "plain":true, "tools":{"#ping.v1":"ping.v1"},
            "command":["/usr/bin/python3","-u","-c",SERVER]
        });
        let state = shell.state().unwrap();
        let root = Self::object_id(&shell, "root");
        let route = state
            .objects
            .iter()
            .find(|o| o["local_name"] == "management" && o["consumer"] == root)
            .unwrap();
        let reply = shell.submit(json!({"kind":"register-project","snapshots":[],"builtin":shell.context.builtin,
            "project":{"manifest":manifest,"documents":documents,"directory":null},
            "request":{"sender":root,"caller":root,"conduit":route["id"],"target":route["target"],"operation":format!("{}#register.v1",shell.context.core_package)}}), &MissingExecutor).unwrap();
        let redact = Redact(socket.display().to_string());
        assert_eq!(
            reply["accepted"],
            true,
            "the project was refused: {}",
            redact.show(&reply)
        );
        let runner =
            Runner::for_test(&shell, PathBuf::from(env!("CARGO_BIN_EXE_conduit"))).unwrap();
        let fixture = Self {
            runner,
            shell,
            redact,
            _temp: temp,
        };
        for (tool, arguments) in [
            (
                "core.set-up.v1",
                json!({"object":{"kind":"Resource","name":"provider"}}),
            ),
            (
                "management.set-up.v1",
                json!({"object":{"kind":"Fleet","name":"s1"}}),
            ),
            ("access.open.v1", json!({"conduit":"runtime-test"})),
        ] {
            fixture.succeeds(&fixture.invoke(tool, arguments), tool);
        }
        fixture
    }

    fn object_id(shell: &Shell, name: &str) -> String {
        shell
            .state()
            .unwrap()
            .objects
            .iter()
            .find(|o| o["name"] == name && o.get("spec").is_none())
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .into()
    }

    fn id(&self, name: &str) -> String {
        Self::object_id(&self.shell, name)
    }

    fn invoke(&self, tool: &str, arguments: Value) -> Value {
        let ticket = self.shell.begin(json!({"kind":"invoke","request":{"identity":{"kind":"object","id":self.id("root")},"tool":tool,"arguments":arguments}}), &self.runner).unwrap();
        until("invoke: invocation reply", || {
            ticket.try_reply().unwrap().is_some()
        });
        ticket.try_reply().unwrap().unwrap()
    }

    #[track_caller]
    fn succeeds(&self, reply: &Value, what: &str) {
        let outcome = &reply["_meta"][format!("{}outcome", self.shell.context.meta_prefix)];
        assert_eq!(
            outcome,
            "succeeded",
            "{what} did not succeed: {}; {}",
            self.redact.show(reply),
            self.redact.show(format!("{:?}", self.runner.diagnostics()))
        );
    }

    fn stop_outcomes(&self, subject: &str) -> Vec<Value> {
        let stop = format!("{}#stop.v1", self.shell.context.core_package);
        self.shell
            .state()
            .unwrap()
            .records
            .iter()
            .filter(|r| {
                r["type"] == "provider-call"
                    && r["subject"] == subject
                    && r["data"]["operation"] == stop
                    && r["data"]["phase"] == "ended"
            })
            .map(|r| r["data"]["outcome"].clone())
            .collect()
    }
}

fn empty(value: &Value) -> bool {
    value.is_null()
        || value.as_array().is_some_and(Vec::is_empty)
        || value.as_object().is_some_and(serde_json::Map::is_empty)
}

#[test]
#[ignore = "needs a running Docker Desktop; run by hand in a Docker window"]
fn a_container_answers_through_the_runner_the_gate_and_the_bridge() {
    let socket = socket();
    assert!(
        socket.exists(),
        "Docker's socket is absent; run this test only in a Docker window"
    );
    let _guard = Guard::new(&socket);
    let fixture = Fixture::new(&socket);

    // The Agent's set-up starts its run in a container; the turn reaches it and comes back.
    let agent = json!({"object":{"kind":"Agent","name":"a"}});
    fixture.succeeds(
        &fixture.invoke("s1.set-up.v1", agent.clone()),
        "the Agent's set-up",
    );
    let reply = fixture.invoke("runtime-test.ping.v1", json!({}));
    fixture.succeeds(&reply, "the turn");
    let mut seen = reply["structuredContent"].clone();
    let options = seen
        .as_object_mut()
        .unwrap()
        .remove("rootMountOptions")
        .unwrap();
    assert!(
        options.as_array().unwrap().contains(&json!("ro")),
        "the root is mounted {options}"
    );
    assert_eq!(
        seen,
        json!({
            "user":10001,
            "dockerenv":true,
            "interfaces":["lo"],
            "defaultRoute":false,
            "identityNames":IDENTITY_NAMES,
            "controllerUrlSet":true
        })
    );

    // Docker's own view, by label, is the proof of the body.
    let id = fixture.id("a");
    let object = format!("conduit.object={id}");
    let container = containers(&socket, &object);
    assert_eq!(container.len(), 1, "one container for the Agent");
    let container = container.into_iter().next().unwrap();
    let volume = volumes(&socket, &object);
    assert_eq!(volume.len(), 1, "one volume for the Agent");
    let volume = volume.into_iter().next().unwrap();
    let body = inspected(&socket, &["container", "inspect", &container]);
    let config = &body["Config"];
    let provider = config["Labels"]["conduit.provider"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(provider.len() == 64 && provider.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f')));
    assert_eq!(config["Labels"]["conduit.object"], id);
    // Docker may write the reference in full; the pinned digest is what must hold.
    let digest = IMAGE.split_once('@').unwrap().1;
    assert!(
        config["Image"]
            .as_str()
            .is_some_and(|image| image.ends_with(&format!("@{digest}"))),
        "the container is not from the pinned digest"
    );
    assert!(empty(&config["Entrypoint"]), "an entrypoint was set");
    assert_eq!(
        config["Cmd"],
        json!(["/usr/bin/python3", "-u", "-c", SERVER])
    );
    assert_eq!(config["User"], "10001:10001");
    assert_eq!(config["WorkingDir"], "/tmp");
    let environment: Vec<&str> = config["Env"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert!(environment.contains(&"CONDUIT_IDENTITY_DIR=/conduit/identity"));
    assert!(environment.contains(&format!("CONDUIT_URL={HTTPS}").as_str()));
    assert_eq!(
        (&config["OpenStdin"], &config["StdinOnce"], &config["Tty"]),
        (&json!(true), &json!(true), &json!(false))
    );
    let host = &body["HostConfig"];
    assert_eq!(host["ReadonlyRootfs"], true);
    assert_eq!(
        host["Tmpfs"],
        json!({"/tmp":"rw,noexec,nosuid,nodev,size=16m"})
    );
    assert_eq!(host["CapDrop"], json!(["ALL"]));
    assert_eq!(host["SecurityOpt"], json!(["no-new-privileges"]));
    assert_eq!(host["NetworkMode"], "none");
    assert_eq!(host["PidsLimit"], 64);
    assert_eq!(host["Memory"], 268435456);
    assert_eq!(host["NanoCpus"], 1000000000);
    assert_eq!(host["RestartPolicy"]["Name"], "no");
    assert_eq!(host["AutoRemove"], false);
    assert_eq!(host["LogConfig"]["Type"], "none");
    assert_eq!(host["Privileged"], false);
    for absent in ["Binds", "Devices", "ExtraHosts", "PortBindings"] {
        assert!(empty(&host[absent]), "{absent} is set");
    }
    let mounts = body["Mounts"].as_array().unwrap();
    assert_eq!(mounts.len(), 1, "one mount");
    assert_eq!(
        (
            &mounts[0]["Type"],
            &mounts[0]["Name"],
            &mounts[0]["Destination"]
        ),
        (&json!("volume"), &json!(volume), &json!("/conduit"))
    );
    // Docker adds labels of its own to a volume it names; these two must be the provider's.
    let labels = &inspected(&socket, &["volume", "inspect", &volume])["Labels"];
    assert_eq!(
        (&labels["conduit.provider"], &labels["conduit.object"]),
        (&json!(provider), &json!(id))
    );

    // No identity material in the records, the Agent's inspection or the runner's diagnostics.
    let export = fixture
        .shell
        .submit(json!({"kind":"export-records"}), &MissingExecutor)
        .unwrap();
    let inspection = fixture.invoke("s1.inspect.v1", agent.clone());
    fixture.succeeds(&inspection, "the Agent's inspection");
    for value in [export, inspection, json!(fixture.runner.diagnostics())] {
        let text = value.to_string();
        assert!(
            IDENTITY_MARKERS.iter().all(|marker| !text.contains(marker)),
            "a record, inspection or diagnostic contains identity material"
        );
    }

    // The retirement stops the run, and Docker holds nothing the provider made.
    fixture.succeeds(
        &fixture.invoke("s1.retire.v1", agent),
        "the Agent's retirement",
    );
    assert_eq!(fixture.stop_outcomes(&id), [json!("succeeded")]);
    let label = format!("conduit.provider={provider}");
    assert!(
        containers(&socket, &label).is_empty(),
        "a container was left"
    );
    assert!(volumes(&socket, &label).is_empty(), "a volume was left");
}
