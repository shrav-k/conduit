use sha2::{Digest, Sha256};
use std::{fs, io::Read, process::Command};
#[test]
fn deterministic_host_archive_metadata_and_digest() {
    for document in include_str!("../contracts.yaml").split("\n---\n") {
        if !document.contains("kind: Type\n") {
            continue;
        }
        assert!(document.contains(
            "  machine: {kinds: [computer, container-host], platforms: [darwin/arm64, linux/amd64, linux/arm64]}\n"
        ));
        if document.contains("  family: Resource\n") && document.contains("  offers:") {
            if document.contains("core#secret.v1") {
                assert!(!document.contains("  protocols:"));
            } else if document.contains("  signIn:") {
                assert!(document.contains("  protocols: {mcp: {}, filesystem: {}}\n"));
            } else {
                assert!(document.contains("  protocols: {mcp: {}}\n"));
            }
        }
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let pack = || {
        let o = Command::new(env!("CARGO_BIN_EXE_package"))
            .output()
            .unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap().trim().to_string()
    };
    let first = pack();
    let (path, hash) = first.rsplit_once('#').unwrap();
    let bytes = fs::read(path).unwrap();
    assert_eq!(format!("{:x}", Sha256::digest(&bytes)), hash);
    assert_eq!(
        fs::read_to_string(format!("{path}.sha256")).unwrap(),
        format!("{hash}\n")
    );
    assert_eq!(pack(), first);
    assert_eq!(fs::read(path).unwrap(), bytes);
    assert_eq!(&bytes[4..8], &[0; 4]);
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(bytes.as_slice()));
    let mut names = Vec::new();
    for e in tar.entries().unwrap() {
        let mut e = e.unwrap();
        let name = e.path().unwrap().display().to_string();
        let h = e.header();
        assert!(h.as_ustar().is_some());
        assert_eq!(h.uid().unwrap(), 0);
        assert_eq!(h.gid().unwrap(), 0);
        assert_eq!(h.mtime().unwrap(), 0);
        assert_eq!(
            h.mode().unwrap(),
            if name.starts_with("bin/") {
                0o755
            } else {
                0o644
            }
        );
        let mut content = Vec::new();
        e.read_to_end(&mut content).unwrap();
        if name == "bin/agent-codex" {
            let release = std::path::Path::new(env!("CARGO_BIN_EXE_agent-codex"))
                .parent()
                .unwrap()
                .parent()
                .unwrap()
                .join("release");
            assert!(content == fs::read(release.join("agent-codex")).unwrap());
            assert!(content != fs::read(env!("CARGO_BIN_EXE_scripted-worker")).unwrap());
        }
        if name.ends_with(".yaml") {
            assert_eq!(content, fs::read(root.join(&name)).unwrap());
        }
        names.push(name);
    }
    assert_eq!(
        names,
        vec![
            format!("bin/{}", agent_adapter::WRAPPER),
            "conduit.yaml".into(),
            "contracts.yaml".into()
        ]
    );
}

const MANIFEST: &str = include_str!("../conduit.yaml");
const CONTRACTS: &str = include_str!("../contracts.yaml");
const AGENT: &str = "example.org/conduit/agent";

fn type_document(name: &str) -> &'static str {
    CONTRACTS
        .split("\n---\n")
        .find(|doc| doc.lines().any(|l| l == format!("  name: {name}")))
        .unwrap()
}

fn items() -> (&'static str, &'static str) {
    let implementations = MANIFEST.split_once("\nimplementations:\n").unwrap().1;
    let names: Vec<_> = implementations
        .lines()
        .filter(|line| line.starts_with("  ") && !line.starts_with("   "))
        .collect();
    assert_eq!(names, ["  worker:", "  login:"]);
    implementations
        .strip_prefix("  worker:\n")
        .unwrap()
        .split_once("  login:\n")
        .unwrap()
}

