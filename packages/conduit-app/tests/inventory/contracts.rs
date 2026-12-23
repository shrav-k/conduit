//! Resolve the inventory from live declarations. A client route and the
//! controller's subsequent dispatch can have different actors and targets.
use super::{COVERAGE, documents, rows, yaml_files};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
};

pub(super) struct Operation {
    pub source: String,
    pub spec: Value,
    resource_erasure: bool,
}

impl Operation {
    pub fn mode(&self) -> &'static str {
        // IFC-055 erasure declares destruction without a separate effect field.
        let destructive_erasure = self.resource_erasure && self.spec["destroysData"] == true;
        if self.spec["startsModelWork"] == true {
            "model"
        } else if self.spec.get("changes").is_some() {
            "control"
        } else if self.spec.get("effect").is_some() || destructive_erasure {
            "write"
        } else {
            "read"
        }
    }
}

#[derive(Default)]
pub(super) struct Contracts {
    pub core: String,
    pub operations: BTreeMap<String, Operation>,
    pub implemented: BTreeSet<String>,
    // Qualified capability -> qualified operations, including cross-package offers.
    capabilities: BTreeMap<String, BTreeSet<String>>,
    types: BTreeMap<String, Value>,
    // IFC-064 specifies the caller independently of the Operation's root marker.
    client: BTreeMap<String, bool>,
}

fn qualify(owner: &str, reference: &str) -> String {
    if reference.starts_with('#') {
        format!("{owner}{reference}")
    } else {
        reference.to_owned()
    }
}

fn references<'a>(owner: &'a str, list: &'a Value) -> impl Iterator<Item = String> + 'a {
    list.as_array()
        .into_iter()
        .flatten()
        .map(move |r| qualify(owner, r.as_str().unwrap()))
}

fn client_reservations(rules: &[Value]) -> BTreeMap<String, bool> {
    let rule = rules[0]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == "IFC-064")
        .unwrap();
    let mut result = BTreeMap::new();
    // A numbered row starts with a quoted export or a pair of exports.
    // Fold whitespace first so reflowing the rule cannot change the caller.
    let text = rule["then"]
        .as_str()
        .unwrap()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    for (i, _) in text.match_indices('(') {
        let Some((index, heading)) = text[i + 1..].split_once(')') else {
            continue;
        };
        if index.parse::<u16>().is_err() {
            continue;
        }
        let mut rest = heading.trim_start();
        let mut names = Vec::new();
        while let Some((name, tail)) = rest.strip_prefix('`').and_then(|s| s.split_once('`')) {
            names.push(name);
            rest = tail.trim_start();
            let Some(second) = rest.strip_prefix("and ") else {
                break;
            };
            rest = second;
        }
        for name in names {
            result.insert(name.to_owned(), rest.starts_with("(reserved)"));
        }
    }
    result
}

impl Contracts {
    pub fn load() -> Self {
        Self::from_documents(documents)
    }

    fn from_documents(read: impl Fn(&str) -> Vec<Value>) -> Self {
        let mut tree = Self {
            client: client_reservations(&read("../../spec/interface/client-api.yaml")),
            ..Self::default()
        };
        let mut packages = vec![("spec/core".to_owned(), yaml_files("spec/core"))];
        for entry in fs::read_dir("..").unwrap() {
            let path = entry.unwrap().path();
            if path.join("conduit.yaml").is_file() {
                packages.push((
                    format!("packages/{}", path.file_name().unwrap().to_str().unwrap()),
                    vec!["contracts.yaml".into()],
                ));
            }
        }
        for (dir, files) in packages {
            let manifest = &read(&format!("../../{dir}/conduit.yaml"))[0];
            let owner = manifest["address"].as_str().unwrap();
            if dir == "spec/core" {
                tree.core = owner.to_owned();
                tree.implemented = references(
                    owner,
                    &manifest["implementations"]["controller"]["implements"],
                )
                .collect();
            }
            for file in files {
                let source = format!("{dir}/{file}");
                for doc in read(&format!("../../{source}")) {
                    let Some(kind @ ("Operation" | "Capability" | "Type")) = doc["kind"].as_str()
                    else {
                        continue;
                    };
                    let name = &doc["metadata"]["name"];
                    let key = format!("{owner}#{}", name.as_str().unwrap());
                    let spec = &doc["spec"];
                    match kind {
                        "Operation" => {
                            assert!(
                                manifest["exports"].as_array().unwrap().contains(name),
                                "unexported {key}"
                            );
                            let op = Operation {
                                source: source.clone(),
                                spec: spec.clone(),
                                resource_erasure: owner == tree.core && name == "erase-resource.v1",
                            };
                            assert!(
                                tree.operations.insert(key.clone(), op).is_none(),
                                "duplicate operation {key}"
                            );
                        }
                        "Capability" => {
                            tree.capabilities
                                .insert(key, references(owner, &spec["operations"]).collect());
                        }
                        _ => {
                            tree.types.insert(key, spec.clone());
                        }
                    }
                }
            }
        }
        tree
    }

