//! The client and controller run without either private receiver.
mod conduitd_support;
#[allow(dead_code)]
#[path = "../src/fixtures.rs"]
mod fixtures;
mod wait_support;

include!("secrets/support.rs");

fn configure(shell: &mut Shell) {
    assert!(!shell.context.own_launch_receiver);
    assert!(!shell.context.credential_enforcer);
}

// V-17a S4 and SEC-010: this build registers no enforcer for a consumer's
// credential, and the `store-checks` feature that every test build turns on
// does not change that. A worker whose git Conduit targets a repository with
// a credential cannot start: its credential read is decided and recorded,
// never sent, and the run part reports unavailable naming SEC-010 and the
// route. Driven through the signed client fixture's `call`.
#[test]
fn a_consumer_s_credential_is_not_read_without_an_enforcer() {
    let repository = repository();
    let parent = tempfile::tempdir_in(conduitd::store_checks::socket_root()).unwrap();
    // Clear inherited setgid before init creates its private directories (D-36).
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(parent.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let store = parent.path().join("store");
    let markers = ["credential-marker-17a"];
    let port = test_endpoint(&store, &markers);
    let mut controller = Controller::new(&store, &repository, port);
    assert!(!controller.shell.context.credential_enforcer);
    let core = controller.shell.context.core_package.clone();
    let api = controller.shell.context.templates["root-management"]["apiVersion"].clone();
    let doc = |kind: &str, name: &str, body: Value| {
        let mut d = json!({"apiVersion":api,"kind":kind,"metadata":{"name":name}});
        for (k, v) in body.as_object().unwrap() {
            d[k] = v.clone();
        }
        d
    };
    let conduit = |name: &str, from: &str, consumer: &str, target: &str| {
        doc(
            "Conduit",
            name,
            json!({"from":from,"consumer":{"kind":"Resource","name":consumer},
                "target":{"kind":"Resource","name":target}}),
        )
    };
    let mut project = project(&repository);
    project.manifest.as_mut().unwrap()["implementations"]["worker-exec"] =
        json!({"implements":["#probe.v1"],"command":["/fixture/worker"]});
    project.documents.extend([
        doc(
            "Type",
            "repository.v1",
            json!({"spec":{"family":"Resource","machine":"none","offers":[],"requires":[],
                "protocols":{"git":{}},"schema":{"type":"object","required":["repository"],
                "additionalProperties":false,"properties":{"repository":{"type":"string"},
                "credential":{"anyOf":[{"$ref":format!("{core}#secret-reference.v1")},
                {"type":"null"}]}}}}}),
        ),
        doc(
            "Type",
            "worker.v1",
            json!({"spec":{"family":"Resource",
                "machine":{"kinds":["computer"],"platforms":["darwin/arm64","linux/amd64","linux/arm64"]},
                "schema":{"type":"object"},"protocols":{"mcp":{}},"offers":["#probe-capability.v1"],
                "implementation":{"#probe.v1":"#worker-exec"}}}),
        ),
        doc("Resource", "worker-t", json!({"spec":{"type":"#worker.v1"}})),
        doc(
            "Conduit",
            "read-repository",
            json!({"spec":{"protocol":"git","operations":["fetch"]}}),
        ),
        doc(
            "Resource",
            "worker",
            json!({"from":"worker-t","owner":"demo","machine":"local"}),
        ),
        doc(
            "Resource",
            "source-t",
            json!({"spec":{"type":"#repository.v1","config":{
                "repository":"https://code.example.org/team/source.git",
                "credential":{"kind":"Resource","name":"fixture-secret"}}}}),
        ),
        doc(
            "Resource",
            "source",
            json!({"from":"source-t","owner":"demo"}),
        ),
        conduit("checkout", "read-repository", "worker", "source"),
        conduit("source-credential", "secret-read", "source", "fixture-secret"),
    ]);
    register(&controller.shell, project, &markers);
    controller.serve(port);
    setup(&store, &markers, "Resource", "fixture-secret", true);
    for name in ["checkout", "source-credential"] {
        let arguments = json!({"conduit":name}).to_string();
        cli(
            &store,
            &markers,
            &["call", "access.open.v1", &arguments],
            true,
        );
    }
    let worker = locate(&controller.shell, "Resource", "worker");
    let refused = setup(&store, &markers, "Resource", "worker", false);
    let prefix = &controller.shell.context.meta_prefix;
    assert_eq!(refused["_meta"][format!("{prefix}outcome")], "failed");
    assert_eq!(
        refused["structuredContent"]["diagnostics"][0]["ruleId"],
        "OPS-022"
    );
    let invocation = &refused["_meta"][format!("{prefix}invocation")];
    let record = ended_read(&controller.shell, "reason", "unavailable");
    assert_eq!(record["data"]["ruleId"], "SEC-010");
    assert_eq!(record["data"]["dispatched"], false);
    assert_eq!(
        record["data"]["consumer"],
        locate(&controller.shell, "Resource", "source")["id"]
    );
    let state = controller.shell.state().unwrap();
    assert!(!state.records.iter().any(|r| {
        r["type"] == "invocation-dispatched"
            && r["data"]["invocation"] == record["data"]["invocation"]
    }));
    assert_eq!(controller.run_intents(&worker["id"]), 0);
    // The signed reply carries only the deciding diagnostic. The route is
    // recorded on the run part of this setup.
    let setup = state
        .invocations
        .iter()
        .find(|v| v["id"] == *invocation)
        .expect("the returned invocation identifies the worker setup");
    let run = setup["setup"]["parts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|part| part["name"] == "run")
        .expect("the worker setup has a run part");
    assert_eq!(run["outcome"], "unavailable");
    let diagnostic = &run["diagnostics"][0];
    assert_eq!(diagnostic["ruleId"], "SEC-010");
    let text = diagnostic["message"]["text"].as_str().unwrap();
    for name in [
        "worker",
        "checkout",
        "source",
        "source-credential",
        "LIF-044",
    ] {
        assert!(text.contains(name), "{name} missing from {text}");
    }
    scan(&store, &markers);
    drop(controller);
}