fn check_item(item: &str, tools: &[(&str, &str)], attributed: bool) {
    let implements = item
        .strip_prefix("    implements:\n")
        .unwrap()
        .split_once("    command:")
        .unwrap()
        .0;
    let (settings, mappings) = item.split_once("    tools:\n").unwrap();
    assert_eq!(
        settings
            .lines()
            .filter(|line| line.starts_with("    plain:"))
            .collect::<Vec<_>>(),
        ["    plain: true"]
    );
    let attribution: Vec<_> = settings
        .lines()
        .filter(|line| line.starts_with("    attributed:"))
        .collect();
    if attributed {
        assert_eq!(
            attribution,
            ["    attributed: ['example.org/conduit/agent#turn.v1']"]
        );
    } else {
        assert!(attribution.is_empty());
    }
    let mut operations = String::new();
    let mut expected = String::new();
    for (operation, tool) in tools {
        operations.push_str(&format!("    - '{operation}'\n"));
        expected.push_str(&format!("      '{operation}': {tool}\n"));
    }
    assert_eq!(implements, operations);
    assert_eq!(mappings, expected);
}

#[test]
fn no_item_maps_the_isolation_variable() {
    assert!(!MANIFEST.contains("CONDUIT_ISOLATION"));
}

#[test]
fn codex_v1_keeps_its_shape() {
    let worker = type_document("codex.v1");
    for expected in [
        "  family: Agent\n",
        "  login: model-login\n",
        "  guard: {loginTypes: ['#codex-login.v1']}\n",
        "required: [directory, turnDeadlineSeconds, effort, accountServices, model, instructions, outputSchema]",
        "  records: {inputs: false, outputs: false}",
        "  offers: ['example.org/conduit/agent#conversation.v1', 'example.org/conduit/agent#history-reading.v1']",
    ] {
        assert!(worker.contains(expected), "missing {expected}");
    }
    assert!(!worker.contains("  signIn:") && !worker.contains("      account:"));
    for (field, limit) in [("instructions", 21_841), ("outputSchema", 32_762)] {
        assert!(worker.contains(&format!("      {field}: {{type: [string, 'null'], minLength: 1, maxLength: {limit}, default: null}}\n")));
    }
    let requires = worker
        .split_once("  requires:\n")
        .unwrap()
        .1
        .split_once("  implementation:\n")
        .unwrap()
        .0;
    assert_eq!(
        requires,
        concat!(
            "  - 'github.com/shrav-k/conduit/core#setup-hook.v1'\n",
            "  - 'github.com/shrav-k/conduit/core#retire-hook.v1'\n"
        )
    );
    let (item, _) = items();
    let tools = [
        ("example.org/conduit/agent#turn.v1", "turn"),
        (
            "example.org/conduit/agent#new-conversation.v1",
            "new-conversation",
        ),
        ("github.com/shrav-k/conduit/core#setup-hook.v1", "setup"),
        ("github.com/shrav-k/conduit/core#retire-hook.v1", "retire"),
        ("example.org/conduit/agent#history.v1", "history"),
    ];
    check_item(item, &tools, true);
    for (op, _) in tools {
        assert!(worker.contains(&format!("    '{op}': '#worker'\n")));
    }
    assert!(item.contains("command: [bin/agent-codex, --shared-login, --history]\n"));
    assert!(!item.contains("AGENT_LOGIN_DIRECTORY:"));
    assert!(item.contains("AGENT_INSTRUCTIONS: /instructions\n"));
    assert!(item.contains("AGENT_OUTPUT_SCHEMA: /outputSchema\n"));
}