    // Resolve operations through the Type's offered capabilities, not a package
    // name or an unqualified export. Implementations may be in another package.
    fn targets(&self) -> BTreeMap<String, BTreeSet<String>> {
        let mut targets = BTreeMap::<String, BTreeSet<String>>::new();
        for (key, spec) in &self.types {
            let (owner, name) = key.split_once('#').unwrap();
            let family = spec["family"].as_str().unwrap();
            for offer in references(owner, &spec["offers"]) {
                let Some(operations) = self.capabilities.get(&offer) else {
                    continue;
                };
                let (package, capability) = offer.split_once('#').unwrap();
                for op in operations {
                    let target = if package == self.core {
                        match capability {
                            "machine-provider.v1" | "package-source.v1" => "provider only",
                            "secret.v1" => "secret store",
                            _ if family == "Resource" => name.rsplit_once('.').unwrap().0,
                            _ => family,
                        }
                    } else if family == "Resource"
                        && spec["guard"]["control"]
                            .as_str()
                            .is_some_and(|c| qualify(owner, c) == *op)
                    {
                        "login Resource"
                    } else if family == "Resource" && owner == package {
                        name.rsplit_once('.').unwrap().0
                    } else if family == "Resource" {
                        "pinned Resource"
                    } else {
                        family
                    };
                    targets.entry(op.clone()).or_default().insert(target.into());
                }
            }
        }
        // Some capabilities are intrinsic or have no installed provider yet.
        for (capability, target) in [
            ("machine-placement.v1", "Machine"),
            ("machine-provider.v1", "provider only"),
            ("package-source.v1", "provider only"),
        ] {
            if let Some(ops) = self
                .capabilities
                .get(&format!("{}#{capability}", self.core))
            {
                for key in ops {
                    targets
                        .entry(key.clone())
                        .or_default()
                        .insert(target.into());
                }
            }
        }
        targets
    }

    fn route_and_actor(
        &self,
        key: &str,
        op: &Operation,
        targets: BTreeSet<String>,
    ) -> Result<(String, &'static str), String> {
        let (owner, name) = key.split_once('#').unwrap();
        let actor = if op.spec["reservedToRoot"] == true {
            "root"
        } else {
            "active Interface"
        };
        let route = targets.into_iter().collect::<Vec<_>>().join(" / ");
        if owner != self.core {
            // ACC-033 row 18 authorizes Agent history through its journal's Fleet.
            return match (owner, name, route.as_str()) {
                ("example.org/conduit/agent", "history.v1", "Agent") => Ok(("Fleet".into(), actor)),
                (_, _, "") => Err(format!("{key}: no offering Type")),
                _ => Ok((route, actor)),
            };
        }

        if let Some(reserved) = self.client.get(name) {
            if route != "management" {
                return Err(format!("{key}: IFC-064 requires management, found {route}"));
            }
            let caller = match name {
                _ if *reserved => "root",
                "invite-client.v1" => "active client of the same Interface",
                "install.v1" => "active Interface (IFC-064 13)",
                _ => "CLT-009",
            };
            return Ok(("management".into(), caller));
        }
        // ACC-033 narrows some offered routes. Hooks and provider calls have
        // no Interface dispatch. SEC-011 and SEC-026 describe store dispatch.
        let (route, actor) = match (name, route.as_str()) {
            ("get-secret.v1", "secret store") => (
                "store program (launch Conduit or private read)",
                "controller",
            ),
            ("set-secret.v1", "secret store") => ("store program (no Conduit)", "controller"),
            (_, "provider only") => ("provider only", "controller"),
            // IFC-055 discovers Resource erasure separately from machine-provider.v1.
            (_, "") if op.resource_erasure => ("provider only", "controller"),
            ("enroll.v1" | "accept-machine.v1" | "remove-machine.v1", "") => {
                ("provider only", "controller")
            }
            (_, "") if name.ends_with("-hook.v1") => ("hook only", "controller"),
            ("enroll-machine.v1" | "admit-machine.v1" | "refuse-machine.v1", "") => {
                ("management", actor)
            }
            ("unregister.v1", "management") => ("ACC-033 2 (management)", actor),
            ("sign-in.v1", "Fleet / Pool") => ("owning Pool", actor),
            (_, "") => return Err(format!("{key}: no declared route")),
            (_, other) => (other, actor),
        };
        Ok((route.into(), actor))
    }

