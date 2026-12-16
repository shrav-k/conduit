//! Install the real Docker archive without a socket. Exercise the same held selection and
//! private child protocol with a synthetic backend, and opt in to the container proof separately.
use conduitd::runner::machine_provider::{Admission, Committed, Operation::*};
use uuid::Uuid;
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
};

const PACKAGE: &str = "example.org/conduit/docker";
/// The worker image's base, pinned by digest; the provider pulls nothing.
const IMAGE: &str =
    "rust:1.97.1-bookworm@sha256:0e2bcaef56d041a486784e54104a81aebe0da44bd03019bd70bc0401e42e4a97";

const IDENTITY_NAMES: [&str; 4] = ["ca.crt", "controller-id", "jwks.json", "token"];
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
fn package_command() -> Command {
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
    cargo
        .current_dir(&package)
        .envs(package_target_dir(&package).map(|dir| ("CARGO_TARGET_DIR", dir)))
        .env("CARGO_NET_OFFLINE", "true");
    cargo
}
fn pack() -> (String, String) {
    let package = repository().join("packages/docker");
    let output = package_command()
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

// Install each variant as a real archive. The kit variant changes only the executable
// and host declaration. The others exercise Type validation and a second capability.
const HOSTS: &str = "[darwin/arm64, linux/amd64, linux/arm64]";
#[derive(Clone, Copy, PartialEq)]
enum Variant {
    Kit,
    Mixed,
    Invalid,
}

fn test_archive(directory: &Path, platforms: &str, variant: Variant) -> (String, String) {
    let result = package_command()
        .args([
            "build",
            "--locked",
            "--offline",
            "--release",
            "--example",
            "kit-fixture",
            "--message-format=json",
        ])
        .output()
        .unwrap();
    assert!(result.status.success(), "kit fixture build failed");
    let binary = String::from_utf8(result.stdout)
        .unwrap()
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find_map(|v| v["executable"].as_str().map(PathBuf::from))
        .unwrap();
    let package = repository().join("packages/docker");
    let mut manifest = fs::read_to_string(package.join("conduit.yaml")).unwrap();
    let mut contracts = fs::read_to_string(package.join("contracts.yaml"))
        .unwrap()
        .replace("[darwin/arm64]", platforms);
    match variant {
        Variant::Kit => {}
        Variant::Invalid => contracts.push_str("  protocols: {mcp: {}}\n"),
        Variant::Mixed => {
            manifest = manifest
                .replace("[docker.v1]", "[docker.v1, health.v1, status.v1]")
                .replace("implements:", "implements:\n    - '#health.v1'")
                .replace("[bin/docker-provider]", "[bin/docker-provider, --mixed]");
            contracts = contracts
                .replace("machine-provider.v1]", "machine-provider.v1, '#status.v1']")
                .replace(
                    "  implementation:",
                    "  implementation:\n    '#health.v1': '#provider'",
                );
            contracts.push_str(
                r#"
---
apiVersion: github.com/shrav-k/conduit/v0
kind: Operation
metadata: {name: health.v1}
spec:
  inputSchema: {type: object}
  outputSchema: {type: object, properties: {healthy: {type: boolean}}, required: [healthy]}
---
apiVersion: github.com/shrav-k/conduit/v0
kind: Capability
metadata: {name: status.v1}
spec: {operations: ['#health.v1']}
"#,
            );
        }
    }
    let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(
        Vec::new(),
        flate2::Compression::fast(),
    ));
    for (name, data, mode) in [
        ("bin/docker-provider", fs::read(binary).unwrap(), 0o755),
        ("conduit.yaml", manifest.into_bytes(), 0o644),
        ("contracts.yaml", contracts.into_bytes(), 0o644),
    ] {
        let mut header = tar::Header::new_ustar();
        header.set_size(data.len() as u64);
        header.set_mode(mode);
        header.set_cksum();
        tar.append_data(&mut header, name, data.as_slice()).unwrap();
    }
    let archive = tar.into_inner().unwrap().finish().unwrap();
    let path = directory.join("fixture.tar.gz");
    fs::write(&path, &archive).unwrap();
    let digest = conduit_controller::packages::bytes_digest(&archive);
    (format!("{}#{digest}", path.display()), digest[7..].into())
}
#[test]
fn the_controller_installs_the_docker_archive_without_a_socket() {
    let temp = tempfile::tempdir().unwrap();
    let shell = Shell::open(
        &temp.path().join("store"),
        boundary::context(&repository()).unwrap(),
        Config::default(),
    )
    .unwrap();
    shell.submit(json!({"kind":"first-start","machine":conduitd::local_machine(BTreeMap::new()).unwrap()}), &MissingExecutor).unwrap();
    let (archive, digest) = pack();
    let source = Path::new(archive.rsplit_once('#').unwrap().0);
    let request = json!({"kind":"invoke","request":{"identity":{"kind":"object","id":Fixture::object_id(&shell,"root")},
        "tool":"management.install.v1","arguments":{"address":PACKAGE,"version":"0.1.0","digest":format!("sha256:{digest}"),
        "fetch":url::Url::from_file_path(source).unwrap().to_string()}}});
    let reply = shell.submit(request.clone(), &MissingExecutor).unwrap();
    assert_eq!(reply["isError"], false, "installation refused");
    let state = shell.state().unwrap();
    let installed = state
        .installed_packages
        .iter()
        .find(|p| p.package.digest == format!("sha256:{digest}"))
        .unwrap();
    let manifest = installed.package.project.manifest.as_ref().unwrap();
    assert!(manifest.get("destroysData").is_none());
    assert_eq!(
        manifest["implementations"]["provider"]["implements"]
            .as_array()
            .unwrap()
            .len(),
        4
    );
    let repeated = shell.submit(request, &MissingExecutor).unwrap();
    for result in [reply, repeated] {
        assert_eq!(result["isError"], false);
        assert_eq!(
            result["structuredContent"]["destructiveOperations"],
            json!([])
        );
        assert!(result["structuredContent"].get("destroysData").is_none());
    }
}

