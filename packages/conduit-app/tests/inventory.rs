use conduit_loader::{Names, Specification, Syntax, read_archive_files, read_file, read_text};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

#[path = "inventory/contracts.rs"]
mod contracts;

const COVERAGE: &str = include_str!("fixtures/coverage.tsv");

fn documents(file: &str) -> Vec<Value> {
    read_text(Syntax::Yaml, &fs::read_to_string(file).unwrap())
        .unwrap()
        .iter()
        .map(|node| node.to_json())
        .collect()
}

#[test]
fn interface_package() {
    let root = Path::new("../..");
    let names = read_file(&root.join("spec/names.yaml")).unwrap();
    let names = Names::from_node(&names[0].root).unwrap();
    let mut sources = Vec::new();
    for dir in ["spec/core", "spec/schemas"] {
        for file in yaml_files(dir) {
            sources.extend(read_file(&root.join(dir).join(file)).unwrap());
        }
    }
    let spec = Specification::from_documents(names, &sources).unwrap();
    let files =
        ["conduit.yaml", "contracts.yaml"].map(|name| (name.into(), fs::read(name).unwrap()));
    read_archive_files(&files, &spec).unwrap();
    let manifest = &documents("conduit.yaml")[0];
    let template = &documents("contracts.yaml")[0];
    assert_eq!(manifest["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(manifest["exports"][0], template["metadata"]["name"]);
    assert_eq!(template["kind"], "Interface");
    assert!(template["spec"].get("conduits").is_none());
}

fn yaml_files(dir: &str) -> Vec<String> {
    let mut files: Vec<_> = fs::read_dir(format!("../../{dir}"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|file| file.ends_with(".yaml"))
        .collect();
    files.sort();
    files
}

fn rows(table: &str, count: usize) -> impl Iterator<Item = Vec<&str>> {
    table.lines().skip(1).map(move |line| {
        let fields: Vec<_> = line.split('\t').collect();
        assert_eq!(fields.len(), count, "{line}");
        assert!(fields.iter().all(|s| !s.is_empty()));
        fields
    })
}

#[test]
fn coverage() {
    use conduit_app::Read;
    use conduit_client::{
        Client,
        challenge::Signed,
        join::Reservation,
        operation::*,
        task::{Action, Task, Update},
    };
    // Typed paths are checked as an external consumer, without making a request.
    macro_rules! typed {
        ($($name:literal => $ty:ident),*) => {{
            $(let _ = $ty::prepare;)*
            BTreeMap::from([$(($name,stringify!($ty))),*])
        }};
    }
    let typed = typed!(
        "admit-client.v1"=>AdmitClient,"remove-client.v1"=>RemoveClient,
        "freeze-client.v1"=>FreezeClient,"unfreeze-client.v1"=>UnfreezeClient,
        "freeze-interface.v1"=>FreezeInterface,"list-clients.v1"=>ListClients,
        "change-steward.v1"=>ChangeSteward,"enroll-confirmer.v1"=>EnrollConfirmer,
        "list-confirmers.v1"=>ListConfirmers,"revoke-confirmer.v1"=>RevokeConfirmer,
        "renew-codes.v1"=>RenewCodes,"transfer-root.v1"=>TransferRoot,
        "resume-approval.v1"=>ResumeApproval,"install.v1"=>Install
    );
    assert_eq!(
        typed.keys().copied().collect::<BTreeSet<_>>(),
        TYPED_EXPORTS.iter().copied().collect()
    );
    // Type-check continuation with the original decoder. Never send a request.
    async fn task(
        client: &Client,
        handle: &Task<ClientList>,
    ) -> Result<conduit_client::Reply<Update<ClientList>>, conduit_client::Error> {
        let _cancel = client.cancel(handle);
        client.task(handle, Action::Get).await
    }
    fn owned<T: Send + 'static>() {}
    owned::<conduit_app::Session>();
    owned::<conduit_client::challenge::Pending<ClientList>>();
    owned::<Signed<ClientList>>();
    owned::<Task<ClientList>>();
    owned::<Update<ClientList>>();
    let _ = (
        Reservation::redeem,
        Reservation::prove_client,
        Client::challenge::<ClientList>,
        Signed::<ClientList>::answer,
        Client::evidence,
        Client::secret_read,
        Client::secret_write,
        Client::export,
        task,
        Client::inbox,
        Client::detail,
        Client::lookup,
    );
    let tree = contracts::Contracts::load();
    tree.check(COVERAGE).unwrap_or_else(|e| panic!("{e}"));
    let mut expected = BTreeMap::new();
    for (key, operation) in &tree.operations {
        let (owner, name) = key.split_once('#').unwrap();
        let binding = (owner == tree.core).then(|| typed.get(name)).flatten();
        let source = if binding.is_some() {
            "spec/interface/client-api.yaml".to_owned()
        } else {
            operation.source.clone()
        };
        assert!(
            expected
                .insert(key.clone(), (operation.mode(), source, binding.copied()))
                .is_none()
        );
    }
    assert!(tree.implemented.iter().all(|k| expected.contains_key(k)));
    for name in [
        "join",
        "challenge",
        "answer",
        "evidence",
        "secret-read",
        "secret-write",
        "export",
        "task",
        "inbox",
        "lookup",
        "history",
        "stream",
    ] {
        let file = if matches!(name, "task" | "history" | "stream" | "lookup") {
            "tasks"
        } else {
            "client-api"
        };
        expected.insert(
            format!("/client/{name}"),
            ("", format!("spec/interface/{file}.yaml"), None),
        );
    }
    let mut typed_seen = 0;
    for row in rows(COVERAGE, 16) {
        let key = row[0];
        let (mode, source, binding) = expected
            .remove(key)
            .unwrap_or_else(|| panic!("unrecognized or duplicate row {key}"));
        assert_eq!(source, row[1]);
        if !mode.is_empty() {
            assert_eq!(mode, row[6], "{key}");
        }
        if let Some(binding) = binding {
            typed_seen += 1;
            assert_eq!(row[3], binding);
        }
        let approved = Read::from_operation(key).is_ok();
        assert_eq!(
            approved,
            row[3] == "Descriptor" && row[9] != "withheld",
            "{key}"
        );
        if approved {
            assert_eq!(mode, "read");
        }
        if key.starts_with("/client/") || binding.is_some() {
            assert!(!approved);
            assert_ne!(row[3], "Descriptor");
        }
        assert!(row[11].starts_with("V-36"));
        assert!(
            row[13] == "coverage"
                || include_str!("fixtures/cases.rs").contains(&format!("fn {}(", row[13]))
        );
    }
    assert!(expected.is_empty(), "{expected:?}");
    assert_eq!(typed_seen, typed.len());
}

// Compile the same command table and recognition predicate used by the CLI.
#[allow(dead_code)]
#[path = "../../../conduitd/crates/conduitd/src/help.rs"]
mod help;

#[test]
fn cli_verbs() {
    let cli = include_str!("fixtures/cli.tsv");
    let current: BTreeSet<_> = rows(cli, 4)
        .filter(|r| r[0] == "current")
        .map(|r| r[1])
        .collect();
    let main = include_str!("../../../conduitd/crates/conduitd/src/main.rs");
    assert!(main.contains("if !help::known(&command)"));
    let advertised: BTreeSet<_> = help::COMMANDS.iter().map(|&(name, _, _)| name).collect();
    assert_eq!(advertised.len(), help::COMMANDS.len());
    assert_eq!(current, advertised);
    for name in current {
        assert!(help::known(name), "unrecognized CLI command {name}");
    }
    assert!(!help::known("unknown-command"));
    let daemon = include_str!("../../../conduitd/crates/conduitd/src/daemon.rs");
    let mut seen = BTreeSet::new();
    for row in rows(cli, 4) {
        assert!(seen.insert((row[0], row[1])));
        if row[0] == "daemon" {
            assert!(daemon.contains(&format!("conduitd {} [", row[1])));
        }
        for name in row[2]
            .split(", ")
            .filter(|n| n.ends_with(".v1") || n.starts_with("/client/"))
        {
            assert!(rows(COVERAGE, 16).any(|r| r[0].ends_with(name)));
        }
        assert!(row[3].starts_with("V-36"));
    }
}

#[test]
fn authority_and_routes() {
    let operations = documents("../../spec/core/operations.yaml");
    let operation = |name: &str| {
        operations
            .iter()
            .find(|d| d["kind"] == "Operation" && d["metadata"]["name"] == name)
            .unwrap()
    };
    let core = &documents("../../spec/core/conduit.yaml")[0];
    let core = core["address"].as_str().unwrap();
    let lost = operation("declare-lost.v1");
    assert_eq!(lost["spec"]["reservedToRoot"], true);
    assert!(
        lost["metadata"]["description"]
            .as_str()
            .unwrap()
            .contains("through `management`")
    );
    let mut expected =
        BTreeMap::from([(format!("{core}#declare-lost.v1"), ("management", "root"))]);
    for (hook, enclosing) in [
        ("enroll.v1", "enroll-machine.v1"),
        ("accept-machine.v1", "admit-machine.v1"),
        ("remove-machine.v1", "refuse-machine.v1"),
    ] {
        let description = operation(hook)["metadata"]["description"].as_str().unwrap();
        assert!(description.contains("controller calls"));
        assert!(description.contains(&format!("within root's {enclosing} invocation")));
        assert!(description.contains("never through a Conduit"));
        assert_eq!(operation(enclosing)["spec"]["reservedToRoot"], true);
        expected.insert(format!("{core}#{hook}"), ("provider only", "controller"));
    }
    // LGN-002 (DEC-119): each login Type's guard control is served by the
    // login itself, and a Conduit whose consumer is an Agent and that lists
    // it is never opened, so only an Interface may call it. REV-007: what it
    // changes is the Type's levers.
    for (package, login, implementation) in [
        ("agent-claude-code", "account-home.v2", "#login-v2"),
        ("agent-codex", "codex-login.v1", "#login"),
    ] {
        let provider = &documents(&format!("../{package}/conduit.yaml"))[0];
        let contracts = documents(&format!("../{package}/contracts.yaml"));
        let home = contracts
            .iter()
            .find(|d| d["kind"] == "Type" && d["metadata"]["name"] == login)
            .unwrap();
        let spec = &home["spec"];
        let control = spec["guard"]["control"].as_str().unwrap();
        assert_eq!(control, "#set-guard.v1");
        assert_eq!(spec["family"], "Resource");
        assert_eq!(spec["implementation"][control], implementation);
        let operation = contracts
            .iter()
            .find(|d| {
                d["kind"] == "Operation"
                    && format!("#{}", d["metadata"]["name"].as_str().unwrap()) == control
            })
            .unwrap();
        assert_ne!(operation["spec"]["reservedToRoot"], true, "{package}");
        assert_eq!(
            operation["spec"]["changes"]["levers"], spec["guard"]["levers"],
            "{package}"
        );
        expected.insert(
            format!("{}{control}", provider["address"].as_str().unwrap()),
            ("login Resource", "active Interface"),
        );
    }

    let actual = rows(COVERAGE, 16)
        .filter(|r| expected.contains_key(r[0]))
        .map(|r| (r[0].to_owned(), (r[4], r[5])))
        .collect::<BTreeMap<_, _>>();
    assert_eq!(actual, expected);
}

#[test]
fn instance_provider_calls() {
    let core = &documents("../../spec/core/conduit.yaml")[0];
    let serves = &core["implementations"]["controller"]["implements"];
    let address = core["address"].as_str().unwrap();
    let capabilities = documents("../../spec/core/capabilities.yaml");
    let machine = capabilities
        .iter()
        .find(|d| d["kind"] == "Capability" && d["metadata"]["name"] == "machine-provider.v1")
        .unwrap();
    let description = machine["metadata"]["description"].as_str().unwrap();
    assert!(description.contains("Only the controller invokes these operations"));
    assert!(description.contains("No Conduit lists a provider operation"));

    let provider = &documents("../docker/conduit.yaml")[0];
    let implements = &provider["implementations"]["provider"]["implements"];
    let contracts = documents("../docker/contracts.yaml");
    let docker = &contracts
        .iter()
        .find(|d| d["kind"] == "Type" && d["metadata"]["name"] == "docker.v1")
        .unwrap()["spec"];
    assert_eq!(docker["family"], "Resource");
    let lists = |array: &Value, key: &str| array.as_array().unwrap().iter().any(|v| v == key);
    assert!(lists(
        &docker["offers"],
        &format!("{address}#machine-provider.v1")
    ));

    // Even the read goes to the Machine's provider, never to an Interface form.
    for (name, mode) in [
        ("start-instance.v1", "write"),
        ("inspect-instance.v1", "read"),
        ("stop-instance.v1", "write"),
    ] {
        let key = format!("{address}#{name}");
        assert!(lists(&machine["spec"]["operations"], &key));
        assert!(lists(implements, &key));
        assert_eq!(docker["implementation"][&key], "#provider");
        assert!(!lists(serves, &key));
        let row = rows(COVERAGE, 16).find(|r| r[0] == key).unwrap();
        assert_eq!(
            &row[3..7],
            ["unavailable", "provider only", "controller", mode],
            "{key}"
        );
        assert_eq!(&row[8..11], ["none", "withheld", "none"], "{key}");
        assert!(row[12].contains("IFC-055"), "{key}");
        assert_eq!(
            conduit_app::Read::from_operation(&key),
            Err(conduit_app::Local::Withheld)
        );
        assert!(
            rows(include_str!("fixtures/cli.tsv"), 4).any(|r| r[0] == "no CLI"
                && r[1] == name
                && r[2].contains("IFC-055")
                && r[3] == row[11]),
            "{key}"
        );
    }
}

#[test]
fn cli_comparisons_match_in_both_directions() {
    let manifest = &documents("../../spec/core/conduit.yaml")[0];
    let core = manifest["address"].as_str().unwrap();
    let mut named = BTreeMap::<String, BTreeSet<String>>::new();
    let mut generic = BTreeSet::new();
    for row in rows(include_str!("fixtures/cli.tsv"), 4) {
        let verb = if row[0] == "current" {
            row[1].to_owned()
        } else {
            format!("{} {}", row[0], row[1])
        };
        if row[2] == "coverage.tsv by exact qualified export" {
            generic.insert(verb);
            continue;
        }
        for target in row[2].split(", ") {
            let key = if target.starts_with("/client/") {
                target.to_owned()
            } else if target.ends_with(".v1") {
                format!("{core}#{target}")
            } else {
                continue;
            };
            named.entry(key).or_default().insert(verb.clone());
        }
    }
    assert_eq!(generic, BTreeSet::from(["call".into(), "B1 call".into()]));
    for row in rows(COVERAGE, 16) {
        let key = row[0];
        // Prefer named comparisons. Generic calls compare only by qualified export.
        let expected = named.remove(key).unwrap_or_else(|| {
            if key.contains('#') && row[3] != "unavailable" {
                generic.clone()
            } else {
                BTreeSet::new()
            }
        });
        let actual = match row[10] {
            "none" | "issuer pending" => BTreeSet::new(),
            verbs => verbs.split(" / ").map(str::to_owned).collect(),
        };
        assert_eq!(actual, expected, "{key}");
        if key == format!("{core}#unregister.v1") {
            assert_eq!(row[4], "ACC-033 2 (management)");
        }
        if key == format!("{core}#install.v1") {
            let api = include_str!("../../../spec/interface/client-api.yaml")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            assert!(api.contains("(13) `install.v1`"));
            assert!(api.contains("Require CNF-011, with root alone confirming shared IDs"));
            assert_eq!(row[5], "active Interface (IFC-064 13)");
            assert_eq!(row[8], "CNF-011, root alone for shared IDs (LGN-012)");
        }
    }
    assert!(named.is_empty(), "unmatched CLI bindings: {named:?}");
}

#[test]
fn secret_replacement_is_a_store_dispatch() {
    let tree = contracts::Contracts::load();
    let key = format!("{}#set-secret.v1", tree.core);
    let op = &tree.operations[&key].spec;
    assert_eq!(op["inputSchema"]["required"], serde_json::json!(["value"]));
    assert_eq!(op["inputSchema"]["properties"]["value"]["type"], "string");
    assert_eq!(op["destroysData"], true);
    assert!(!tree.implemented.contains(&key));

    let manifest = &documents("../secrets-file/conduit.yaml")[0];
    let implements = &manifest["implementations"]["provider"]["implements"];
    assert!(implements.as_array().unwrap().iter().any(|v| v == &key));
    let contracts = documents("../secrets-file/contracts.yaml");
    let store = &contracts
        .iter()
        .find(|d| d["kind"] == "Type" && d["metadata"]["name"] == "file-secret.v1")
        .unwrap()["spec"];
    assert_eq!(store["family"], "Resource");
    assert_eq!(
        store["offers"],
        serde_json::json!([format!("{}#secret.v1", tree.core)])
    );
    assert_eq!(store["implementation"][&key], "#provider");
    assert_eq!(store["records"]["inputs"], false);
    assert_eq!(store["records"]["outputs"], false);

    let row = rows(COVERAGE, 16).find(|r| r[0] == key).unwrap();
    assert_eq!(
        &row[2..7],
        [
            "false",
            "unavailable",
            "store program (no Conduit)",
            "controller",
            "write"
        ]
    );
    assert_eq!(
        &row[7..11],
        [
            "private replacement value",
            "CNF-010, CNF-014",
            "withheld",
            "none"
        ]
    );
    assert!(row[12].contains("SEC-026"));
    assert_eq!(&row[14..], ["true", "withhold"]);
    assert_eq!(
        conduit_app::Read::from_operation(&key),
        Err(conduit_app::Local::Withheld)
    );
    assert!(
        rows(include_str!("fixtures/cli.tsv"), 4).any(|r| r[0] == "no CLI"
            && r[1] == "set-secret.v1"
            && r[2].contains("SEC-026")
            && r[3] == row[11])
    );
    let private = rows(COVERAGE, 16)
        .find(|r| r[0] == "/client/secret-write")
        .unwrap();
    assert_eq!(
        &private[3..7],
        ["Client::secret_write", "private", "root", "write"]
    );
    assert_eq!(&private[9..11], ["withheld", "B3 secret set"]);
}
