//! The package's shape, without Docker: the create body whole, the identity archive, the labels,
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
use std::{collections::BTreeMap, ffi::OsString, io::Read, path::Path, sync::Arc, time::Duration};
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
        controller_url: support::CONTROLLER_URL,
        provider: PROVIDER,
        object: OBJECT,
        volume: "run-volume",
    });
    let body = serde_json::to_value(body).unwrap();
    assert_eq!(
        body,
        json!({
            "Image": IMAGE,
            "Entrypoint": [],
            "Cmd": ["/bin/cat"],
            "User": "10001:10001",
            "WorkingDir": "/tmp",
            "Env": [
                "VISIBLE=ordinary",
                "CONDUIT_URL=https://controller.test/mcp",
                "CONDUIT_IDENTITY_DIR=/conduit/identity"
            ],
            "OpenStdin": true,
            "StdinOnce": true,
            "AttachStdin": true,
            "AttachStdout": true,
            "AttachStderr": true,
            "Tty": false,
            "Labels": {"conduit.provider": PROVIDER, "conduit.object": OBJECT},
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
                "Mounts": [
                    {"Type": "volume", "Source": "run-volume", "Target": "/conduit", "ReadOnly": false}
                ]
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
    assert_eq!(host["Mounts"].as_array().unwrap().len(), 1);
    assert_eq!(host["Mounts"][0]["Type"], "volume");
}

#[test]
fn the_identity_archive_is_one_private_folder_of_private_files() {
    let files: BTreeMap<String, String> = runtime_provider_kit::schemas::identity_file_names()
        .into_iter()
        .map(|name| (name.to_owned(), format!("synthetic {name}\n")))
        .collect();
    assert_eq!(files.len(), 6);
    let bytes = shape::identity_archive(&files).unwrap();
    let mut archive = tar::Archive::new(bytes.as_slice());
    let mut seen = Vec::new();
    for entry in archive.entries().unwrap() {
        let mut entry = entry.unwrap();
        let name = entry.path().unwrap().display().to_string();
        let header = entry.header();
        assert!(header.as_ustar().is_some());
        assert_eq!(header.uid().unwrap(), 10001, "{name}");
        assert_eq!(header.gid().unwrap(), 10001, "{name}");
        assert_eq!(header.mtime().unwrap(), 0, "{name}");
        if name == "identity/" {
            assert!(header.entry_type().is_dir());
            assert_eq!(header.mode().unwrap(), 0o700);
        } else {
            assert!(header.entry_type().is_file());
            assert_eq!(header.mode().unwrap(), 0o600, "{name}");
            let mut contents = String::new();
            entry.read_to_string(&mut contents).unwrap();
            let file = name.strip_prefix("identity/").unwrap();
            assert_eq!(contents, files[file], "{name}");
        }
        seen.push(name);
    }
    let mut expected = vec!["identity/".to_owned()];
    expected.extend(files.keys().map(|name| format!("identity/{name}")));
    assert_eq!(seen, expected);
    let outside = BTreeMap::from([("../escape".to_owned(), "x".to_owned())]);
    assert!(shape::identity_archive(&outside).is_err());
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
    let labels = shape::labels(&label, OBJECT);
    assert_eq!(labels.len(), 2);
    assert_eq!(labels["conduit.provider"], label);
    assert_eq!(labels["conduit.object"], OBJECT);
    assert_eq!(
        shape::volume_request(&label, OBJECT).labels.unwrap(),
        labels
    );
    let filter = shape::label_filter(&label, Some(OBJECT));
    assert_eq!(
        filter["label"],
        [
            format!("conduit.provider={label}"),
            format!("conduit.object={OBJECT}")
        ]
    );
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
fn the_declaration_runs_command_items_on_this_hostname_only() {
    let home = tempfile::tempdir().unwrap();
    let declaration = backend(home.path()).declaration();
    assert!(declaration.registry_types.is_empty());
    assert!(declaration.transports.is_empty());
    assert!(declaration.command);
    assert!(!declaration.packaged_programs);
    assert_eq!(declaration.machines.len(), 1);
    let hostname = local_hostname().unwrap();
    assert_eq!(
        declaration.machines[0].hostname.as_deref(),
        Some(hostname.as_str())
    );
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
    assert!(!declaration.supports(&command, &elsewhere));
    let package = json!({"package":{"registryType":"oci","transport":{"type":"stdio"}}});
    assert!(!declaration.supports(&package, &here));
    assert!(!declaration.supports_packaged_programs(&here));
}

fn record(object: &str, hostname: &str, state: RunState) -> RunRecord {
    RunRecord {
        object: object.into(),
        context: CallContext {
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
                r.context.machine.hostname.clone(),
                r.state,
                r.owed_stop,
            )
        })
        .collect()
}

#[tokio::test]
async fn the_ledger_upserts_by_object_and_hostname_and_reloads() {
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
    let form = Unavailable::because(reasons::IMAGE_FORM);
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
fn docker_is_a_runtime_provider_for_an_arm64_mac() {
    let contract = documents("contracts.yaml");
    assert_eq!(contract["kind"], "Type");
    assert_eq!(contract["metadata"]["name"], "docker.v1");
    let spec = &contract["spec"];
    // CTR-016 permits one provider capability and forbids even an empty protocols map.
    assert_eq!(spec["family"], "Resource");
    assert_eq!(
        spec["offers"],
        json!([format!("{}#runtime-provider.v1", names::CORE_PACKAGE)])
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
