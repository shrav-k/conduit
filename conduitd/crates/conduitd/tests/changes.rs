//! I4 change routes through real registration, management requests and held packages.
mod common;
use conduitd::{Config, Execution, Executor, MissingExecutor, Result, Shell, boundary};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::PathBuf, sync::Mutex};

#[derive(Default)]
struct Observed {
    notices: Mutex<Vec<Value>>,
    stops: Mutex<Vec<Value>>,
    confirm: bool,
}
impl Executor for Observed {
    fn tools_changed(&self, v: &[Value]) -> Result<()> {
        self.notices.lock().unwrap().extend_from_slice(v);
        Ok(())
    }
    fn builtin_runner(&self, v: &Value, _: Option<&conduitd::RunIdentity>) -> Result<Execution> {
        let operation = v["operation"].as_str().unwrap();
        if operation.ends_with("#start-instance.v1") {
            return report(v, json!({"kind":"start-instance","outcome":"succeeded"}));
        }
        if operation.ends_with("#stop-instance.v1") {
            self.stops.lock().unwrap().push(v.clone());
            return report(
                v,
                json!({"kind":"stop-instance","outcome":if self.confirm {"succeeded"} else {"unknown"}}),
            );
        }
        Ok(Execution::Missing)
    }
}

fn report(intent: &Value, mut observation: Value) -> Result<Execution> {
    for field in ["instance", "machine", "object"] {
        assert!(intent["inputs"][field].is_string());
        observation[field] = intent["inputs"][field].clone();
    }
    Ok(Execution::SetupReport(observation))
}
fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..")
}
fn id(shell: &Shell, kind: &str, name: &str, template: bool) -> Value {
    shell
        .state()
        .unwrap()
        .objects
        .iter()
        .find(|o| o["kind"] == kind && o["name"] == name && o.get("spec").is_some() == template)
        .unwrap()["id"]
        .clone()
}
fn object(shell: &Shell, kind: &str, name: &str, template: bool) -> Value {
    // DL2: share the committed snapshot and copy only the selected object.
    let key = id(shell, kind, name, template);
    shell
        .state()
        .unwrap()
        .objects
        .iter()
        .find(|o| o["id"] == key)
        .cloned()
        .unwrap()
}
fn invoke(shell: &Shell, executor: &dyn Executor, tool: &str, args: Value) -> Value {
    shell.submit(json!({"kind":"invoke","request":{"identity":{"kind":"object","id":id(shell,"Interface","root",false)},"tool":tool,"arguments":args}}),executor).unwrap()
}
fn success(v: Value) -> Value {
    assert_eq!(v["isError"], false, "{v}");
    v
}
fn tools(shell: &Shell, name: &str) -> Vec<String> {
    let list=shell.submit(json!({"kind":"list-tools","identity":{"kind":"object","id":id(shell,"Agent",name,false)}}),&MissingExecutor).unwrap();
    list["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_string())
        .collect()
}
fn fixture(shell: &Shell, extra: bool) {
    shell.submit(json!({"kind":"first-start","machine":conduitd::local_machine(BTreeMap::new()).unwrap()}),&MissingExecutor).unwrap();
    let root = id(shell, "Interface", "root", false);
    // DL2: select the management Conduit from the shared snapshot.
    let route = shell
        .state()
        .unwrap()
        .objects
        .iter()
        .find(|o| o["consumer"] == root && o["local_name"] == "management")
        .cloned()
        .unwrap();
    let spec = conduit_loader::Specification::read(&repo().join("spec")).unwrap();
    let mut project =
        boundary::project(&repo().join("conformance/fixtures/s1/project"), &spec).unwrap();
    if extra {
        let mut doc = project
            .documents
            .iter()
            .find(|d| d["kind"] == "Agent" && d.get("from").is_some())
            .unwrap()
            .clone();
        doc["metadata"]["name"] = json!("agent-c");
        doc["from"] = json!("reader-agent");
        project.documents.push(doc);
    }
    common::install(
        shell,
        &repo(),
        common::snapshots(&repo()).unwrap(),
        &mut project,
    );
    let v=shell.submit(json!({"kind":"register-project","snapshots":[],"builtin":shell.context.builtin,"project":project,"request":{"sender":root,"caller":root,"conduit":route["id"],"target":route["target"],"operation":format!("{}#register.v1",shell.context.core_package)}}),&MissingExecutor).unwrap();
    assert_eq!(v["accepted"], true, "{v}");
    success(invoke(
        shell,
        &MissingExecutor,
        "access.open.v1",
        json!({"conduit":"root-workspace"}),
    ));
    for name in if extra {
        vec!["agent-a", "agent-b", "agent-c"]
    } else {
        vec!["agent-a", "agent-b"]
    } {
        success(invoke(
            shell,
            &MissingExecutor,
            "s1.set-up.v1",
            json!({"object":{"kind":"Agent","name":name}}),
        ));
    }
}
fn replacement(shell: &Shell, executor: &dyn Executor, name: &str, operations: Value) {
    let o = object(shell, "Conduit", name, true);
    let mut template = json!({"apiVersion":o["apiVersion"],"kind":"Conduit","metadata":o["metadata"],"spec":o["spec"]});
    // Stored objects keep the document's apiVersion in their authored field only
    // on some boundaries. Read the canonical name from the loader.
    template["apiVersion"] = json!(
        conduit_loader::Specification::read(&repo().join("spec"))
            .unwrap()
            .names()
            .api_version
    );
    template["metadata"]["name"] = json!(name);
    template["spec"]["operations"] = operations;
    let spec = conduit_loader::Specification::read(&repo().join("spec")).unwrap();
    let project =
        boundary::project(&repo().join("conformance/fixtures/s1/project"), &spec).unwrap();
    success(invoke(
        shell,
        executor,
        "management.replace.v1",
        json!({"template":template,"manifest":project.manifest,"revision":o["revision"]}),
    ));
}
fn replace_grant(shell: &Shell, executor: &dyn Executor, name: &str) {
    // DL2/IFC-012: select a Conduit from the shared committed snapshot.
    let consumer = id(shell, "Agent", name, false);
    let path = shell
        .state()
        .unwrap()
        .objects
        .iter()
        .find(|o| {
            o["kind"] == "Conduit"
                && o["consumer"].get("id").unwrap_or(&o["consumer"]) == &consumer
                && o["nested"]["name"] == "project"
        })
        .cloned()
        .unwrap();
    success(invoke(
        shell,
        executor,
        "access.close.v1",
        json!({"conduit":path["name"]}),
    ));
    // ACC-053 / LIF-041: restoration is an explicit lift, then registration.
    let stone = shell
        .state()
        .unwrap()
        .tombstones
        .values()
        .find(|stone| stone["object"]["id"] == path["id"])
        .unwrap()["id"]
        .clone();
    success(invoke(
        shell,
        executor,
        "access.lift.v1",
        json!({"id":stone}),
    ));
    assert!(!tools(shell, name).iter().any(|n| n.starts_with("project.")));
    let from = if name == "agent-b" {
        "directory-read-write"
    } else {
        "directory-read"
    };
    let link = format!("{name}-project");
    success(invoke(
        shell,
        executor,
        "management.register.v1",
        json!({"documents":[{
            "apiVersion":"github.com/shrav-k/conduit/v0","kind":"Conduit","metadata":{"name":link},
            "from":from,"as":"project","consumer":{"kind":"Agent","name":name},
            "target":{"kind":"Resource","name":"shared"}
        }]}),
    ));
    success(invoke(
        shell,
        executor,
        "access.open.v1",
        json!({"conduit":link}),
    ));
}
fn assert_notices(shell: &Shell, observer: &Observed, name: &str) {
    let notices = std::mem::take(&mut *observer.notices.lock().unwrap());
    assert!(!notices.is_empty(), "no list-change notice for {name}");
    let expected = json!({"method":"notifications/tools/list_changed","consumer":id(shell,"Agent",name,false)});
    assert!(
        notices.iter().all(|notice| notice == &expected),
        "{notices:?}"
    );
}
#[test]
fn t4_replace_keeps_other_holders_and_tool_names_with_private_notices() {
    let temp = tempfile::tempdir().unwrap();
    let shell = Shell::open(
        &temp.path().join("store"),
        boundary::context(&repo()).unwrap(),
        Config::default(),
    )
    .unwrap();
    fixture(&shell, true);
    let observer = Observed::default();
    let old_c = tools(&shell, "agent-c");
    let old_b = tools(&shell, "agent-b");
    let read = json!([
        "example.org/s1/filesystem#file.read.v1",
        "example.org/s1/filesystem#directory.list.v1"
    ]);
    let mut write = read.clone();
    write
        .as_array_mut()
        .unwrap()
        .push(json!("example.org/s1/filesystem#file.write.v1"));
    replacement(&shell, &observer, "directory-read", write);
    assert!(observer.notices.lock().unwrap().is_empty());
    replace_grant(&shell, &observer, "agent-a");
    assert!(tools(&shell, "agent-a").contains(&"project.file.write.v1".into()));
    assert_eq!(tools(&shell, "agent-c"), old_c);
    assert_eq!(tools(&shell, "agent-b"), old_b);
    assert_notices(&shell, &observer, "agent-a");
    replacement(&shell, &observer, "directory-read-write", read);
    replace_grant(&shell, &observer, "agent-b");
    assert!(!tools(&shell, "agent-b").contains(&"project.file.write.v1".into()));
    assert_notices(&shell, &observer, "agent-b");
    replace_grant(&shell, &observer, "agent-c");
    assert!(tools(&shell, "agent-c").contains(&"project.file.write.v1".into()));
    assert_notices(&shell, &observer, "agent-c");
}

#[test]
fn unregister_run_templates_removes_them_without_stopping_objects() {
    let temp = tempfile::tempdir().unwrap();
    let shell = Shell::open(
        &temp.path().join("store"),
        boundary::context(&repo()).unwrap(),
        Config::default(),
    )
    .unwrap();
    fixture(&shell, false);
    let spec = conduit_loader::Specification::read(&repo().join("spec")).unwrap();
    let project =
        boundary::project(&repo().join("conformance/fixtures/s1/project"), &spec).unwrap();
    let mut manifest = project.manifest.unwrap();
    manifest["address"] = json!("example.org/test/run-templates");
    let hook = format!("{}#retire-hook.v1", shell.context.core_package);
    let file_operations = ["file.read.v1", "file.write.v1", "directory.list.v1"]
        .map(|name| format!("example.org/s1/filesystem#{name}"));
    let implements: Vec<_> = std::iter::once(hook.clone())
        .chain(file_operations.clone())
        .collect();
    manifest["implementations"] =
        json!({"run-hook":{"command":["/test/program"],"implements":implements}});
    let documents: Vec<_> = ["shared-directory", "writer-agent"]
        .iter()
        .map(|name| {
            let mut d = project
                .documents
                .iter()
                .find(|d| d["metadata"]["name"] == *name)
                .unwrap()
                .clone();
            d["metadata"]["name"] = json!(format!("{name}-run"));
            d["spec"].as_object_mut().unwrap().remove("conduits");
            d["spec"]["implementation"] = json!({hook.clone():"#run-hook"});
            if d["kind"] == "Resource" {
                for operation in &file_operations {
                    d["spec"]["implementation"][operation] = json!("#run-hook");
                }
            }
            d
        })
        .collect();
    let observer = Observed::default();
    success(invoke(
        &shell,
        &observer,
        "management.register.v1",
        json!({"manifest":manifest,"documents":documents}),
    ));
    for (kind, name) in [
        ("Resource", "shared-directory-run"),
        ("Agent", "writer-agent-run"),
    ] {
        let before = object(&shell, kind, name, true);
        assert!(
            before["resolved_implementations"]
                .as_object()
                .unwrap()
                .values()
                .any(|i| i["item"].get("command").is_some())
        );
        success(invoke(
            &shell,
            &observer,
            "management.unregister.v1",
            json!({"object":{"kind":kind,"name":name},"revision":before["revision"]}),
        ));
        assert!(
            shell
                .state()
                .unwrap()
                .objects
                .iter()
                .all(|o| o["id"] != before["id"])
        );
    }
    assert!(observer.stops.lock().unwrap().is_empty());
    assert_eq!(
        object(&shell, "Resource", "shared", false)["state"],
        "registered"
    );
    assert_eq!(object(&shell, "Agent", "agent-b", false)["state"], "ready");
}

fn refused_data(shell: &Shell, executor: &dyn Executor, revision: Value) {
    let reply = invoke(
        shell,
        executor,
        "management.unregister.v1",
        json!({"object":{"kind":"Resource","name":"shared"},"revision":revision}),
    );
    let diag = &reply["structuredContent"]["diagnostics"][0];
    assert_eq!(
        reply["_meta"][format!("{}reason", shell.context.meta_prefix)],
        "refused",
        "{reply}"
    );
    assert_eq!(diag["ruleId"], "LIF-035");
    assert!(
        diag["message"]["text"]
            .as_str()
            .unwrap()
            .contains("purge.v1")
    );
}

#[test]
fn retained_resource_survives_unknown_stop_reconciliation_and_reopen() {
    let temp = tempfile::tempdir().unwrap();
    let store = temp.path().join("store");
    let open = || {
        Shell::open(
            &store,
            boundary::context(&repo()).unwrap(),
            Config::default(),
        )
        .unwrap()
    };
    let shell = open();
    fixture(&shell, false);
    let observer = Observed::default();
    let resource = object(&shell, "Resource", "shared", false);
    let args = json!({"object":{"kind":"Resource","name":"shared"}});
    let home = store.join("objects").join(resource["id"].as_str().unwrap());
    std::fs::create_dir(&home).unwrap();
    let marker = home.join("synthetic-state");
    std::fs::write(&marker, "test").unwrap();
    refused_data(&shell, &observer, json!("stale"));
    refused_data(&shell, &observer, Value::Null);
    let _ = invoke(&shell, &observer, "root-workspace.set-up.v1", args.clone());
    let retired = invoke(&shell, &observer, "root-workspace.retire.v1", args.clone());
    let meta = |field: &str| format!("{}{field}", shell.context.meta_prefix);
    assert_eq!(retired["_meta"][meta("outcome")], "unknown", "{retired}");
    let invocation = &retired["_meta"][meta("invocation")];
    refused_data(&shell, &observer, resource["revision"].clone());
    let evidence = json!({"invocation":invocation,"occurred":true,"checked":"Instance stopped and hook effects verified"});
    let mut empty = evidence.clone();
    empty["checked"] = json!("  ");
    let invalid = invoke(&shell, &observer, "root-workspace.reconcile.v1", empty);
    assert_eq!(
        invalid["structuredContent"]["diagnostics"][0]["ruleId"],
        "OPS-014"
    );
    let denied = invoke(
        &shell,
        &observer,
        "management.reconcile.v1",
        evidence.clone(),
    );
    assert_eq!(denied["_meta"][meta("reason")], "refused", "{denied}");
    let answer = success(invoke(
        &shell,
        &observer,
        "root-workspace.reconcile.v1",
        evidence,
    ));
    assert_eq!(
        answer["content"][0]["text"],
        "Shutdown confirmed (LIF-035). Resource data remains. Have root use purge.v1 before unregistering."
    );
    let state = shell.state().unwrap();
    let ends = state
        .records
        .iter()
        .filter(|r| r["type"] == "invocation-ended" && r["data"]["invocation"] == *invocation)
        .collect::<Vec<_>>();
    assert_eq!(ends.len(), 2);
    assert_eq!(ends[0]["data"]["outcome"], "unknown");
    let data = &ends[1]["data"];
    assert_eq!(data["outcome"], "succeeded");
    assert_eq!(data["attempt"], 1);
    assert_eq!(data["object"], resource["id"]);
    assert_eq!(data["actor"], id(&shell, "Interface", "root", false));
    assert_eq!(
        data["checked"],
        "Instance stopped and hook effects verified"
    );
    drop(state);
    drop(shell);
    let shell = open();
    let again = success(invoke(
        &shell,
        &observer,
        "root-workspace.retire.v1",
        args.clone(),
    ));
    assert_eq!(
        again["content"][0]["text"],
        "Shutdown confirmed (LIF-035). Resource data remains. Have root use purge.v1 before unregistering."
    );
    let inspected = success(invoke(&shell, &observer, "root-workspace.inspect.v1", args));
    let status = &inspected["structuredContent"]["status"];
    assert_eq!(status["state"], "retired");
    assert_eq!(status["shutdown"], "confirmed");
    assert_eq!(status["instance"]["state"], "unknown");
    assert_eq!(status["retirement"], *invocation);
    assert!(status["removal"].as_str().unwrap().contains("purge.v1"));
    refused_data(&shell, &observer, resource["revision"].clone());
    assert!(marker.exists());
    assert_eq!(observer.stops.lock().unwrap().len(), 1);
}

#[test]
fn resource_purge_checks_one_immutable_subject_before_signed_dispatch() {
    let temp = tempfile::tempdir().unwrap();
    let store = temp.path().join("store");
    let shell = Shell::open(
        &store,
        boundary::context(&repo()).unwrap(),
        Config::default(),
    )
    .unwrap();
    fixture(&shell, false);
    let observer = Observed::default();
    let resource = object(&shell, "Resource", "shared", false);
    let home = store.join("objects").join(resource["id"].as_str().unwrap());
    std::fs::create_dir(&home).unwrap();
    let subject = &resource["id"];
    let revision = &resource["revision"];
    let purge = |args: Value, reason: &str, rule: &str| {
        let n = shell.state().unwrap().invocations.len();
        let reply = invoke(&shell, &observer, "management.purge.v1", args);
        assert_eq!(
            reply["_meta"][format!("{}reason", shell.context.meta_prefix)],
            reason,
            "{reply}"
        );
        assert_eq!(
            reply["structuredContent"]["diagnostics"][0]["ruleId"], rule,
            "{reply}"
        );
        if reason == "conflict" && rule == "LIF-035" {
            assert!(
                reply["structuredContent"]["diagnostics"][0]["message"]["text"]
                    .as_str()
                    .unwrap()
                    .contains("Retire the Resource"),
                "{reply}"
            );
        }
        assert_eq!(n, shell.state().unwrap().invocations.len());
        assert!(home.exists());
    };
    let args = json!({"resourceId":subject,"revision":revision});
    purge(args.clone(), "conflict", "LIF-035");
    let reply = success(invoke(
        &shell,
        &observer,
        "root-workspace.retire.v1",
        json!({"object":{"kind":"Resource","name":"shared"}}),
    ));
    assert_eq!(
        reply["content"][0]["text"],
        "Shutdown confirmed (LIF-035). Resource data remains. Have root use purge.v1 before unregistering."
    );
    for bad in [
        json!({}),
        json!({"resourceId":subject}),
        json!({"revision":revision}),
        json!({"resourceId":subject,"before":"2026-01-01T00:00:00Z","revision":revision}),
        json!({"resourceId":subject,"revision":revision,"name":"shared"}),
    ] {
        purge(bad, "invalid", "OPS-033");
    }
    purge(
        json!({"resourceId":id(&shell,"Agent","agent-a",false),"revision":revision}),
        "invalid",
        "LIF-035",
    );
    purge(
        json!({"resourceId":subject,"revision":"stale"}),
        "conflict",
        "REV-002",
    );
    purge(
        json!({"resourceId":uuid::Uuid::new_v4().to_string(),"revision":revision}),
        "invalid",
        "OPS-029",
    );
    purge(args, "unavailable", "CNF-010");
    refused_data(&shell, &observer, revision.clone());
    assert!(observer.stops.lock().unwrap().is_empty());
}

#[test]
fn retirement_closes_targets_immediately_and_unregister_keeps_records() {
    unregister_retries_state_directory_deletion(false);
}

#[test]
fn reopen_retries_failed_state_directory_deletion_before_returning() {
    unregister_retries_state_directory_deletion(true);
}

fn unregister_retries_state_directory_deletion(retry_on_reopen: bool) {
    let temp = tempfile::tempdir().unwrap();
    let shell = Shell::open(
        &temp.path().join("store"),
        boundary::context(&repo()).unwrap(),
        Config::default(),
    )
    .unwrap();
    fixture(&shell, false);
    let observer = Observed::default();
    let blocked = invoke(
        &shell,
        &observer,
        "management.retire.v1",
        json!({"object":{"kind":"Pool","name":"workspace"}}),
    );
    assert_eq!(
        blocked["_meta"][format!("{}reason", shell.context.meta_prefix)],
        "conflict"
    );
    let message = blocked["structuredContent"]["diagnostics"][0]["message"]["text"]
        .as_str()
        .unwrap();
    assert!(message.contains("Resource/shared") && message.contains("Resource/history"));
    let before = object(&shell, "Resource", "shared", false);
    // The removed Agent's home qualifies for cleanup. An unknown directory
    // (including a home left by a previous store) carries no such proof.
    let orphan = temp
        .path()
        .join("store/objects")
        .join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir(&orphan).unwrap();
    let agent = object(&shell, "Agent", "agent-a", false);
    let state_dir = temp
        .path()
        .join("store/objects")
        .join(agent["id"].as_str().unwrap());
    std::fs::create_dir(&state_dir).unwrap();
    std::fs::write(state_dir.join("synthetic-state"), "test").unwrap();
    let conflict = invoke(
        &shell,
        &observer,
        "management.unregister.v1",
        json!({"object":{"kind":"Resource","name":"shared"},"revision":before["revision"]}),
    );
    assert_eq!(
        conflict["_meta"][format!("{}reason", shell.context.meta_prefix)],
        "conflict"
    );
    // The setup is dispatched, though no npm process is run by this unit test.
    let _ = invoke(
        &shell,
        &observer,
        "root-workspace.set-up.v1",
        json!({"object":{"kind":"Resource","name":"shared"}}),
    );
    let retired = invoke(
        &shell,
        &observer,
        "root-workspace.retire.v1",
        json!({"object":{"kind":"Resource","name":"shared"}}),
    );
    assert_eq!(
        retired["_meta"][format!("{}outcome", shell.context.meta_prefix)],
        "unknown",
        "{retired}"
    );
    assert_eq!(
        object(&shell, "Resource", "shared", false)["state"],
        "retired"
    );
    assert!(state_dir.exists());
    assert!(
        !tools(&shell, "agent-a")
            .iter()
            .any(|n| n.starts_with("project."))
    );
    let count = shell.state().unwrap().records.len();
    use std::os::unix::fs::PermissionsExt;
    // Fail a real recursive delete without relying on a fault-only implementation.
    std::fs::set_permissions(&state_dir, std::fs::Permissions::from_mode(0o500)).unwrap();
    success(invoke(
        &shell,
        &observer,
        "management.unregister.v1",
        json!({"object":{"kind":"Resource","name":"shared"},"revision":before["revision"]}),
    ));
    assert!(
        shell
            .state()
            .unwrap()
            .objects
            .iter()
            .all(|o| o["id"] != before["id"])
    );
    assert!(shell.state().unwrap().records.len() > count);
    success(invoke(
        &shell,
        &observer,
        "s1.retire.v1",
        json!({"object":{"kind":"Agent","name":"agent-a"}}),
    ));
    assert!(orphan.exists());
    assert!(
        state_dir.exists(),
        "failed deletion must leave a retry marker"
    );
    drop(shell);
    if retry_on_reopen {
        std::fs::set_permissions(&state_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let shell = Shell::open(
        &temp.path().join("store"),
        boundary::context(&repo()).unwrap(),
        Config::default(),
    )
    .unwrap();
    if retry_on_reopen {
        // INST-009/LIF-035 and DL16: reopening itself must retry cleanup.
        assert!(
            !state_dir.exists(),
            "reopen must delete the directory before returning"
        );
    } else {
        assert!(state_dir.exists());
        std::fs::set_permissions(&state_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        shell
            .submit(json!({"kind":"export-records"}), &MissingExecutor)
            .unwrap();
        assert!(
            !state_dir.exists(),
            "a later commit retries the failed deletion"
        );
    }
    assert_eq!(observer.stops.lock().unwrap().len(), 2);
    assert!(orphan.exists());
    // No setup was dispatched for history: retirement removes it with no stop.
    success(invoke(
        &shell,
        &observer,
        "root-workspace.retire.v1",
        json!({"object":{"kind":"Resource","name":"history"}}),
    ));
    assert_eq!(observer.stops.lock().unwrap().len(), 2);
}

fn resource_args(name: &str) -> Value {
    json!({"object":{"kind":"Resource","name":name}})
}

fn home(shell: &Shell, store: &std::path::Path, kind: &str, name: &str) -> PathBuf {
    store
        .join("objects")
        .join(id(shell, kind, name, false).as_str().unwrap())
}

#[test]
fn retained_resource_survives_shutdown_unregister_purge_and_reopen() {
    for confirm in [false, true] {
        let temp = tempfile::tempdir().unwrap();
        let store = temp.path().join("store");
        let open = || {
            Shell::open(
                &store,
                boundary::context(&repo()).unwrap(),
                Config::default(),
            )
            .unwrap()
        };
        let shell = open();
        fixture(&shell, false);
        let observer = Observed {
            confirm,
            ..Default::default()
        };
        let blocked = invoke(
            &shell,
            &observer,
            "management.retire.v1",
            json!({"object":{"kind":"Pool","name":"workspace"}}),
        );
        let message = blocked["structuredContent"]["diagnostics"][0]["message"]["text"]
            .as_str()
            .unwrap();
        assert!(message.contains("Resource/shared") && message.contains("Resource/history"));
        let fleet = invoke(
            &shell,
            &observer,
            "management.retire.v1",
            json!({"object":{"kind":"Fleet","name":"s1"}}),
        );
        let message = fleet["structuredContent"]["diagnostics"][0]["message"]["text"]
            .as_str()
            .unwrap();
        assert!(
            message.contains("Agent/agent-a") && message.contains("Agent/agent-b"),
            "{fleet}"
        );
        let before = object(&shell, "Resource", "shared", false);
        let args = resource_args("shared");
        let unregister = json!({"object":args["object"],"expectedId":before["id"],"revision":before["revision"]});
        let live = invoke(
            &shell,
            &observer,
            "management.unregister.v1",
            unregister.clone(),
        );
        assert_eq!(
            live["structuredContent"]["diagnostics"][0]["ruleId"],
            "LIF-017"
        );
        let dir = home(&shell, &store, "Resource", "shared");
        std::fs::create_dir(&dir).unwrap();
        let marker = dir.join("synthetic-state");
        std::fs::write(&marker, b"kept").unwrap();
        let _ = invoke(&shell, &observer, "root-workspace.set-up.v1", args.clone());
        let retired = invoke(&shell, &observer, "root-workspace.retire.v1", args.clone());
        assert_eq!(
            retired["_meta"][format!("{}outcome", shell.context.meta_prefix)],
            if confirm { "succeeded" } else { "unknown" },
            "{retired}"
        );
        let retirement =
            retired["_meta"][format!("{}invocation", shell.context.meta_prefix)].clone();
        assert!(
            !tools(&shell, "agent-a")
                .iter()
                .any(|n| n.starts_with("project."))
        );
        let stones = shell.state().unwrap().tombstones.clone();
        assert!(stones.values().any(|s| s["object"]["id"] == before["id"]));
        let check = |shell: &Shell| {
            let snapshot = shell.state().unwrap();
            let current = object(shell, "Resource", "shared", false);
            assert_eq!(current["revision"], before["revision"]);
            assert_eq!(current["state"], "retired");
            for input in [
                unregister.clone(),
                json!({"object":args["object"],"revision":"stale"}),
                json!({"object":args["object"]}),
            ] {
                let refusal = invoke(shell, &observer, "management.unregister.v1", input);
                assert_eq!(
                    refusal["_meta"][format!("{}reason", shell.context.meta_prefix)],
                    "refused",
                    "{refusal}"
                );
                let diagnostic = &refusal["structuredContent"]["diagnostics"][0];
                assert_eq!(diagnostic["ruleId"], "LIF-035");
                assert!(
                    diagnostic["message"]["text"]
                        .as_str()
                        .unwrap()
                        .contains("purge.v1")
                );
            }
            let state = shell.state().unwrap();
            assert!(state.objects == snapshot.objects);
            assert!(state.invocations == snapshot.invocations);
            assert_eq!(state.tombstones, stones);
            assert_eq!(state.records.last().unwrap()["data"]["ruleId"], "LIF-035");
            assert_eq!(observer.stops.lock().unwrap().len(), 1);
            assert_eq!(std::fs::read(&marker).unwrap(), b"kept");
        };
        check(&shell);
        // CNF-010 also applies to a cutoff that matches nothing. Neither
        // a retry nor reopening the store can stand in for a signature.
        let purge = |shell: &Shell, before: &str, key: Option<&str>| {
            let snapshot = shell.state().unwrap();
            let request = json!({"kind":"invoke","request":{
                "identity":{"kind":"object","id":id(shell,"Interface","root",false)},
                "tool":"management.purge.v1","arguments":{"before":before}},"key":key});
            let refusal = shell.submit(request, &observer).unwrap();
            assert_eq!(refusal["isError"], true, "{refusal}");
            assert_eq!(
                refusal["_meta"][format!("{}reason", shell.context.meta_prefix)],
                "unavailable"
            );
            let diagnostic = &refusal["structuredContent"]["diagnostics"][0];
            assert_eq!(diagnostic["ruleId"], "CNF-010");
            assert!(
                diagnostic["message"]["text"]
                    .as_str()
                    .unwrap()
                    .contains("hardware")
            );
            let state = shell.state().unwrap();
            assert!(state.records.starts_with(&snapshot.records));
            assert_eq!(state.records.last().unwrap()["data"]["ruleId"], "CNF-010");
            assert!(
                !state
                    .records
                    .iter()
                    .any(|r| r["data"]["action"] == "records-purged")
            );
            assert!(state.record_gaps.is_empty());
            assert!(state.invocations == snapshot.invocations);
            assert!(state.objects == snapshot.objects);
            assert_eq!(state.tombstones, stones);
            assert_eq!(std::fs::read(&marker).unwrap(), b"kept");
        };
        purge(&shell, "1970-01-01T00:00:00Z", None);
        purge(&shell, "2099-01-01T00:00:00Z", Some("record-cutoff"));
        let prior = shell.state().unwrap();
        drop(shell);
        let shell = open();
        assert!(shell.state().unwrap().records.starts_with(&prior.records));
        purge(&shell, "2099-01-01T00:00:00Z", Some("record-cutoff"));
        if !confirm {
            success(invoke(
                &shell,
                &observer,
                "root-workspace.reconcile.v1",
                json!({"invocation":retirement,"occurred":true,"checked":"stop observed"}),
            ));
        }
        let inspected = success(invoke(
            &shell,
            &observer,
            "root-workspace.inspect.v1",
            args.clone(),
        ));
        let status = &inspected["structuredContent"]["status"];
        assert_eq!(status["shutdown"], "confirmed");
        assert_eq!(status["removalBlocker"], "resource-data");
        check(&shell);
        let moved = store.join("offline");
        std::fs::rename(&dir, &moved).unwrap();
        let refusal = invoke(&shell, &observer, "management.unregister.v1", unregister);
        assert_eq!(
            refusal["structuredContent"]["diagnostics"][0]["ruleId"],
            "LIF-035"
        );
        assert_eq!(
            std::fs::read(moved.join("synthetic-state")).unwrap(),
            b"kept"
        );
    }
}

#[test]
fn only_removal_of_a_temporary_home_authorizes_directory_cleanup() {
    let temp = tempfile::tempdir().unwrap();
    let store = temp.path().join("store");
    let open = || {
        Shell::open(
            &store,
            boundary::context(&repo()).unwrap(),
            Config::default(),
        )
        .unwrap()
    };
    let shell = open();
    fixture(&shell, false);
    let orphan = store.join("objects/00000000-0000-4000-8000-000000000099");
    let agent = home(&shell, &store, "Agent", "agent-a");
    let held = home(&shell, &store, "Resource", "shared");
    let retry = home(&shell, &store, "Agent", "agent-b");
    for d in [&orphan, &agent, &held, &retry] {
        std::fs::create_dir(d).unwrap();
    }
    success(invoke(
        &shell,
        &MissingExecutor,
        "s1.retire.v1",
        json!({"object":{"kind":"Agent","name":"agent-a"}}),
    ));
    assert!(!agent.exists());
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(retry.join("temporary"), b"disposable").unwrap();
    std::fs::set_permissions(&retry, std::fs::Permissions::from_mode(0o500)).unwrap();
    success(invoke(
        &shell,
        &MissingExecutor,
        "s1.retire.v1",
        json!({"object":{"kind":"Agent","name":"agent-b"}}),
    ));
    // A runner can give other kinds a private directory too.
    success(invoke(
        &shell,
        &MissingExecutor,
        "management.register.v1",
        json!({"documents":[{"apiVersion":"github.com/shrav-k/conduit/v0","kind":"Machine",
            "metadata":{"name":"other"},"from":format!("{}#computer",shell.context.core_package),
            "platform":"linux/arm64"}]}),
    ));
    let machine = home(&shell, &store, "Machine", "other");
    std::fs::create_dir(&machine).unwrap();
    std::fs::write(machine.join("temporary"), b"disposable").unwrap();
    success(invoke(
        &shell,
        &MissingExecutor,
        "management.retire.v1",
        json!({"object":{"kind":"Machine","name":"other"}}),
    ));
    assert!(!machine.exists());
    let empty = id(&shell, "Resource", "history", false);
    success(invoke(
        &shell,
        &MissingExecutor,
        "root-workspace.retire.v1",
        resource_args("history"),
    ));
    assert!(
        shell
            .state()
            .unwrap()
            .objects
            .iter()
            .all(|o| o["id"] != empty)
    );
    success(invoke(
        &shell,
        &MissingExecutor,
        "root-workspace.retire.v1",
        resource_args("shared"),
    ));
    assert_eq!(
        object(&shell, "Resource", "shared", false)["shutdown"],
        "confirmed"
    );
    assert!(retry.exists());
    drop(shell);
    std::fs::set_permissions(&retry, std::fs::Permissions::from_mode(0o700)).unwrap();
    let _shell = open();
    assert!(!retry.exists());
    assert!(orphan.is_dir() && held.is_dir());
}

#[test]
fn uncertain_home_blocks_removal_after_conflicts() {
    let temp = tempfile::tempdir().unwrap();
    let store = temp.path().join("store");
    let shell = Shell::open(
        &store,
        boundary::context(&repo()).unwrap(),
        Config::default(),
    )
    .unwrap();
    fixture(&shell, false);
    let dir = home(&shell, &store, "Resource", "history");
    std::os::unix::fs::symlink("unavailable", &dir).unwrap();
    let args = resource_args("history");
    let observer = Observed::default();
    success(invoke(
        &shell,
        &observer,
        "root-workspace.retire.v1",
        args.clone(),
    ));
    let retired = object(&shell, "Resource", "history", false);
    assert_eq!(retired["status"]["removalBlocker"], "unknown");
    for (revision, reason, rule) in [
        (json!("stale"), "conflict", "REV-002"),
        (retired["revision"].clone(), "unavailable", "LIF-035"),
    ] {
        let reply = invoke(
            &shell,
            &observer,
            "management.unregister.v1",
            json!({"object":args["object"],"revision":revision}),
        );
        assert_eq!(
            reply["_meta"][format!("{}reason", shell.context.meta_prefix)],
            reason,
            "{reply}"
        );
        assert_eq!(reply["structuredContent"]["diagnostics"][0]["ruleId"], rule);
    }
    assert_eq!(object(&shell, "Resource", "history", false), retired);
    assert!(dir.is_symlink());
    assert!(observer.stops.lock().unwrap().is_empty());
    std::fs::remove_file(&dir).unwrap();
    let mut remove = json!({"object":args["object"],"revision":retired["revision"],"expectedId":id(&shell,"Resource","shared",false)});
    let stale = invoke(
        &shell,
        &observer,
        "management.unregister.v1",
        remove.clone(),
    );
    assert_eq!(
        stale["structuredContent"]["diagnostics"][0]["ruleId"],
        "LIF-048"
    );
    assert!(observer.stops.lock().unwrap().is_empty());
    remove["expectedId"] = retired["id"].clone();
    success(invoke(
        &shell,
        &observer,
        "management.unregister.v1",
        remove,
    ));
    assert!(
        shell
            .state()
            .unwrap()
            .objects
            .iter()
            .all(|o| o["id"] != retired["id"])
    );
    // LIF-036: history never had an Instance to stop.
    assert!(observer.stops.lock().unwrap().is_empty());
}

#[test]
fn unregister_rechecks_the_id_when_the_stop_returns() {
    struct LateHome {
        path: PathBuf,
        stopped: Value,
    }
    impl Executor for LateHome {
        fn builtin_runner(
            &self,
            intent: &Value,
            _: Option<&conduitd::RunIdentity>,
        ) -> Result<Execution> {
            assert!(
                intent["operation"]
                    .as_str()
                    .unwrap()
                    .ends_with("#stop-instance.v1")
            );
            for field in ["instance", "machine", "object"] {
                assert_eq!(intent["inputs"][field], self.stopped["inputs"][field]);
            }
            std::fs::create_dir(&self.path).unwrap();
            report(
                intent,
                json!({"kind":"stop-instance","outcome":"succeeded"}),
            )
        }
    }
    let temp = tempfile::tempdir().unwrap();
    let store = temp.path().join("store");
    let shell = Shell::open(
        &store,
        boundary::context(&repo()).unwrap(),
        Config::default(),
    )
    .unwrap();
    fixture(&shell, false);
    let args = resource_args("shared");
    let observer = Observed::default();
    let _ = invoke(&shell, &observer, "root-workspace.set-up.v1", args.clone());
    let _ = invoke(&shell, &observer, "root-workspace.retire.v1", args.clone());
    let retired = object(&shell, "Resource", "shared", false);
    let late = LateHome {
        path: home(&shell, &store, "Resource", "shared"),
        stopped: observer.stops.lock().unwrap()[0].clone(),
    };
    let result = invoke(
        &shell,
        &late,
        "management.unregister.v1",
        json!({"object":args["object"],"revision":retired["revision"]}),
    );
    assert_eq!(
        result["_meta"][format!("{}outcome", shell.context.meta_prefix)],
        "failed",
        "{result}"
    );
    assert_eq!(
        result["structuredContent"]["diagnostics"][0]["ruleId"],
        "LIF-035"
    );
    assert!(late.path.is_dir());
    assert_eq!(
        object(&shell, "Resource", "shared", false)["id"],
        retired["id"]
    );
}

#[test]
fn t5_public_install_is_live_and_existing_objects_keep_versions() {
    let temp = tempfile::tempdir().unwrap();
    let shell = Shell::open(
        &temp.path().join("store"),
        boundary::context(&repo()).unwrap(),
        Config::default(),
    )
    .unwrap();
    fixture(&shell, false);
    let observer = Observed::default();
    let archive = repo().join("conformance/fixtures/s1/archives/filesystem-0.2.0.tar.gz");
    let digest = conduit_controller::packages::bytes_digest(&std::fs::read(&archive).unwrap());
    let args = boundary::install_arguments(&format!("{}#{digest}", archive.display())).unwrap();
    let installed = success(invoke(
        &shell,
        &observer,
        "management.install.v1",
        args.clone(),
    ));
    let invocation = &installed["_meta"][format!("{}invocation", shell.context.meta_prefix)];
    assert!(shell.state().unwrap().records.iter().any(|r| r["type"]=="invocation-dispatched" && r["data"]["invocation"]==*invocation));
    let count = shell.state().unwrap().installed_packages.len();
    let mut again = args.clone();
    again["fetch"] = json!("file:///does-not-exist");
    success(invoke(&shell, &observer, "management.install.v1", again));
    assert_eq!(shell.state().unwrap().installed_packages.len(), count);
    let mut wrong = args.clone();
    wrong["digest"] = json!(format!("sha256:{}", "0".repeat(64)));
    let conflict = invoke(&shell, &observer, "management.install.v1", wrong);
    assert_eq!(
        conflict["_meta"][format!("{}reason", shell.context.meta_prefix)],
        "conflict"
    );
    // PRV-017: unclaimed file and HTTPS sources get one direct attempt.
    // Loopback port zero keeps the unavailable archive independent of DNS.
    for (fetch, reason, rule, attempts) in [
        (
            "file:///no-such-conduit-package",
            "unavailable",
            "PKG-024",
            1,
        ),
        (
            "https://127.0.0.1:0/package.tar.gz",
            "unavailable",
            "PKG-024",
            1,
        ),
        ("relative.tar.gz", "invalid", "PKG-023", 0),
    ] {
        let mut input = args.clone();
        input["version"] = json!("0.3.0");
        input["fetch"] = json!(fetch);
        let before = shell.state().unwrap().invocations.len();
        let reads = shell.direct_archive_reads();
        let reply = invoke(&shell, &observer, "management.install.v1", input);
        assert_eq!(
            reply["_meta"][format!("{}reason", shell.context.meta_prefix)],
            reason,
            "{reply}"
        );
        let diagnostic = &reply["structuredContent"]["diagnostics"][0];
        assert_eq!(diagnostic["ruleId"], rule);
        if rule == "PKG-024" {
            assert!(
                diagnostic["message"]["text"]
                    .as_str()
                    .unwrap()
                    .contains("archive")
            );
        }
        assert_eq!(shell.direct_archive_reads(), reads + attempts);
        let state = shell.state().unwrap();
        assert_eq!(state.invocations.len(), before);
        assert_eq!(state.installed_packages.len(), count);
    }
    // The compressed archive has the right digest but declares another version.
    let mut mismatch = args.clone();
    mismatch["version"] = json!("0.3.0");
    let before = shell.state().unwrap().invocations.len();
    let reply = invoke(&shell, &observer, "management.install.v1", mismatch);
    assert_eq!(
        reply["_meta"][format!("{}reason", shell.context.meta_prefix)],
        "invalid"
    );
    assert_eq!(shell.state().unwrap().invocations.len(), before);
    let spec = conduit_loader::Specification::read(&repo().join("spec")).unwrap();
    let project =
        boundary::project(&repo().join("conformance/fixtures/s1/project"), &spec).unwrap();
    let mut manifest = project.manifest.unwrap();
    let packages = manifest["packages"].as_object_mut().unwrap();
    let package = packages.get_mut("example.org/s1/filesystem").unwrap();
    package["version"] = json!("0.2.0");
    package["digest"] = json!(digest);
    let mut resource = project
        .documents
        .iter()
        .find(|d| d["kind"] == "Resource" && d["metadata"]["name"] == "shared-directory")
        .unwrap()
        .clone();
    resource["metadata"]["name"] = json!("upgraded-directory");
    let mut path = project
        .documents
        .iter()
        .find(|d| d["kind"] == "Conduit" && d["metadata"]["name"] == "directory-read-write")
        .unwrap()
        .clone();
    path["metadata"]["name"] = json!("upgraded-access");
    let mut agent = project
        .documents
        .iter()
        .find(|d| d["kind"] == "Agent" && d["metadata"]["name"] == "writer-agent")
        .unwrap()
        .clone();
    agent["metadata"]["name"] = json!("upgraded-agent");
    agent["spec"].as_object_mut().unwrap().remove("conduits");
    let api = spec.names().api_version.clone();
    let documents = json!([resource,path,agent,
        {"apiVersion":api,"kind":"Resource","metadata":{"name":"shared-new"},"from":"upgraded-directory","machine":"local","owner":"workspace","arguments":{"root":"/another/shared"}},
        {"apiVersion":api,"kind":"Agent","metadata":{"name":"new-consumer"},"from":"upgraded-agent","machine":"local","owner":"s1"},
        {"apiVersion":api,"kind":"Conduit","metadata":{"name":"upgraded"},"from":"upgraded-access","consumer":{"kind":"Agent","name":"new-consumer"},"target":{"kind":"Resource","name":"shared-new"}}]);
    success(invoke(
        &shell,
        &observer,
        "management.register.v1",
        json!({"manifest":manifest,"documents":documents}),
    ));
    success(invoke(
        &shell,
        &observer,
        "access.open.v1",
        json!({"conduit":"upgraded"}),
    ));
    assert_eq!(
        tools(&shell, "new-consumer"),
        vec![
            "upgraded.directory.list.v1",
            "upgraded.file.read.v1",
            "upgraded.file.write.v1"
        ]
    );
    for name in ["agent-a", "agent-b", "new-consumer"] {
        assert!(
            tools(&shell, name)
                .iter()
                .all(|n| !n.contains("append_file") && !n.contains("copy_file"))
        );
    }
    for (name, version) in [("shared", "0.1.0"), ("shared-new", "0.2.0")] {
        assert!(
            object(&shell, "Resource", name, false)["packages"]
                .as_array()
                .unwrap()
                .iter()
                .any(|p| p["address"] == "example.org/s1/filesystem" && p["version"] == version)
        );
    }
}

struct HookBoundary {
    intents: Mutex<Vec<Value>>,
    run_state: &'static str,
}
impl Executor for HookBoundary {
    fn builtin_runner(
        &self,
        intent: &Value,
        _: Option<&conduitd::RunIdentity>,
    ) -> Result<Execution> {
        self.intents.lock().unwrap().push(intent.clone());
        let op = intent["operation"].as_str().unwrap();
        if op.ends_with("#inspect-instance.v1") {
            report(
                intent,
                json!({"kind":"inspect-instance","state":self.run_state}),
            )
        } else if op.ends_with("#start-instance.v1") {
            report(
                intent,
                json!({"kind":"start-instance","outcome":if self.run_state == "unknown" { "unknown" } else { "succeeded" }}),
            )
        } else {
            assert!(op.ends_with("#stop-instance.v1"));
            report(intent, json!({"kind":"stop-instance","outcome":"failed"}))
        }
    }
    fn dispatch(&self, intent: &Value) -> Result<Execution> {
        if intent["call"]["method"] == "server/discover" {
            return Ok(Execution::Complete(
                json!({"kind":"result","result":{"capabilities":{
                    "extensions":intent["call"]["params"]["_meta"]
                        ["io.modelcontextprotocol/clientCapabilities"]["extensions"]
                }}}),
            ));
        }
        self.intents.lock().unwrap().push(intent.clone());
        Ok(Execution::Complete(
            json!({"kind":"result","result":{"content":[],"isError":true,"_meta":{format!("{}outcome", boundary::context(&repo())?.meta_prefix):"failed"}}}),
        ))
    }
}
fn hook_resource(shell: &Shell, initial: &dyn Executor) {
    fixture(shell, false);
    let spec = conduit_loader::Specification::read(&repo().join("spec")).unwrap();
    let project =
        boundary::project(&repo().join("conformance/fixtures/s1/project"), &spec).unwrap();
    let mut manifest = project.manifest.unwrap();
    manifest["address"] = json!("example.org/test/retirement");
    let hook = format!("{}#retire-hook.v1", shell.context.core_package);
    let operations = ["file.read.v1", "file.write.v1", "directory.list.v1"]
        .map(|n| format!("example.org/s1/filesystem#{n}"));
    let implements: Vec<_> = operations
        .iter()
        .cloned()
        .chain(std::iter::once(hook.clone()))
        .collect();
    manifest["implementations"] =
        json!({"run":{"command":["/test/program"],"implements":implements}});
    let mut template = project
        .documents
        .iter()
        .find(|d| d["metadata"]["name"] == "shared-directory")
        .unwrap()
        .clone();
    template["metadata"]["name"] = json!("hook-directory");
    template["spec"]["implementation"] = json!({hook:"#run"});
    for op in operations {
        template["spec"]["implementation"][op] = json!("#run");
    }
    success(invoke(
        shell,
        initial,
        "management.register.v1",
        json!({"manifest":manifest,"documents":[template,{"apiVersion":spec.names().api_version,"kind":"Resource","metadata":{"name":"hook-resource"},"from":"hook-directory","machine":"local","owner":"workspace","arguments":{"root":"/test"}}]}),
    ));
    let reply = invoke(
        shell,
        initial,
        "root-workspace.set-up.v1",
        json!({"object":{"kind":"Resource","name":"hook-resource"}}),
    );
    assert_eq!(reply["isError"], true);
}
fn retire_hook_resource(shell: &Shell, boundary: &HookBoundary) -> Value {
    invoke(
        shell,
        boundary,
        "root-workspace.retire.v1",
        json!({"object":{"kind":"Resource","name":"hook-resource"}}),
    )
}
fn retirement_parts(shell: &Shell) -> Value {
    shell
        .state()
        .unwrap()
        .invocations
        .iter()
        .rev()
        .find(|v| v.get("retirement").is_some())
        .unwrap()["retirement"]["parts"]
        .clone()
}
#[test]
fn successful_run_for_retire_hook_counts_as_an_effectful_part() {
    let temp = tempfile::tempdir().unwrap();
    let shell = Shell::open(
        &temp.path().join("store"),
        boundary::context(&repo()).unwrap(),
        Config::default(),
    )
    .unwrap();
    hook_resource(&shell, &MissingExecutor);
    let boundary = HookBoundary {
        intents: Mutex::new(vec![]),
        run_state: "gone",
    };
    let reply = retire_hook_resource(&shell, &boundary);
    assert_eq!(
        reply["_meta"][format!("{}outcome", shell.context.meta_prefix)],
        "unknown"
    );
    assert!(
        retirement_parts(&shell)
            .as_array()
            .unwrap()
            .contains(&json!({"name":"hook-run","outcome":"succeeded","effect":true}))
    );
}
#[test]
fn unknown_run_makes_retire_hook_unavailable_without_an_effect() {
    let temp = tempfile::tempdir().unwrap();
    let shell = Shell::open(
        &temp.path().join("store"),
        boundary::context(&repo()).unwrap(),
        Config::default(),
    )
    .unwrap();
    // Inspect a real uncertain attempt. An empty history needs no inspection.
    hook_resource(
        &shell,
        &HookBoundary {
            intents: Mutex::new(vec![]),
            run_state: "unknown",
        },
    );
    let boundary = HookBoundary {
        intents: Mutex::new(vec![]),
        run_state: "unknown",
    };
    let reply = retire_hook_resource(&shell, &boundary);
    assert_eq!(
        reply["_meta"][format!("{}outcome", shell.context.meta_prefix)],
        "failed"
    );
    assert_eq!(
        retirement_parts(&shell),
        json!([{"name":"hook","outcome":"unavailable","effect":false},{"name":"stop","outcome":"failed","effect":true}])
    );
    let intents = boundary.intents.lock().unwrap();
    assert_eq!(intents.len(), 2);
    assert!(intents.iter().all(|v| v["kind"] == "builtin-runner"));
}

#[test]
fn missing_object_diagnostic_ignores_unrelated_additional_inputs() {
    let temp = tempfile::tempdir().unwrap();
    let shell = Shell::open(
        &temp.path().join("store"),
        boundary::context(&repo()).unwrap(),
        Config::default(),
    )
    .unwrap();
    fixture(&shell, false);
    for extra in [json!("unrelated"), Value::Null, json!({})] {
        let reply = invoke(
            &shell,
            &MissingExecutor,
            "management.inspect.v1",
            json!({"object":{"kind":"Agent","name":"missing-agent"},"conduit":extra}),
        );
        let diagnostic = &reply["structuredContent"]["diagnostics"][0];
        assert_eq!(diagnostic["ruleId"], "OPS-029", "{reply}");
        assert_eq!(
            diagnostic["message"]["text"],
            "Agent/missing-agent does not exist. A closed Conduit and a removed object no longer exist.",
            "{reply}"
        );
    }
}

#[test]
fn missing_object_diagnostics_name_the_reference_and_explain_removal() {
    let temp = tempfile::tempdir().unwrap();
    let shell = Shell::open(
        &temp.path().join("store"),
        boundary::context(&repo()).unwrap(),
        Config::default(),
    )
    .unwrap();
    fixture(&shell, false);
    let consumer = id(&shell, "Agent", "agent-b", false);
    let closed = shell
        .state()
        .unwrap()
        .objects
        .iter()
        .find(|o| {
            o["kind"] == "Conduit"
                && o["nested"]["parent"] == consumer
                && o["nested"]["name"] == "project"
        })
        .unwrap()["name"]
        .clone();
    let closed_label = format!("Conduit/{}", closed.as_str().unwrap());
    success(invoke(
        &shell,
        &MissingExecutor,
        "access.close.v1",
        json!({"conduit":closed}),
    ));
    success(invoke(
        &shell,
        &MissingExecutor,
        "s1.retire.v1",
        json!({"object":{"kind":"Agent","name":"agent-a"}}),
    ));
    let revision = object(&shell, "Agent", "agent-b", false)["revision"].clone();
    for (tool, args, label) in [
        (
            "management.inspect.v1",
            json!({"object":{"kind":"Conduit","name":closed}}),
            closed_label.as_str(),
        ),
        (
            "access.close.v1",
            json!({"conduit":closed}),
            closed_label.as_str(),
        ),
        (
            "access.open.v1",
            json!({"conduit":closed}),
            closed_label.as_str(),
        ),
        (
            "management.unregister.v1",
            json!({"object":{"kind":"Conduit","name":closed},"revision":revision}),
            closed_label.as_str(),
        ),
        (
            "management.retire.v1",
            json!({"object":{"kind":"Agent","name":"agent-a"}}),
            "Agent/agent-a",
        ),
        (
            "management.set-up.v1",
            json!({"object":{"kind":"Agent","name":"never-here"}}),
            "Agent/never-here",
        ),
        (
            "management.declare-lost.v1",
            json!({"machine":"missing-machine"}),
            "Machine/missing-machine",
        ),
        (
            "management.reconcile.v1",
            json!({"invocation":"00000000-0000-4000-8000-000000009999","occurred":true,"checked":"No invocation with this ID"}),
            "Invocation/00000000-0000-4000-8000-000000009999",
        ),
    ] {
        let reply = invoke(&shell, &MissingExecutor, tool, args);
        assert_eq!(
            reply["structuredContent"]["diagnostics"][0]["ruleId"], "OPS-029",
            "{reply}"
        );
        let text = reply["structuredContent"]["diagnostics"][0]["message"]["text"]
            .as_str()
            .unwrap();
        assert!(
            text.contains(label)
                && text.contains("does not exist")
                && text.contains("closed Conduit")
                && text.contains("removed object"),
            "{text}"
        );
    }
}

#[test]
fn late_stop_and_cleanup_do_not_follow_a_namesake() {
    #[derive(Default)]
    struct Start(Mutex<Option<Value>>);
    impl Executor for Start {
        fn builtin_runner(
            &self,
            v: &Value,
            _: Option<&conduitd::RunIdentity>,
        ) -> Result<Execution> {
            assert!(
                v["operation"]
                    .as_str()
                    .unwrap()
                    .ends_with("#start-instance.v1")
            );
            assert!(self.0.lock().unwrap().replace(v.clone()).is_none());
            Ok(Execution::Deferred)
        }
    }
    let temp = tempfile::tempdir().unwrap();
    let store = temp.path().join("store");
    let open = || {
        Shell::open(
            &store,
            boundary::context(&repo()).unwrap(),
            Config::default(),
        )
        .unwrap()
    };
    let shell = open();
    let observer = Observed::default();
    shell.submit(json!({"kind":"first-start","machine":conduitd::local_machine(BTreeMap::new()).unwrap()}),&observer).unwrap();
    let root = id(&shell, "Interface", "root", false);
    let state = shell.state().unwrap();
    let route = state
        .objects
        .iter()
        .find(|o| o["consumer"] == root && o["local_name"] == "management")
        .unwrap();
    let project = repo().join("conformance/conventions/instances/retirement");
    let mut docs: Value =
        serde_json::from_slice(&std::fs::read(project.join("documents.json")).unwrap()).unwrap();
    let mut manifest = boundary::value(&project.join("manifest.json")).unwrap();
    manifest["implementations"]["worker"]["implements"] = json!(["#turn.v1"]);
    let spec = &mut docs[2]["spec"];
    spec.as_object_mut().unwrap().remove("requires");
    spec["implementation"] = json!({"#turn.v1":"#worker"});
    let reply=shell.submit(json!({"kind":"register-project","snapshots":[],"builtin":shell.context.builtin,
       "project":{"manifest":manifest,"documents":docs},"request":{"sender":root,"caller":root,
       "conduit":route["id"],"target":route["target"],"operation":format!("{}#register.v1",shell.context.core_package)}}),&observer).unwrap();
    assert_eq!(reply["accepted"], true, "{}", reply["diagnostics"]);
    let args = json!({"object":{"kind":"Agent","name":"agent"}});
    success(invoke(&shell, &observer, "fleet.set-up.v1", args.clone()));
    let old = object(&shell, "Agent", "agent", false);
    let old_home = store.join("objects").join(old["id"].as_str().unwrap());
    std::fs::create_dir_all(&old_home).unwrap();
    let retired = invoke(&shell, &observer, "fleet.retire.v1", args.clone());
    assert_eq!(
        retired["_meta"][format!("{}outcome", shell.context.meta_prefix)],
        "unknown"
    );
    let mut remove = args.clone();
    remove["revision"] = old["revision"].clone();
    success(invoke(
        &shell,
        &observer,
        "management.unregister.v1",
        remove,
    ));
    assert!(!old_home.exists());
    let stops = observer.stops.lock().unwrap().clone();
    assert_eq!(stops.len(), 2);
    assert_eq!(stops[0]["inputs"], stops[1]["inputs"]);
    drop(shell);
    let shell = open();
    let state = shell.state().unwrap();
    let stone = state
        .tombstones
        .values()
        .find(|v| v["object"]["id"] == old["id"])
        .unwrap();
    success(invoke(
        &shell,
        &observer,
        "access.lift.v1",
        json!({"id":stone["id"]}),
    ));
    success(invoke(
        &shell,
        &observer,
        "management.register.v1",
        json!({"documents":[docs[5]]}),
    ));
    let next = id(&shell, "Agent", "agent", false);
    assert_ne!(old["id"], next);
    let stale = invoke(
        &shell,
        &observer,
        "fleet.retire.v1",
        json!({"object":args["object"],"expectedId":old["id"]}),
    );
    assert_eq!(
        stale["_meta"][format!("{}reason", shell.context.meta_prefix)],
        "conflict"
    );
    let diagnostic = &stale["structuredContent"]["diagnostics"][0];
    assert_eq!(diagnostic["ruleId"], "LIF-048");
    assert_eq!(diagnostic["properties"]["expectedId"], old["id"]);
    assert_eq!(diagnostic["properties"]["actualId"], next);
    let start = Start::default();
    let ticket=shell.begin(json!({"kind":"invoke","request":{"identity":{"kind":"object","id":root},"tool":"fleet.set-up.v1","arguments":args}}),&start).unwrap();
    let launch = start.0.lock().unwrap().take().unwrap();
    assert_eq!(launch["inputs"]["object"], next);
    assert_ne!(launch["inputs"]["instance"], stops[0]["inputs"]["instance"]);
    let new_home = store.join("objects").join(next.as_str().unwrap());
    std::fs::create_dir_all(&new_home).unwrap();
    assert_eq!(std::fs::read_dir(&new_home).unwrap().count(), 0);
    let marker = new_home.join("new");
    std::fs::write(&marker, "test").unwrap();
    let replay = || {
        std::fs::create_dir(&old_home).unwrap();
        for stop in &stops {
            let mut response = stop["inputs"].clone();
            response["kind"] = json!("stop-instance");
            response["outcome"] = json!("succeeded");
            shell
                .setup_report(stop["invocation"].as_str().unwrap(), response, &start)
                .unwrap();
        }
        assert!(!old_home.exists() && marker.exists());
        assert_eq!(id(&shell, "Agent", "agent", false), next);
    };
    replay();
    let mut response = launch["inputs"].clone();
    response = json!({"kind":"start-instance","instance":response["instance"],"machine":response["machine"],"object":next,"outcome":"succeeded"});
    shell
        .setup_report(ticket.invocation().unwrap(), response, &start)
        .unwrap();
    success(ticket.try_reply().unwrap().unwrap());
    replay();
    success(invoke(
        &shell,
        &observer,
        "management.reconcile.v1",
        json!({"invocation":stops[0]["invocation"],"occurred":true,"checked":"Old Instance absent and retirement verified"}),
    ));
    let inspected = success(invoke(&shell, &observer, "fleet.inspect.v1", args));
    assert_eq!(
        inspected["structuredContent"]["status"]["instance"]["id"],
        launch["inputs"]["instance"]
    );
    assert_eq!(inspected["structuredContent"]["status"]["state"], "ready");
    assert!(marker.exists());
    assert_eq!(observer.stops.lock().unwrap().len(), 2);
}

fn first_start() -> (tempfile::TempDir, Shell) {
    let temp = tempfile::tempdir().unwrap();
    let shell = Shell::open(
        &temp.path().join("store"),
        boundary::context(&repo()).unwrap(),
        Config::default(),
    )
    .unwrap();
    shell.submit(json!({"kind":"first-start","machine":conduitd::local_machine(BTreeMap::new()).unwrap()}), &MissingExecutor).unwrap();
    (temp, shell)
}

fn keyed(shell: &Shell, tool: &str, arguments: Value) -> Value {
    shell.submit(json!({"kind":"invoke","request":{"identity":{"kind":"object","id":id(shell,"Interface","root",false)},"tool":tool,"arguments":arguments},"key":"probe-key"}), &MissingExecutor).unwrap()
}

#[test]
fn verify_records_purge() {
    let (_temp, shell) = first_start();
    let before = shell.state().unwrap();
    let result = invoke(
        &shell,
        &MissingExecutor,
        "management.purge.v1",
        json!({"before":"9999-01-01T00:00:00Z"}),
    );
    let after = shell.state().unwrap();
    assert!(after.records.starts_with(&before.records));
    assert_eq!(after.record_gaps, before.record_gaps);
    assert_eq!(after.invocations, before.invocations);
    assert_eq!(
        result["_meta"][format!("{}reason", shell.context.meta_prefix)],
        "unavailable"
    );
    assert_eq!(
        result["structuredContent"]["diagnostics"][0]["ruleId"],
        "CNF-010"
    );
}

#[test]
fn verify_unissued_instance() {
    let (_temp, shell) = first_start();
    let state = shell.state().unwrap();
    let key = conduit_controller::instances::Key {
        instance: state.records[0]["id"].as_str().unwrap().into(),
        machine: "local".into(),
        provider: "local".into(),
        object: "trial".into(),
        placement: "placement".into(),
        runtime: None,
        epoch: 1,
    };
    assert!(state.allocated_ids.contains(&key.instance));
    assert!(
        conduit_controller::instances::stop_ended(&state, &key)
            .unwrap_err()
            .contains("INST-012")
    );
}

fn register_fleet(shell: &Shell) -> Value {
    let result = success(invoke(
        shell,
        &MissingExecutor,
        "management.register.v1",
        json!({"documents":[{
            "apiVersion":conduit_loader::Specification::read(&repo().join("spec")).unwrap().names().api_version,
            "kind":"Fleet","metadata":{"name":"retirement-trial"},"from":format!("{}#fleet",shell.context.core_package)
        }]}),
    ));
    result["structuredContent"]["objects"][0]["id"].clone()
}

fn retire_fleet(shell: &Shell) -> Value {
    success(keyed(
        shell,
        "management.retire.v1",
        json!({"object":{"kind":"Fleet","name":"retirement-trial"}}),
    ))
}

#[test]
fn verify_key_collision() {
    let (_temp, shell) = first_start();
    register_fleet(&shell);
    retire_fleet(&shell);
    let absent = uuid::Uuid::new_v4().to_string();
    for (tool, args, reason, rule) in [
        (
            "management.reconcile.v1",
            json!({"invocation":absent,"occurred":true,"checked":"verified"}),
            "invalid",
            "OPS-029",
        ),
        (
            "management.reconcile.v1",
            json!({"invocation":absent,"occurred":true,"checked":" "}),
            "invalid",
            "OPS-014",
        ),
        (
            "management.purge.v1",
            json!({"resourceId":absent,"revision":"missing"}),
            "invalid",
            "OPS-029",
        ),
        (
            "management.purge.v1",
            json!({"before":"9999-01-01T00:00:00Z"}),
            "conflict",
            "OPS-010",
        ),
    ] {
        let before = shell.state().unwrap().invocations.len();
        let reply = keyed(&shell, tool, args);
        assert_eq!(
            reply["_meta"][format!("{}reason", shell.context.meta_prefix)],
            reason,
            "{reply}"
        );
        assert_eq!(reply["structuredContent"]["diagnostics"][0]["ruleId"], rule);
        assert_eq!(shell.state().unwrap().invocations.len(), before);
    }
}

#[test]
fn verify_removed_repeat() {
    let (_temp, shell) = first_start();
    let old = register_fleet(&shell);
    let answer = retire_fleet(&shell);
    assert_eq!(
        answer["content"][0]["text"],
        "Shutdown confirmed (LIF-035)."
    );
    let repeat = || {
        let before = shell.state().unwrap();
        assert_eq!(retire_fleet(&shell), answer);
        let after = shell.state().unwrap();
        assert_eq!(after.invocations, before.invocations);
        assert!(
            !after.records[before.records.len()..]
                .iter()
                .any(|r| r["type"] == "invocation-dispatched")
        );
    };
    repeat();
    let fresh = invoke(
        &shell,
        &MissingExecutor,
        "management.retire.v1",
        json!({"object":{"kind":"Fleet","name":"retirement-trial"}}),
    );
    assert_eq!(
        fresh["structuredContent"]["diagnostics"][0]["ruleId"],
        "OPS-029"
    );
    let state = shell.state().unwrap();
    let stone = state
        .tombstones
        .values()
        .find(|s| s["object"]["id"] == old)
        .unwrap();
    success(invoke(
        &shell,
        &MissingExecutor,
        "access.lift.v1",
        json!({"id":stone["id"]}),
    ));
    let new = register_fleet(&shell);
    assert_ne!(old, new);
    repeat();
    assert_eq!(id(&shell, "Fleet", "retirement-trial", false), new);
}

#[test]
fn verify_resolved_ownership() {
    let temp = tempfile::tempdir().unwrap();
    let store = temp.path().join("store");
    let shell = Shell::open(
        &store,
        boundary::context(&repo()).unwrap(),
        Config::default(),
    )
    .unwrap();
    fixture(&shell, false);
    let resource = object(&shell, "Resource", "shared", false);
    let home = store.join("objects").join(resource["id"].as_str().unwrap());
    std::os::unix::fs::symlink("unresolved", &home).unwrap();
    let args = json!({"object":{"kind":"Resource","name":"shared"}});
    let retire = || success(keyed(&shell, "root-workspace.retire.v1", args.clone()));
    let original = retire();
    assert!(
        original["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("uncertain")
    );
    std::fs::remove_file(&home).unwrap();
    std::fs::create_dir(&home).unwrap();
    refused_data(&shell, &MissingExecutor, resource["revision"].clone());
    let inspect = success(invoke(
        &shell,
        &MissingExecutor,
        "root-workspace.inspect.v1",
        args.clone(),
    ));
    assert_eq!(
        inspect["structuredContent"]["status"]["removalBlocker"],
        "resource-data"
    );
    let message = &inspect["structuredContent"]["status"]["removal"];
    assert!(message.as_str().unwrap().contains("purge.v1"), "{message}");
    let fresh = success(invoke(
        &shell,
        &MissingExecutor,
        "root-workspace.retire.v1",
        args.clone(),
    ));
    assert_eq!(
        fresh["content"][0]["text"],
        format!(
            "Shutdown confirmed (LIF-035). {}",
            message.as_str().unwrap()
        )
    );
    assert_eq!(retire(), original);
}