// Fields drop in this order: the runner and its provider first, the store's folder last.
struct Fixture {
    runner: Runner,
    shell: Arc<Shell>,

    _temp: tempfile::TempDir,
}

impl Fixture {
    fn new(socket: Option<&Path>) -> Self {
        Self::with_program(socket, HOSTS, "/usr/bin/python3", Variant::Kit)
    }
    fn with_program(
        socket: Option<&Path>,
        platforms: &str,
        command: &str,
        variant: Variant,
    ) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let (archive, digest) = if socket.is_some() {
            pack()
        } else {
            test_archive(temp.path(), platforms, variant)
        };
        let socket = socket.unwrap_or(Path::new("/synthetic"));
        let shell = Arc::new(
            Shell::open(
                &temp.path().join("store"),
                boundary::context(&repository()).unwrap(),
                Config {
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

        documents.retain(|doc| doc["metadata"]["name"] != "provider.v1");
        for doc in &mut documents {
            match doc["metadata"]["name"].as_str() {
                Some("provider") => {
                    doc.as_object_mut().unwrap().remove("machine");
                }
                Some("a") => {
                    doc.as_object_mut().unwrap().remove("runtime");
                    doc["machine"] = json!("guest");
                }
                Some("test.v1") => {
                    doc["spec"]["machine"]["kinds"] = json!(["container-host"]);
                }
                _ => {}
            }
            if doc["metadata"]["name"] == "provider-template" {
                doc["spec"] = json!({
                    "type":format!("{PACKAGE}#docker.v1"),
                    "config":{"socket":socket,"image":IMAGE,"maxLifetime":600}
                });
            }
        }
        let api = documents[0]["apiVersion"].clone();
        documents.extend([
            json!({"apiVersion":api,"kind":"Type","metadata":{"name":"guest.v1"},"spec":{"family":"Machine","kind":"container-host","platforms":["linux/arm64"],"isolation":"container"}}),
            json!({"apiVersion":api,"kind":"Machine","metadata":{"name":"guest-template"},"spec":{"type":"#guest.v1"}}),
            json!({"apiVersion":api,"kind":"Machine","metadata":{"name":"guest"},"from":"guest-template","host":"local","platform":"linux/arm64"}),
            json!({"apiVersion":api,"kind":"Conduit","metadata":{"name":"test-call"},"spec":{"protocol":"mcp","operations":["#ping.v1"]}}),
            json!({"apiVersion":api,"kind":"Conduit","metadata":{"name":"runtime-test"},"from":"test-call","consumer":{"kind":"Interface","name":"root"},"target":{"kind":"Agent","name":"a"}}),
        ]);
        if variant == Variant::Mixed {
            documents.extend([
                json!({"apiVersion":api,"kind":"Conduit","metadata":{"name":"status-call"},"spec":{"protocol":"mcp","operations":[format!("{PACKAGE}#health.v1")]}}),
                json!({"apiVersion":api,"kind":"Conduit","metadata":{"name":"check-provider"},"from":"status-call","consumer":{"kind":"Interface","name":"root"},"target":{"kind":"Resource","name":"provider"}}),
            ]);
        }
        let mut manifest = boundary::value(&base.join("manifest.json")).unwrap();
        manifest["packages"] =
            json!({PACKAGE:{"version":"0.1.0","digest":format!("sha256:{digest}")}});
        manifest["implementations"]
            .as_object_mut()
            .unwrap()
            .remove("provider-server");
        manifest["implementations"]["relative"] = json!({
            "implements":["#ping.v1"], "plain":true, "tools":{"#ping.v1":"ping.v1"},
            "command":[command,"-u","-c",SERVER]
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
        Self {
            runner,
            shell,
            _temp: temp,
        }
    }
    fn admission(&self) -> Admission {
        Admission {
            machine: self.id("guest"),
            host: self.id("local"),
            runtime: "synthetic".into(),
            platform: "linux/arm64".into(),
            isolation: "container".into(),
        }
    }
    fn reservation(&self) -> Committed {
        let provider = self.id("provider");
        let state = self.shell.state().unwrap();
        let p = state.objects.iter().find(|o| o["id"] == provider).unwrap();
        Committed {
            object: self.id("a"),
            machine: self.id("guest"),
            instance: Uuid::new_v4().to_string(),
            provider,
            revision: p["revision"].as_str().unwrap().into(),
            epoch: self.shell.epoch().unwrap(),
            generation: self.runner.role_generation().unwrap(),
            runtime: "synthetic".into(),
            attempt: Uuid::new_v4().to_string(),
        }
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
}
#[test]
fn committed_subject_through_installed_child_kit_gate_and_bridge() {
    let mut f = Fixture::new(None);
    let a = f.reservation();
    let mut mismatch = f.admission();
    mismatch.isolation = "vm".into();
    assert!(f.runner.attach_provider(a.clone(), mismatch).is_err());
    let provider = f.runner.attach_provider(a.clone(), f.admission()).unwrap();
    assert_eq!(f.runner.running_count(), 0);
    let mut changed = a.clone();
    changed.runtime = "another-runtime".into();
    for operation in [Start, Inspect, Stop] {
        let report = provider.call(&changed, operation, None);
        assert_eq!(report.record["data"]["outcome"], "unavailable");
        assert!(
            report.record["data"]["reason"]
                .as_str()
                .unwrap()
                .contains("MCH-026")
        );
        assert!(report.observation.is_none());
    }
    let mut stale = a.clone();
    stale.epoch += 1;
    assert_eq!(
        provider.call(&stale, Start, None).record["data"]["outcome"],
        "unavailable"
    );
    let mut wrong = a.clone();
    wrong.machine = f.id("local");
    assert_eq!(
        provider.call(&wrong, Start, None).record["data"]["outcome"],
        "unavailable"
    );
    let started = provider.call(&a, Start, None);
    assert_eq!(
        started.record["data"]["outcome"], "succeeded",
        "{}",
        started.record
    );
    assert_eq!(started.observation.as_ref().unwrap()["existing"], false);
    // pc4_installed_child_does_not_return_the_old_incumbent_for_a_different_runtime.
    // The new reservation and admission agree with each other, but conflict with A.
    let mut admission = f.admission();
    admission.runtime = "another-runtime".into();
    let other = Committed {
        runtime: admission.runtime.clone(),
        attempt: Uuid::new_v4().to_string(),
        ..a.clone()
    };
    let reused = f.runner.attach_provider(other.clone(), admission).unwrap();
    for operation in [Start, Inspect, Stop] {
        let report = reused.call(&other, operation, None);
        assert_eq!(report.record["data"]["outcome"], "failed");
        assert!(
            report.record["data"]["reason"]
                .as_str()
                .unwrap()
                .contains("MCH-026")
        );
        assert!(report.observation.is_none());
    }
    assert_eq!(
        provider.call(&a, Start, None).observation.unwrap()["existing"],
        true
    );
    assert_eq!(
        provider
            .bridge_call(&a, &started, "ping.v1", json!({}))
            .unwrap()["structuredContent"],
        json!({"ping":true})
    );
    let inspected = provider.call(&a, Inspect, None);
    assert_eq!(
        provider
            .bridge_call(&a, &inspected, "ping.v1", json!({}))
            .unwrap()["structuredContent"],
        json!({"ping":true})
    );
    let observation = inspected.observation.unwrap();
    assert_eq!(observation["state"], "running");
    assert_eq!(observation["source"], a.provider);
    let b = f.reservation();
    let conflict = provider.call(&b, Start, None);
    assert!(conflict.observation.is_none());
    assert_eq!(conflict.record["data"]["outcome"], "unknown");
    let mut changed = a.clone();
    changed.instance = b.instance.clone();
    assert_eq!(
        provider.call(&changed, Stop, None).record["data"]["outcome"],
        "unavailable"
    );
    for _ in 0..2 {
        assert_eq!(
            provider.call(&a, Stop, None).observation.unwrap()["state"],
            "stopped"
        );
    }
    assert!(provider.call(&a, Start, None).observation.is_none());
    // Stop the role, reopen the ledger in a new child, then deliver A's delayed stop.
    drop(provider);
    f.runner.shutdown();
    f.runner = Runner::for_test(&f.shell, PathBuf::from(env!("CARGO_BIN_EXE_conduit"))).unwrap();
    let b = f.reservation();
    let provider = f.runner.attach_provider(b.clone(), f.admission()).unwrap();
    let a = Committed {
        generation: b.generation,
        epoch: b.epoch,
        attempt: Uuid::new_v4().to_string(),
        ..a
    };
    assert_eq!(
        provider.call(&a, Inspect, None).observation.unwrap()["state"],
        "stopped"
    );
    assert_eq!(
        provider.call(&b, Start, None).observation.unwrap()["existing"],
        false
    );
    assert_eq!(
        provider.call(&a, Stop, None).observation.unwrap()["instance"],
        a.instance
    );
    assert_eq!(
        provider.call(&b, Inspect, None).observation.unwrap()["state"],
        "running"
    );
    assert_eq!(
        provider.call(&b, Stop, None).observation.unwrap()["state"],
        "stopped"
    );
    assert_eq!(f.runner.running_count(), 0);
    for value in [
        started.record,
        observation,
        conflict.record,
        json!(f.runner.diagnostics()),
    ] {
        assert!(
            IDENTITY_MARKERS
                .iter()
                .all(|marker| !value.to_string().contains(marker))
        );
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
    let fixture = Fixture::new(Some(&socket));
    let reservation = fixture.reservation();
    let child = fixture
        .runner
        .attach_provider(reservation.clone(), fixture.admission())
        .unwrap();
    let started = child.call(&reservation, Start, None);
    assert_eq!(started.record["data"]["outcome"], "succeeded");
    let reply = child
        .bridge_call(&reservation, &started, "ping.v1", json!({}))
        .unwrap();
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
            "controllerUrlSet":false
        })
    );

    // Docker's own view, by label, is the proof of the body.
    let id = fixture.id("a");
    let object = format!("conduit.object={id}");
    let container = containers(&socket, &object);
    assert_eq!(container.len(), 1, "one container for the Agent");
    let container = container.into_iter().next().unwrap();
    let volume = volumes(&socket, &object);
    assert!(volume.is_empty());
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
    assert_eq!(config["Entrypoint"][0], "/usr/bin/python3");
    assert_eq!(config["Labels"]["conduit.instance"], reservation.instance);
    assert_eq!(config["Labels"]["conduit.machine"], reservation.machine);
    assert_eq!(config["Labels"]["conduit.owner"], reservation.provider);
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
    assert!(environment.contains(&"CONDUIT_IDENTITY_DIR=/tmp/identity"));
    assert!(environment.iter().all(|v| !v.starts_with("CONDUIT_URL=")));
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
    assert!(empty(&body["Mounts"]));
    // No identity material in the records, the Agent's inspection or the runner's diagnostics.
    let export = fixture
        .shell
        .submit(json!({"kind":"export-records"}), &MissingExecutor)
        .unwrap();
    let inspection = child.call(&reservation, Inspect, None).observation.unwrap();
    assert_eq!(inspection["state"], "running");
    for value in [export, inspection, json!(fixture.runner.diagnostics())] {
        let text = value.to_string();
        assert!(
            IDENTITY_MARKERS.iter().all(|marker| !text.contains(marker)),
            "a record, inspection or diagnostic contains identity material"
        );
    }

    assert_eq!(
        child.call(&reservation, Stop, None).observation.unwrap()["state"],
        "stopped"
    );
    let label = format!("conduit.provider={provider}");
    assert!(
        containers(&socket, &label).is_empty(),
        "a container was left"
    );
    assert!(volumes(&socket, &label).is_empty(), "a volume was left");
}

#[test]
fn mac_host_must_match_provider_support() {
    let unsupported = if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        "[darwin/arm64]"
    } else {
        "[linux/amd64]"
    };
    let f = Fixture::with_program(None, unsupported, "/usr/bin/python3", Variant::Kit);
    let error = f
        .runner
        .attach_provider(f.reservation(), f.admission())
        .err()
        .expect("started provider on an unsupported host");
    assert!(
        error.contains("CTR-017") && error.contains("host"),
        "{error}"
    );
}
#[test]
fn invalid_provider_type_is_refused_at_archive_install() {
    let temp = tempfile::tempdir().unwrap();
    let shell = Shell::open(
        &temp.path().join("store"),
        boundary::context(&repository()).unwrap(),
        Config::default(),
    )
    .unwrap();
    shell.submit(json!({"kind":"first-start","machine":conduitd::local_machine(BTreeMap::new()).unwrap()}), &MissingExecutor).unwrap();
    let (archive, _) = test_archive(temp.path(), HOSTS, Variant::Invalid);
    let error = boundary::install_package(&shell, &repository(), &archive).unwrap_err();
    assert!(error.contains("CTR-016"), "{error}");
    assert!(shell.state().unwrap().installed_packages.is_empty());
}

#[test]
fn unrelated_capability_uses_supervised_stream_without_client_provider_access() {
    let f = Fixture::with_program(None, HOSTS, "/usr/bin/python3", Variant::Mixed);
    let _provider = f
        .runner
        .attach_provider(f.reservation(), f.admission())
        .unwrap();
    let invoke = |tool: &str, arguments: Value| {
        let ticket=f.shell.begin(json!({"kind":"invoke","request":{"identity":{"kind":"object","id":f.id("root")},"tool":tool,"arguments":arguments}}),&f.runner).unwrap();
        wait_support::until(
            "ordinary capability reply",
            wait_support::HANG,
            std::time::Duration::from_millis(10),
            || ticket.try_reply().unwrap().is_some(),
        );
        ticket.try_reply().unwrap().unwrap()
    };
    for (tool, args) in [
        (
            "core.set-up.v1",
            json!({"object":{"kind":"Resource","name":"provider"}}),
        ),
        ("access.open.v1", json!({"conduit":"check-provider"})),
    ] {
        let reply = invoke(tool, args);
        assert_eq!(reply["isError"], false, "{reply}");
    }
    for name in [
        "list-machines.v1",
        "start-instance.v1",
        "inspect-instance.v1",
        "stop-instance.v1",
    ] {
        let reply = invoke(&format!("check-provider.{name}"), json!({}));
        assert_eq!(reply["error"]["code"], -32602, "{reply}");
        assert_eq!(
            reply["error"]["data"]["diagnostics"][0]["ruleId"], "ACC-001",
            "{reply}"
        );
    }
    let result = invoke("check-provider.health.v1", json!({}));
    assert_eq!(result["structuredContent"]["healthy"], true, "{result}");
    assert_eq!(f.runner.running_count(), 0);
}

#[test]
fn failure_has_safe_cause() {
    let f = Fixture::with_program(None, HOSTS, "/fixture/unsupported", Variant::Kit);
    let a = f.reservation();
    let p = f.runner.attach_provider(a.clone(), f.admission()).unwrap();
    let r = p.call(&a, Start, None);
    assert_eq!(r.record["data"]["outcome"], "failed");
    let reason = r.record["data"]["reason"]
        .as_str()
        .expect("missing rule and remedy");
    assert!(reason.contains("INST-003") && reason.contains("Check the selected program"));
    assert!(!r.record.to_string().contains("/fixture/unsupported"));
}