    pub fn check(&self, table: &str) -> Result<(), String> {
        let mut remaining: BTreeSet<_> = self.operations.keys().map(String::as_str).collect();
        let mut targets = self.targets();
        for row in rows(table, 16) {
            let key = row[0];
            if !matches!(row[15], "withhold" | "expose") || row[12].trim().is_empty() {
                return Err(format!("{key}: missing reviewed decision or reason"));
            }
            if key.starts_with("/client/") {
                if row[2] != "n/a"
                    || row[4] != "private"
                    || row[14] != "n/a"
                    || (row[15] == "expose") != (row[9] != "withheld")
                {
                    return Err(format!("{key}: inconsistent private exchange"));
                }
                continue;
            }
            let Some(op) = self.operations.get(key) else {
                return Err(format!("{key}: vanished operation"));
            };
            if !remaining.remove(key) {
                return Err(format!("{key}: duplicate classification"));
            }
            let (route, identity) =
                self.route_and_actor(key, op, targets.remove(key).unwrap_or_default())?;
            let flag = |name: &str| {
                if op.spec[name] == true {
                    "true"
                } else {
                    "false"
                }
            };
            for (column, field, expected) in [
                (2, "reservedToRoot", flag("reservedToRoot")),
                (4, "route", route.as_str()),
                (5, "authority", identity),
                (6, "effect", op.mode()),
                (14, "destroysData", flag("destroysData")),
            ] {
                if row[column] != expected {
                    return Err(format!(
                        "{key}: {field} expected {expected}, found {}",
                        row[column]
                    ));
                }
            }
            let exposed =
                conduit_app::Read::from_operation(key).is_ok() || key == conduit_app::CLIENTS;
            if exposed && op.mode() != "read" {
                return Err(format!("{key}: the reader cannot expose effects"));
            }
            if (row[15] == "expose") != exposed || (row[9] == "withheld" && exposed) {
                return Err(format!("{key}: decision disagrees with the reader"));
            }
        }
        if !remaining.is_empty() {
            return Err(format!("unclassified operations: {remaining:?}"));
        }
        Ok(())
    }
}

// Exercise the same discovery and comparison as coverage, without changing
// shared files or manufacturing a second, smaller inventory.

#[test]
fn resource_erasure_is_only_a_provider_call() {
    let tree = Contracts::load();
    let name = "erase-resource.v1";
    let key = format!("{}#{name}", tree.core);
    assert!(!tree.targets().contains_key(&key));
    assert!(!tree.implemented.contains(&key));
    let row = rows(COVERAGE, 16).find(|r| r[0] == key).unwrap();
    assert_eq!(
        &row[3..7],
        ["unavailable", "provider only", "controller", "write"]
    );
    assert_eq!(&row[9..11], ["withheld", "none"]);
    assert!(row[12].contains("IFC-055"));
    assert_eq!(&row[14..], ["true", "withhold"]);
    assert!(rows(include_str!("../fixtures/cli.tsv"), 4).any(|r| {
        r[0] == "no CLI" && r[1] == name && r[2].contains("IFC-055") && r[3] == row[11]
    }));
}

#[test]
fn unclassified_operations_in_core_and_packages() {
    let tree = Contracts::from_documents(|path| {
        let mut docs = documents(path);
        match path {
            "../../spec/core/conduit.yaml" | "../../packages/tracker/conduit.yaml" => {
                docs[0]["exports"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!("extra.v1"));
            }
            "../../spec/core/operations.yaml" | "../../packages/tracker/contracts.yaml" => {
                docs.push(json!({"kind":"Operation","metadata":{"name":"extra.v1"},"spec":{}}));
            }
            _ => {}
        }
        docs
    });
    let error = tree.check(COVERAGE).unwrap_err();
    assert!(error.starts_with("unclassified operations"), "{error}");
    for owner in [tree.core.as_str(), "example.org/conduit/tracker"] {
        assert!(error.contains(&format!("{owner}#extra.v1")), "{error}");
    }
}

