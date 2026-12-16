//! The package's shape, without Docker: the create body whole, the identity frame, the labels,
//! the states, the declaration, the ledger, the settings and the Type's schema.
mod support;
use bollard::models::ContainerSummaryStateEnum as S;
use docker::{
    DEFAULT_MAX_LIFETIME, DockerBackend, LEDGER_FILE, Ledger, MAX_LIFETIME_VARIABLE, PROGRAM,
    SOCKET_VARIABLE, Settings, image_reference, local_hostname, provider_label, reasons,
    shape::{self, BodyInput},
};
use runtime_provider_kit::{
    CallContext, Machine, RunRecord, RunState, RuntimeBackend, StateStore, Unavailable, names,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, ffi::OsString, path::Path, sync::Arc, time::Duration};
use support::{IMAGE, OBJECT};

const PROVIDER: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

#[test]
fn the_create_body_is_the_one_closed_shape() {
    let environment = BTreeMap::from([("VISIBLE".to_owned(), "ordinary".to_owned())]);
    let command = ["/bin/cat".to_owned()];
    let body = shape::create_body(&BodyInput {
        image: IMAGE,
        command: &command,
        environment: &environment,
        context: &record(OBJECT, "guest", RunState::Running).context,
        provider: PROVIDER,
        object: OBJECT,
    });
    let body = serde_json::to_value(body).unwrap();
    assert_eq!(
        body,
        json!({
            "Image": IMAGE,
            "Entrypoint": ["/usr/bin/python3","-I","-S","-c",shape::BOOTSTRAP],
            "Cmd": ["/bin/cat"],
            "User": "10001:10001",
            "WorkingDir": "/tmp",
            "Env": [
                "VISIBLE=ordinary",
                "CONDUIT_HOME=/tmp/home","CONDUIT_ISOLATION=container",
                "CONDUIT_IDENTITY_DIR=/tmp/identity"
            ],
            "OpenStdin": true,
            "StdinOnce": true,
            "AttachStdin": true,
            "AttachStdout": true,
            "AttachStderr": true,
            "Tty": false,
            "Labels": {"conduit.provider": PROVIDER, "conduit.object": OBJECT,"conduit.instance":format!("{OBJECT}-guest"),"conduit.owner":"p","conduit.machine":"guest"},
            "HostConfig": {
                "ReadonlyRootfs": true,
                "Tmpfs": {"/tmp": "rw,noexec,nosuid,nodev,size=16m"},
                "CapDrop": ["ALL"],
                "SecurityOpt": ["no-new-privileges"],
                "NetworkMode": "none",
                "PidsLimit": 64,
                "Memory": 268435456,
                "NanoCpus": 1000000000,
                "RestartPolicy": {"Name": "no"},
                "AutoRemove": false,
                "LogConfig": {"Type": "none"},
            }
        })
    );
    let host = &body["HostConfig"];
    for absent in [
        "Binds",
        "Privileged",
        "Devices",
        "ExtraHosts",
        "PortBindings",
    ] {
        assert!(host.get(absent).is_none(), "{absent} is in the body");
    }
    assert!(host.get("Mounts").is_none());
    assert!(!body.to_string().contains("CONDUIT_URL"));
}