#[test]
fn codex_login_v1_keeps_its_shape() {
    let login = type_document("codex-login.v1");
    assert!(login.contains("  family: Resource\n"));
    assert!(login.contains("  protocols: {mcp: {}, filesystem: {}}\n"));
    assert!(login.contains("    required: [modelAccount, path, guard]"));
    for required in [
        "  guard: {levers: /guard, control: '#set-guard.v1'}",
        "  controls: ['#set-guard.v1']",
        "  offers: ['#login-guard.v1']",
        "billing: {enum: [included]}",
        "paidUsage: {enum: [refuse]}",
        "whenUnknown: {enum: [hold]}",
        "    '#set-guard.v1': '#login'",
    ] {
        assert!(login.contains(required), "missing {required}");
    }
    assert!(type_document("set-guard.v1").contains("  changes: {levers: /guard}"));
    assert!(type_document("login-guard.v1").contains("  operations: ['#set-guard.v1']"));
    assert!(login.contains(
        "      path: {type: string, const: '.', default: '.'}\n      modelAccount: {type: string}\n"
    ));
    assert!(login.contains("  signIn:\n    modelAccount: /modelAccount\n"));
    assert!(login.contains("  records: {inputs: false, outputs: false}"));
    for hook in ["sign-in", "model-account", "sign-out", "retire", "guard"] {
        let operation = format!("'github.com/shrav-k/conduit/core#{hook}-hook.v1'");
        assert!(login.contains(&format!("  - {operation}\n")));
        assert!(login.contains(&format!("    {operation}: '#login'\n")));
    }
    let (_, item) = items();
    assert!(item.contains("      LOGIN_PATH: /path\n"));
    assert!(item.contains("command: [bin/agent-codex, --login-resource, --guard]\n"));
    assert!(item.contains("    keyed: ['github.com/shrav-k/conduit/core#sign-in-hook.v1']\n"));
    check_item(
        item,
        &[
            ("github.com/shrav-k/conduit/core#sign-in-hook.v1", "sign-in"),
            (
                "github.com/shrav-k/conduit/core#model-account-hook.v1",
                "account",
            ),
            (
                "github.com/shrav-k/conduit/core#sign-out-hook.v1",
                "sign-out",
            ),
            ("github.com/shrav-k/conduit/core#retire-hook.v1", "retire"),
            ("github.com/shrav-k/conduit/core#guard-hook.v1", "guard"),
            ("#set-guard.v1", "set-guard"),
        ],
        false,
    );
}

#[test]
fn the_package_pins_the_agent_contracts() {
    assert!(MANIFEST.contains("packages:\n  example.org/conduit/agent:\n    version: 0.1.0\n    digest: sha256:f4fdcc7b471f45c431a4037959022f4673a9f07ff71fbc9d3739dae9c7bf5a66\nexports:\n- codex.v1\n- codex-login.v1\n- set-guard.v1\n- login-guard.v1\nimplementations:\n"));
    assert_eq!(CONTRACTS.split("\n---\n").count(), 4);
    let operations = ["turn.v1", "new-conversation.v1", "history.v1"];
    let capabilities = ["conversation.v1", "history-reading.v1"];
    for source in [MANIFEST, CONTRACTS] {
        for name in source.split(&format!("{AGENT}#")).skip(1) {
            let name = name.split('\'').next().unwrap();
            assert!(
                operations.contains(&name) || capabilities.contains(&name),
                "unexpected agent reference {name}"
            );
        }
    }
}

#[test]
fn history_documents_the_boundary_between_turn_text_and_events() {
    let source = "README";
    let text = include_str!("../README.md");
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        text.contains("message and final text as written"),
        "{source} must state that turn text is kept as written"
    );
    assert!(
        text.contains("even when the client stream carries them"),
        "{source} must state that excluded events are discarded"
    );
}

#[test]
fn history_readme_uses_sectioned_conduit_forms() {
    let readme = include_str!("../README.md");
    assert!(
        !readme.contains("reader: {from: example.org/conduit/agent#history}"),
        "a sectioned Agent does not accept a reader key"
    );
    assert!(readme.contains("operator: {from: example.org/conduit/agent#history}"));
    let standalone =
        "\nconduits:\n  codex-worker-history:\n    from: example.org/conduit/agent#history\n";
    let (_, example) = readme
        .split_once(standalone)
        .expect("standalone history grant");
    assert!(example.starts_with(concat!(
        "    consumer: {kind: Interface, name: root}\n",
        "    target: {kind: Agent, name: codex-worker}\n",
        "    as: codex-worker-history\n",
    )));
}

#[test]
fn history_documents_configuration_and_retirement_refusals() {
    let (codex_v1, _) = include_str!("../contracts.yaml")
        .split_once("\n  name: codex.v1\n")
        .unwrap()
        .1
        .split_once("\nspec:\n")
        .unwrap();
    let readme = include_str!("../README.md");
    for (source, text) in [("Type", codex_v1), ("README", readme)] {
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(
            text.contains("Configuration refusals, including the home and login-directory checks,"),
            "{source} must name home checks as configuration refusals"
        );
        assert!(text.contains("turns after the retire hook leave no entry"));
    }
}