#[test]
fn vanished_operation() {
    let tree = Contracts::from_documents(|path| {
        let mut docs = documents(path);
        if path == "../../packages/tracker/contracts.yaml" {
            docs.retain(|d| d["metadata"]["name"] != "update-issue.v1");
        }
        docs
    });
    assert_eq!(
        tree.check(COVERAGE).unwrap_err(),
        "example.org/conduit/tracker#update-issue.v1: vanished operation"
    );
}

#[test]
fn wrong_authority_or_missing_review() {
    let tree = Contracts::load();
    let key = format!("{}#set-secret.v1", tree.core);
    let mut row = rows(COVERAGE, 16).find(|r| r[0] == key).unwrap();
    let original = row.join("\t");
    for (column, wrong, reason) in [
        (5, "root", "authority"),
        (12, " ", "missing reviewed decision or reason"),
        (15, "pending", "missing reviewed decision or reason"),
        (15, "expose", "decision disagrees with the reader"),
    ] {
        let saved = row[column];
        row[column] = wrong;
        let table = COVERAGE.replace(&original, &row.join("\t"));
        let error = tree.check(&table).unwrap_err();
        assert!(error.starts_with(&format!("{key}: {reason}")), "{error}");
        row[column] = saved;
    }
}

#[test]
fn changes_in_the_contracts_invalidate_stale_rows() {
    let mut tree = Contracts::load();
    let key = format!("{}#set-secret.v1", tree.core);
    for field in ["reservedToRoot", "effect", "destroysData"] {
        let original = tree.operations[&key].spec.clone();
        let spec = &mut tree.operations.get_mut(&key).unwrap().spec;
        match field {
            "reservedToRoot" => spec[field] = json!(true),
            _ => {
                spec.as_object_mut().unwrap().remove(field);
            }
        }
        let error = tree.check(COVERAGE).unwrap_err();
        assert!(error.starts_with(&format!("{key}: {field} ")), "{error}");
        tree.operations.get_mut(&key).unwrap().spec = original;
    }
    // IFC-064 changes who can ask independently of the Operation's root marker.
    tree.client.insert("remove-client.v1".into(), true);
    let error = tree.check(COVERAGE).unwrap_err();
    assert!(
        error.starts_with(&format!("{}#remove-client.v1: authority ", tree.core)),
        "{error}"
    );
    tree.client.insert("remove-client.v1".into(), false);

    // Losing the offered management capability must invalidate the row.
    let name = format!("{}#list-clients.v1", tree.core);
    assert!(
        tree.route_and_actor(&name, &tree.operations[&name], BTreeSet::new())
            .is_err()
    );

    // A different Type family changes the target without changing the Operation.
    tree.types
        .get_mut(&format!("{}#store.v1", tree.core))
        .unwrap()["family"] = json!("Fleet");
    let error = tree.check(COVERAGE).unwrap_err();
    assert!(
        error.starts_with(&format!("{}#store-size.v1: route ", tree.core)),
        "{error}"
    );
}

#[test]
fn a_reclassified_typed_read_cannot_be_exposed_even_with_an_updated_row() {
    let mut tree = Contracts::load();
    let name = conduit_app::CLIENTS;
    tree.operations.get_mut(name).unwrap().spec["effect"] = json!("changes state");
    let original = COVERAGE
        .lines()
        .find(|line| line.starts_with(name))
        .unwrap();
    let row = original.replace("\tread\t", "\twrite\t");
    let changed = COVERAGE.replace(original, &row);
    assert_eq!(
        tree.check(&changed).unwrap_err(),
        format!("{name}: the reader cannot expose effects")
    );
}

#[test]
fn unrelated_spec_edit_keeps_the_inventory_valid() {
    let tree = Contracts::from_documents(|path| {
        let mut docs = documents(path);
        if path == "../../spec/core/operations.yaml" {
            let op = docs
                .iter_mut()
                .find(|d| d["metadata"]["name"] == "list.v1")
                .unwrap();
            op["spec"]["inputSchema"]["description"] = json!("Reworded input help.");
        }
        docs
    });
    assert_eq!(
        tree.operations[&format!("{}#list.v1", tree.core)].spec["inputSchema"]["description"],
        "Reworded input help."
    );
    tree.check(COVERAGE).unwrap();
}