#[test]
fn bootstrap_rejects_partial_oversized_duplicate_or_wrong_files_and_preserves_the_stream() {
    use std::{
        io::Write,
        process::{Command, Stdio},
    };
    let good = serde_json::to_vec(&support::identity()["workload"]).unwrap();
    let frame =
        |payload: &[u8]| [(payload.len() as u32).to_be_bytes().as_slice(), payload].concat();
    let duplicate =
        br#"{"token":"a","token":"b","ca.crt":"c","jwks.json":"d","controller-id":"e"}"#;
    let extra = br#"{"token":"a","tls.key":"b","ca.crt":"c","controller-id":"e"}"#;
    for bytes in [
        vec![0],
        vec![255; 4],
        frame(duplicate),
        frame(br#"[["token","a"],["ca.crt","b"],["jwks.json","c"],["controller-id","d"]]"#),
        frame(extra),
        frame(b"{"),
        frame(&good)[..good.len()].to_vec(),
        frame(br#"{"ca.crt":"a","token":"","jwks.json":"b","controller-id":"c"}"#),
        frame(&good),
    ] {
        let home = tempfile::tempdir().unwrap();
        let directory = home.path().join("identity");
        let mut child = Command::new("python3")
            .env_clear()
            .env("CONDUIT_IDENTITY_DIR", &directory)
            .env("CONDUIT_HOME", home.path().join("home"))
            .args(["-I", "-S", "-c", shape::BOOTSTRAP, "/bin/cat"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let valid = bytes == frame(&good);
        let mut input = child.stdin.take().unwrap();
        input.write_all(&bytes).unwrap();
        if valid {
            input.write_all(b"next line\n").unwrap();
        }
        drop(input);
        let out = child.wait_with_output().unwrap();
        assert!(out.stderr.is_empty() && out.status.success() == valid);
        if valid {
            use std::os::unix::fs::PermissionsExt;
            assert!(out.stdout == b"OKnext line\n");
            assert_eq!(
                directory.metadata().unwrap().permissions().mode() & 0o777,
                0o700
            );
            assert_eq!(directory.read_dir().unwrap().count(), 4);
            for n in runtime_provider_kit::schemas::identity_file_names() {
                let path = directory.join(n);
                assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o600);
                assert!(
                    std::fs::read_to_string(path).unwrap() == support::identity()["workload"][n]
                );
            }
        } else {
            assert!(out.stdout.is_empty() && !directory.exists());
        }
    }
}

#[test]
fn the_labels_name_the_provider_by_its_home_hash_and_the_object() {
    let home = Path::new("/a/provider/home");
    let label = provider_label(home);
    let expected: String = Sha256::digest(b"/a/provider/home")
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    assert_eq!(label, expected);
    assert_eq!(label.len(), 64);
    assert!(!label.contains('/'));
    let context = record(OBJECT, "guest", RunState::Running).context;
    let labels = shape::labels(&label, OBJECT, &context);
    assert_eq!(labels.len(), 5);
    assert_eq!(labels["conduit.provider"], label);
    assert_eq!(labels["conduit.object"], OBJECT);
    let filter = shape::label_filter(&label, Some((OBJECT, &context)));
    assert_eq!(filter["label"].len(), 5);
    for (key, value) in labels {
        assert!(filter["label"].contains(&format!("{key}={value}")));
    }
    assert_eq!(
        shape::label_filter(&label, None)["label"],
        [format!("conduit.provider={label}")]
    );
}

#[test]
fn each_docker_state_reads_as_the_kits_state() {
    assert_eq!(shape::run_state(&[]), RunState::Stopped);
    for state in [S::EXITED, S::DEAD] {
        assert_eq!(shape::run_state(&[Some(state)]), RunState::Stopped);
    }
    for state in [
        S::CREATED,
        S::RUNNING,
        S::PAUSED,
        S::RESTARTING,
        S::REMOVING,
        S::STOPPING,
    ] {
        assert_eq!(shape::run_state(&[Some(state)]), RunState::Running);
        assert_eq!(
            shape::run_state(&[Some(S::EXITED), Some(state)]),
            RunState::Running
        );
    }
    for state in [Some(S::EMPTY), Some(S::STOPPED), None] {
        assert_eq!(shape::run_state(&[state]), RunState::Unknown);
        assert_eq!(
            shape::run_state(&[Some(S::RUNNING), state]),
            RunState::Unknown
        );
    }
}

fn backend(home: &Path) -> DockerBackend {
    let ledger = Arc::new(Ledger::open(home).unwrap());
    DockerBackend::new(
        &support::settings(home, Path::new("/absent/docker.sock")),
        ledger,
    )
    .unwrap()
}

#[test]
fn the_declaration_runs_command_items_by_machine_id() {
    let home = tempfile::tempdir().unwrap();
    let declaration = backend(home.path()).declaration();
    assert!(declaration.registry_types.is_empty());
    assert!(declaration.transports.is_empty());
    assert!(declaration.command);
    assert!(!declaration.packaged_programs);
    assert_eq!(declaration.machines.len(), 1);
    let hostname = local_hostname().unwrap();
    assert!(declaration.machines[0].hostname.is_none());
    assert_eq!(hostname, hostname.trim().to_lowercase());
    assert!(declaration.machines[0].labels.is_empty());
    let here = Machine {
        hostname: hostname.clone(),
        labels: BTreeMap::from([("any".to_owned(), "label".to_owned())]),
    };
    let elsewhere = Machine {
        hostname: format!("not-{hostname}"),
        labels: BTreeMap::new(),
    };
    let command = json!({"command":["/bin/cat"]});
    assert!(declaration.supports(&command, &here));
    assert!(declaration.supports(&command, &elsewhere));
    let package = json!({"package":{"registryType":"oci","transport":{"type":"stdio"}}});
    assert!(!declaration.supports(&package, &here));
    assert!(!declaration.supports_packaged_programs(&here));
}

fn record(object: &str, hostname: &str, state: RunState) -> RunRecord {
    RunRecord {
        object: object.into(),
        context: CallContext {
            provider: "p".into(),
            instance: format!("{object}-{hostname}"),
            machine_id: hostname.into(),
            runtime_identity: support::RUNTIME.into(),
            config: support::config(IMAGE),
            revision: "r1".into(),
            machine: Machine {
                hostname: hostname.into(),
                labels: BTreeMap::new(),
            },
        },
        state,
        owed_stop: state == RunState::Unknown,
    }
}

fn summary(records: &[RunRecord]) -> Vec<(String, String, RunState, bool)> {
    records
        .iter()
        .map(|r| {
            (
                r.object.clone(),
                r.context.machine_id.clone(),
                r.state,
                r.owed_stop,
            )
        })
        .collect()
}

#[tokio::test]
async fn ledger_preserves_debt_on_conflict_or_missing_runtime_identity() {
    let home = tempfile::tempdir().unwrap();
    let path = home.path().join(LEDGER_FILE);
    let ledger = Ledger::open(home.path()).unwrap();
    let original = record(OBJECT, "here", RunState::Unknown);
    ledger.save(&original).await.unwrap();
    let before = std::fs::read(&path).unwrap();
    let mut other = original.clone();
    other.context.runtime_identity = "other-runtime".into();
    other.owed_stop = false;
    other.state = RunState::Stopped;
    assert!(ledger.save(&other).await.is_err());
    assert_eq!(std::fs::read(&path).unwrap(), before);

    // pc4_read_the_prior_ledger. Preserve even the bytes needed by the previous provider.
    let mut old = json!([original]);
    old[0]["context"]
        .as_object_mut()
        .unwrap()
        .remove("runtime_identity");
    let old = serde_json::to_vec(&old).unwrap();
    std::fs::write(&path, &old).unwrap();
    let error = Ledger::open(home.path()).err().unwrap();
    for detail in [
        "runtime_identity",
        "MCH-026",
        "previous provider",
        "reconcile",
    ] {
        assert!(error.contains(detail));
    }
    assert!(ledger.save(&other).await.is_err());
    assert_eq!(std::fs::read(path).unwrap(), old);
}

#[tokio::test]
async fn the_ledger_upserts_by_instance_and_reloads() {
    let home = tempfile::tempdir().unwrap();
    let ledger = Ledger::open(home.path()).unwrap();
    assert!(ledger.load().await.unwrap().is_empty());
    let other = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
    ledger
        .save(&record(OBJECT, "here", RunState::Running))
        .await
        .unwrap();
    ledger
        .save(&record(other, "here", RunState::Running))
        .await
        .unwrap();
    ledger
        .save(&record(OBJECT, "there", RunState::Unknown))
        .await
        .unwrap();
    ledger
        .save(&record(OBJECT, "here", RunState::Stopped))
        .await
        .unwrap();
    let expected = vec![
        (
            other.to_owned(),
            "here".to_owned(),
            RunState::Running,
            false,
        ),
        (
            OBJECT.to_owned(),
            "there".to_owned(),
            RunState::Unknown,
            true,
        ),
        (
            OBJECT.to_owned(),
            "here".to_owned(),
            RunState::Stopped,
            false,
        ),
    ];
    assert_eq!(summary(&ledger.load().await.unwrap()), expected);
    let reopened = Ledger::open(home.path()).unwrap();
    assert_eq!(summary(&reopened.load().await.unwrap()), expected);
    let names: Vec<_> = std::fs::read_dir(home.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(names, [LEDGER_FILE]);
    std::fs::write(home.path().join(LEDGER_FILE), "not a ledger").unwrap();
    let refusal = Ledger::open(home.path()).err().unwrap();
    assert_eq!(
        refusal,
        "the docker provider cannot read its ledger docker-ledger.json in CONDUIT_HOME"
    );
}

fn variables(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<OsString> {
    let pairs: BTreeMap<String, OsString> = pairs
        .iter()
        .map(|(name, value)| (name.to_string(), OsString::from(value)))
        .collect();
    move |name| pairs.get(name).cloned()
}

#[test]
fn the_settings_refuse_a_relative_socket_and_a_lifetime_out_of_range() {
    let home = (names::STATE_DIR_VARIABLE, "/provider/home");
    let socket = (SOCKET_VARIABLE, "/docker.sock");
    let refusal = |pairs: &[(&str, &str)]| Settings::from_variables(variables(pairs)).err();
    assert_eq!(
        refusal(&[socket]).unwrap(),
        "the docker provider needs CONDUIT_HOME, its state directory (INST-009), to start"
    );
    assert_eq!(
        refusal(&[home]).unwrap(),
        "the docker provider needs DOCKER_PROVIDER_SOCKET, the setting `socket`, to start"
    );
    assert_eq!(
        refusal(&[home, (SOCKET_VARIABLE, "docker.sock")]).unwrap(),
        "the docker provider needs DOCKER_PROVIDER_SOCKET, the setting `socket`, to be an absolute path"
    );
    for lifetime in ["0", "2147483648", "-1", "1.5", "an hour"] {
        assert_eq!(
            refusal(&[home, socket, (MAX_LIFETIME_VARIABLE, lifetime)]).unwrap(),
            "the docker provider needs DOCKER_PROVIDER_MAX_LIFETIME, the setting `maxLifetime`, \
             to be whole seconds from 1 to 2147483647"
        );
    }
    let settings = Settings::from_variables(variables(&[home, socket])).unwrap();
    assert_eq!(settings.home, Path::new("/provider/home"));
    assert_eq!(settings.socket, Path::new("/docker.sock"));
    assert_eq!(
        settings.max_lifetime,
        Duration::from_secs(DEFAULT_MAX_LIFETIME)
    );
    let settings = Settings::from_variables(variables(&[
        home,
        socket,
        (MAX_LIFETIME_VARIABLE, "2147483647"),
    ]))
    .unwrap();
    assert_eq!(settings.max_lifetime, Duration::from_secs(2147483647));
}

#[test]
fn an_image_is_taken_only_by_its_digest() {
    let form = Unavailable::diagnostic(reasons::IMAGE_FORM);
    for image in [
        "rust:1.97.1-bookworm",
        "rust@sha256:0e2b",
        &format!("rust@sha256:{}", "A".repeat(64)),
        &format!("rust@sha512:{}", "0".repeat(64)),
        &format!("@sha256:{}", "0".repeat(64)),
        &format!("ru st@sha256:{}", "0".repeat(64)),
    ] {
        assert!(image_reference(&json!({"image":image})) == Err(form.clone()));
    }
    assert!(image_reference(&json!({})) == Err(form));
    assert_eq!(
        image_reference(&json!({"image":IMAGE})).ok().unwrap(),
        IMAGE
    );
    let registry = format!("registry.example:5000/team/tool@sha256:{}", "f".repeat(64));
    assert_eq!(
        image_reference(&json!({"image":registry})).ok().unwrap(),
        registry
    );
}

fn documents(path: &str) -> Value {
    let text = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(path)).unwrap();
    serde_yaml::from_str(&text).unwrap()
}

#[test]
fn docker_is_a_machine_provider_for_an_arm64_mac() {
    let contract = documents("contracts.yaml");
    assert_eq!(contract["kind"], "Type");
    assert_eq!(contract["metadata"]["name"], "docker.v1");
    let spec = &contract["spec"];
    // CTR-016 permits one provider capability and forbids even an empty protocols map.
    assert_eq!(spec["family"], "Resource");
    assert_eq!(
        spec["offers"],
        json!([format!("{}#machine-provider.v1", names::CORE_PACKAGE)])
    );
    assert!(spec.get("protocols").is_none());
    // CTR-017 and MAN-013: the packer ships one executable for this pair.
    assert_eq!(
        spec["machine"],
        json!({"kinds": ["computer"], "platforms": ["darwin/arm64"]})
    );
}

#[test]
fn the_types_schema_refuses_what_the_program_refuses() {
    let contracts = documents("contracts.yaml");
    let schema = jsonschema::options()
        .with_draft(jsonschema::Draft::Draft202012)
        .build(&contracts["spec"]["schema"])
        .unwrap();
    let valid = json!({"socket":"/docker.sock","image":IMAGE,"maxLifetime":600});
    assert!(schema.is_valid(&valid));
    for invalid in [
        json!({"socket":"docker.sock","image":IMAGE,"maxLifetime":600}),
        json!({"socket":"/docker.sock","image":"rust:1.97.1-bookworm","maxLifetime":600}),
        json!({"socket":"/docker.sock","image":IMAGE,"maxLifetime":0}),
        json!({"socket":"/docker.sock","image":IMAGE,"maxLifetime":2147483648_u64}),
        json!({"socket":"/docker.sock","image":IMAGE,"maxLifetime":600,"other":true}),
        json!({"image":IMAGE,"maxLifetime":600}),
    ] {
        assert!(!schema.is_valid(&invalid), "{invalid}");
    }
    for image in [
        IMAGE.to_owned(),
        format!("rust@sha256:{}", "A".repeat(64)),
        format!("ru st@sha256:{}", "0".repeat(64)),
        format!("-rust@sha256:{}", "0".repeat(64)),
    ] {
        let config = json!({"socket":"/docker.sock","image":image,"maxLifetime":600});
        assert_eq!(
            schema.is_valid(&config),
            image_reference(&config).is_ok(),
            "the schema and the program disagree on an image"
        );
    }
    // Each variable binds a required place (MAN-017); the controller fills `maxLifetime`'s
    // default before it validates (SCH-009), so a document may leave it out.
    assert_eq!(
        contracts["spec"]["schema"]["required"],
        json!(["socket", "image", "maxLifetime"])
    );
    assert_eq!(
        contracts["spec"]["schema"]["properties"]["maxLifetime"]["default"],
        DEFAULT_MAX_LIFETIME
    );
    let manifest = documents("conduit.yaml");
    let provider = &manifest["implementations"]["provider"];
    assert_eq!(provider["command"], json!([format!("bin/{PROGRAM}")]));
    assert_eq!(
        provider["environment"],
        json!({SOCKET_VARIABLE:"/socket", MAX_LIFETIME_VARIABLE:"/maxLifetime"})
    );
    assert_eq!(manifest["exports"], json!(["docker.v1"]));
}
