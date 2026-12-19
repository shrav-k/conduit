mod package_target;
mod plan_apply_support;

use conduitd::{Config, Result, sign_in::Person, value};
use plan_apply_support::{Controller, cli::*, result};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    path::Path,
    process::{Output, Stdio},
    sync::{Arc, Mutex},
};

const CORE: &str = "github.com/shrav-k/conduit/core";
const API: &str = "github.com/shrav-k/conduit/v0";
const OLD: &str = "fixture old account";
const NEW: &str = "fixture new account";
const HOME: &str = "fixture home directory";
const WARNING: &str = "A value is not secret: the controller keeps it as configuration, conduit inspect and conduit value list --show show it, and conduit records exports it. A password or token goes on a secret Resource, named by a secret reference (SEC-001), never in a value.";
const NOT_TERMINAL: &str = "conduit value set: reads the value from your terminal, and standard input is not a terminal; a new value Resource requires a signed creation proposal and separate root confirmation (PRP-001, ACC-057); nothing was read or sent";

struct Script<'a> {
    answers: VecDeque<&'a str>,
    transcript: Vec<String>,
    asked: usize,
    invalid_at: Option<usize>,
}

impl Person for Script<'_> {
    fn ask(&mut self, prompt: &str) -> Result<Option<String>> {
        self.asked += 1;
        self.transcript.push(prompt.into());
        if self.invalid_at == Some(self.asked) {
            use std::io::BufRead;
            let mut line = String::new();
            let mut bytes = std::io::Cursor::new([0xff, b'\n']);
            return bytes
                .read_line(&mut line)
                .map(|_| Some(line))
                .map_err(|error| format!("could not read the terminal: {error}"));
        }
        Ok(self.answers.pop_front().map(str::to_owned))
    }

    fn tell(&mut self, line: &str) {
        self.transcript.push(line.into());
    }

    fn open(&mut self, _: &str) -> Result<()> {
        panic!("value never opens a browser")
    }
}

async fn scripted(
    controller: &Controller,
    arguments: &[&str],
    terminal: bool,
    answers: &[&str],
) -> (i32, String, Vec<String>, usize) {
    let mut arguments: Vec<_> = arguments.iter().map(|arg| arg.to_string()).collect();
    arguments.extend([
        "--store".into(),
        controller.directory().to_str().unwrap().into(),
    ]);
    let mut person = Script {
        answers: answers.iter().copied().collect(),
        transcript: Vec::new(),
        asked: 0,
        invalid_at: None,
    };
    let mut output = Vec::new();
    let code = value::run(&arguments, &mut person, terminal, &mut output).await;
    (
        code,
        String::from_utf8(output).unwrap(),
        person.transcript,
        person.asked,
    )
}

fn no_values(output: &str) {
    for text in [OLD, NEW, HOME] {
        assert!(!output.contains(text), "a value appeared on stdout");
    }
}

async fn call(controller: &Controller, tool: &str, arguments: Value) -> Value {
    let reply = result(&controller.call(tool, arguments, None).await);
    assert_eq!(
        reply["outcome"], "succeeded",
        "{tool}: {}",
        reply["diagnostics"]
    );
    reply
}

fn object(name: &str) -> Value {
    json!({"kind":"Resource","name":name})
}

async fn inspect(controller: &Controller, name: &str) -> Value {
    call(
        controller,
        "core.inspect.v1",
        json!({"object":object(name)}),
    )
    .await
}

async fn register(controller: &Controller, name: &str, text: &str, machine: Option<&str>) -> Value {
    let mut args = json!({"value":text});
    if let Some(machine) = machine {
        args["on-machine"] = json!({"kind":"Machine","name":machine});
    }
    call(controller, "management.register.v1", json!({"documents":[{
        "apiVersion":API,"kind":"Resource","metadata":{"name":name},"from":format!("{CORE}#value"),
        "owner":"core","arguments":args,
    }]})).await;
    inspect(controller, name).await["id"].clone()
}

async fn worker(controller: &Controller, source: &str) -> Value {
    call(controller, "management.register.v1", json!({
        "manifest":{"apiVersion":API,"address":"example.org/conformance/value-cli-worker"},
        "documents":[
            {"apiVersion":API,"kind":"Type","metadata":{"name":"worker.v1"},"spec":{
                "family":"Resource","machine":"none","schema":{"type":"object","properties":{"account":{"type":"string"}},
                "required":["account"],"additionalProperties":false}
            }},
            {"apiVersion":API,"kind":"Resource","metadata":{"name":"worker-t"},"spec":{
                "type":"#worker.v1","inputs":{"account":{"schema":{"type":"string"},"to":["/config/account"]}}
            }},
            {"apiVersion":API,"kind":"Resource","metadata":{"name":"worker"},"owner":"core","from":"#worker-t",
             "values":{"account":object(source)}}
        ]
    })).await;
    inspect(controller, "worker").await
}

async fn tombstone(controller: &Controller, name: &str) -> Value {
    let listed = call(controller, "management.list.v1", json!({})).await;
    listed["tombstones"]
        .as_array()
        .unwrap()
        .iter()
        .find(|stone| stone["object"]["kind"] == "Resource" && stone["object"]["name"] == name)
        .expect("expected Resource tombstone")
        .clone()
}

fn tombstone_refusal(store: &Path, stone: &Value) -> String {
    let id = stone["id"].as_str().unwrap();
    let old = stone["object"]["id"].as_str().unwrap();
    let name = stone["object"]["name"].as_str().unwrap();
    let pool = stone["owner"]["name"].as_str().unwrap();
    let time = stone["time"].as_str().unwrap();
    let cause = &stone["cause"];
    format!(
        "conduit value set: Tombstone id={id} of Resource/{name} id={old}, owned by Pool/{pool}, retired at {time} (cause {cause}), holds the name; to reuse the name, lift it as root first: conduit call --store '{}' access.lift.v1 '{{\"id\":\"{id}\"}}', then run conduit value set {name} again; nothing was read or sent",
        store.display()
    )
}

fn url(controller: &Controller) -> String {
    Config::for_store(&controller.directory())
        .unwrap()
        .controller_url
}

fn binary_value(controller: &Controller, args: &[&str]) -> Output {
    let directory = tempfile::tempdir_in(conduitd::store_checks::socket_root()).unwrap();
    let config = tempfile::tempdir_in(conduitd::store_checks::socket_root()).unwrap();
    tokio::task::block_in_place(|| tool(controller, directory.path(), config.path(), args))
}

const NEED: &str = "conduit value set: PRP-001 and ACC-057 require a signed creation proposal and separate root value confirmation. Nothing was retired or saved.";

// The old multi-request replacement could fail after retirement or lift.
// No prefix of that sequence may now reach the controller.
async fn check_save_faults() {
    let controller = Controller::start().await;
    let old = register(&controller, "acct", OLD, None).await;
    let calls = Arc::new(Mutex::new(Vec::new()));
    let observed = calls.clone();
    let intercept = move |tool: &str, reply: Value| {
        observed.lock().unwrap().push(tool.to_owned());
        reply
    };
    let (code, output, transcript, asked) = conduitd::client_api::fixture::RESPONSE
        .scope(
            Box::new(intercept),
            scripted(&controller, &["set", "acct"], true, &[NEW, "y"]),
        )
        .await;
    assert_eq!((code, asked), (2, 1));
    assert_eq!(transcript.last().unwrap(), NEED);
    assert!(output.is_empty());
    assert!(
        calls
            .lock()
            .unwrap()
            .iter()
            .all(|tool| tool.ends_with(".list.v1") || tool.ends_with(".inspect.v1"))
    );
    assert_eq!(inspect(&controller, "acct").await["id"], old);
    controller.close().await;
}

async fn signed_replacement(controller: &Controller, old: &Value) -> Value {
    let sent = call(controller, "management.propose-creation.v1", json!({"action":"propose",
        "replaceValue":old,"documents":[{"apiVersion":API,"kind":"Resource","metadata":{"name":"acct"},
        "from":format!("{CORE}#value"),"owner":"core","arguments":{"value":NEW}}]})).await;
    let applied = call(
        controller,
        "management.approve-creation.v1",
        json!({
        "action":"approve","proposalId":sent["proposalId"],"revision":sent["revision"]}),
    )
    .await;
    assert_eq!(applied["state"], "applied");
    let current = inspect(controller, "acct").await;
    assert_eq!(current["declared"]["config"]["value"], NEW);
    current["id"].clone()
}

async fn check_local_faults(controller: &Controller) {
    let missing = tempfile::tempdir_in(conduitd::store_checks::socket_root()).unwrap();
    let before = controller.write_requests();
    let mut failures = Vec::new();
    for (store, invalid_at, wanted) in [
        (
            missing.path().to_owned(),
            None,
            "store is not initialized; run conduitd controller init",
        ),
        (
            controller.directory(),
            Some(1),
            "could not read the terminal:",
        ),
    ] {
        let mut person = Script {
            answers: [NEW, "y"].into(),
            transcript: Vec::new(),
            asked: 0,
            invalid_at,
        };
        let mut output = Vec::new();
        let args = vec![
            "set".into(),
            "acct".into(),
            "--store".into(),
            store.to_str().unwrap().into(),
        ];
        let code = value::run(&args, &mut person, true, &mut output).await;
        let error = person.transcript.last().unwrap();
        assert!(error.contains(wanted));
        assert!(output.is_empty());
        assert_eq!(controller.write_requests(), before);
        if code != 2 || !error.ends_with("; nothing was sent") {
            failures.push(format!("{invalid_at:?}: status={code}, {error}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn value_set_requires_approval_even_on_y_and_keeps_typed_input_private() {
    let controller = Controller::start().await;
    check_local_faults(&controller).await;
    let typed = "  fixture \"quoted\" account  ";
    let before = controller.write_requests();
    for answer in ["n", "YES"] {
        let (code, output, transcript, asked) =
            scripted(&controller, &["set", "acct"], true, &[typed, answer]).await;
        assert_eq!((code, asked), (2, 1));
        assert!(output.is_empty());
        assert_eq!(
            transcript,
            [WARNING, "Type the value of acct, then Enter: ", NEED]
        );
        assert_eq!(controller.write_requests(), before);
    }
    let id = register(&controller, "acct", typed, None).await;
    let held = inspect(&controller, "acct").await;
    assert_eq!(held["declared"]["config"]["value"], typed);
    assert_eq!(held["id"], id);
    let before = controller.write_requests();
    let (code, output, transcript, asked) =
        scripted(&controller, &["set", "none"], true, &[]).await;
    assert_eq!((code, asked), (2, 1));
    assert!(output.is_empty());
    assert_eq!(
        transcript.last().unwrap(),
        "conduit value set: no value was read: standard input ended; nothing was sent"
    );
    assert_eq!(controller.write_requests(), before);
    controller.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn value_set_preserves_predecessor_until_signed_replacement() {
    let controller = Controller::start().await;
    let old = register(&controller, "acct", OLD, None).await;
    worker(&controller, "acct").await;
    let (code, output, transcript, asked) =
        scripted(&controller, &["set", "acct"], true, &[NEW, "y"]).await;
    assert_eq!((code, asked), (2, 1));
    assert!(output.is_empty());
    let old_id = old.as_str().unwrap();
    assert_eq!(
        transcript[1],
        format!(
            "acct holds {old_value} (not tied to a Machine) as Resource/acct id={old_id} and fills [Resource/worker /config/account]; each keeps {old_value} until it is replaced (OBJ-010)",
            old_value = json!(OLD)
        )
    );
    assert_eq!(transcript.last().unwrap(), NEED);
    assert_eq!(inspect(&controller, "acct").await["id"], old);
    let new = signed_replacement(&controller, &old).await;
    let id = new.as_str().unwrap();
    assert_ne!(id, old_id);
    call(
        &controller,
        "core.set-up.v1",
        json!({"object":object("acct")}),
    )
    .await;
    let held = inspect(&controller, "worker").await;
    assert_eq!(held["declared"]["config"]["account"], OLD);
    assert_eq!(held["values"]["/config/account"]["id"], old);
    let listed = call(&controller, "management.list.v1", json!({})).await;
    assert!(
        listed["tombstones"]
            .as_array()
            .unwrap()
            .iter()
            .all(|stone| stone["object"]["name"] != "acct")
    );
    let before = controller.write_requests();
    let (code, output, _, asked) = scripted(&controller, &["set", "acct"], true, &[NEW]).await;
    assert_eq!((code, asked), (0, 1));
    assert_eq!(
        output,
        format!(
            "unchanged Resource/acct id={id}: the controller holds this value and Machine; nothing was sent\n"
        )
    );
    no_values(&output);
    assert_eq!(controller.write_requests(), before);
    controller.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn value_set_refuses_before_it_reads_a_value() {
    let controller = Controller::start().await;
    register(&controller, "acct", OLD, None).await;
    worker(&controller, "acct").await;
    call(
        &controller,
        "management.register.v1",
        json!({"documents":[{
            "apiVersion":API,"kind":"Resource","metadata":{"name":"value-t"},
            "spec":{"type":format!("{CORE}#value.v1")}
        }]}),
    )
    .await;
    let before = controller.write_requests();
    for (args, terminal, wanted) in [
        (vec!["set","Bad"],true,"conduit value set: \"Bad\" is not a name.v1; nothing was read or sent".to_owned()),
        (vec!["set","x","--machine","missing"],true,"conduit value set: root sees no Machine named \"missing\"; its Machines are [local]; nothing was read or sent".into()),
        (vec!["set","worker"],true,"conduit value set: Resource/worker exists with Type example.org/conformance/value-cli-worker#worker.v1, not value.v1; choose another name; nothing was read or sent".into()),
        (vec!["set","worker-t"],true,"conduit value set: Resource/worker-t exists with Type #worker.v1, not value.v1; choose another name; nothing was read or sent".into()),
        (vec!["set","value-t"],true,"conduit value set: Resource/value-t is a template, not a value object; choose another name; nothing was read or sent".into()),
        (vec!["set","x"],false,NOT_TERMINAL.into()),
    ] {
        let (code, output, transcript, asked) = scripted(&controller,&args,terminal,&[NEW,"y"]).await;
        assert_eq!((code,asked),(2,0));
        assert!(output.is_empty());
        assert_eq!(transcript,[wanted]);
        assert_eq!(controller.write_requests(), before);
    }
    let dir = tempfile::tempdir_in(conduitd::store_checks::socket_root()).unwrap();
    let config = tempfile::tempdir_in(conduitd::store_checks::socket_root()).unwrap();
    let piped = tokio::task::block_in_place(|| {
        binary(dir.path(), config.path())
            .args(["value", "set", "x", "--store"])
            .arg(controller.directory())
            .stdin(Stdio::piped())
            .output()
            .unwrap()
    });
    assert_eq!(piped.status.code(), Some(2));
    assert!(piped.stdout.is_empty());
    assert_eq!(
        String::from_utf8(piped.stderr).unwrap(),
        format!("{NOT_TERMINAL}\n")
    );
    for (text, wanted) in [
        (
            "",
            "conduit value set: the value is empty; nothing was sent",
        ),
        (
            "é\u{0085}x",
            "conduit value set: the value holds a control character at character 2; a value is one line of text; nothing was sent",
        ),
    ] {
        let (code, output, transcript, asked) =
            scripted(&controller, &["set", "x"], true, &[text, "y"]).await;
        assert_eq!((code, asked), (2, 1));
        assert!(output.is_empty());
        assert_eq!(transcript.last().unwrap(), wanted);
    }
    assert_eq!(controller.write_requests(), before);
    call(
        &controller,
        "core.retire.v1",
        json!({"object":object("worker")}),
    )
    .await;
    let stone = tombstone(&controller, "worker").await;
    let before = controller.write_requests();
    let (code, output, transcript, asked) =
        scripted(&controller, &["set", "worker"], true, &[NEW, "y"]).await;
    assert_eq!((code, asked), (2, 0));
    assert!(output.is_empty());
    assert_eq!(
        transcript,
        [tombstone_refusal(&controller.directory(), &stone)]
    );
    assert_eq!(controller.write_requests(), before);
    controller.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn value_set_sets_up_a_registered_value_and_tells_a_failed_set_up() {
    check_save_faults().await;
    let controller = Controller::start().await;
    let id = register(&controller, "acct", OLD, None).await;
    let id = id.as_str().unwrap();
    let (code, output, transcript, asked) =
        scripted(&controller, &["set", "acct"], true, &[OLD, "y"]).await;
    assert_eq!((code, asked), (0, 2));
    assert_eq!(
        transcript.last().unwrap(),
        &format!(
            "Resource/acct id={id} holds this value and Machine but is not set up; set it up as root in the controller at {}? [y/N] ",
            url(&controller)
        )
    );
    assert_eq!(
        output,
        format!(
            "1 core.set-up.v1 Resource/acct outcome=succeeded\nsaved Resource/acct id={id} machine=-\n"
        )
    );
    no_values(&output);
    let (code, output, _, asked) = scripted(&controller, &["set", "acct"], true, &[OLD]).await;
    assert_eq!((code, asked), (0, 1));
    assert_eq!(
        output,
        format!(
            "unchanged Resource/acct id={id}: the controller holds this value and Machine; nothing was sent\n"
        )
    );

    controller.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn value_list_names_machines_and_fills_and_values_only_with_show() {
    let controller = Controller::start().await;
    let acct = register(&controller, "acct", OLD, None).await;
    let home = register(&controller, "home", HOME, Some("local")).await;
    worker(&controller, "acct").await;
    let fills = json!([{"kind":"Resource","name":"worker","place":"/config/account"}]);
    let rows = [
        json!({"fills":fills,"id":acct,"live":true,"name":"acct","machine":null}),
        json!({"fills":[],"id":home,"live":true,"name":"home","machine":"local"}),
    ];
    for show in [false, true] {
        let arguments: &[&str] = if show {
            &["value", "list", "--show"]
        } else {
            &["value", "list"]
        };
        let output = binary_value(&controller, arguments);
        assert_eq!(
            output.status.code(),
            Some(0),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let mut wanted = rows.clone();
        if show {
            wanted[0]["value"] = json!(OLD);
            wanted[1]["value"] = json!(HOME);
        } else {
            no_values(stdin_free(&output));
        }
        assert_eq!(
            stdin_free(&output),
            format!("{}\n{}\n", wanted[0], wanted[1])
        );
    }
    let id = signed_replacement(&controller, &acct).await;
    let output = binary_value(&controller, &["value", "list"]);
    assert_eq!(output.status.code(), Some(0));
    no_values(stdin_free(&output));
    assert_eq!(
        stdin_free(&output),
        format!(
            "{}\n{}\n{}\n",
            json!({"fills":fills,"id":acct,"live":false,"name":null,"machine":null}),
            json!({"fills":[],"id":id,"live":true,"name":"acct","machine":null}),
            rows[1]
        )
    );
    controller.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn value_unset_refuses_while_an_object_names_it() {
    let controller = Controller::start().await;
    register(&controller, "acct", OLD, None).await;
    let home = register(&controller, "home", HOME, None).await;
    worker(&controller, "acct").await;
    let before = controller.write_requests();
    let output = binary_value(&controller, &["value", "unset", "acct"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    assert_eq!(
        String::from_utf8(output.stderr).unwrap(),
        "conduit value unset: Resource/acct fills [Resource/worker /config/account]; each keeps its value until it is replaced or retired, so a value an object names is not retired; retire or replace each, then unset again; nothing was sent\n"
    );
    assert_eq!(controller.write_requests(), before);
    let output = binary_value(&controller, &["value", "unset", "home"]);
    assert_eq!(output.status.code(), Some(0));
    no_values(stdin_free(&output));
    let id = home.as_str().unwrap();
    assert_eq!(
        stdin_free(&output),
        format!(
            "1 core.retire.v1 Resource/home outcome=succeeded\nunset Resource/home id={id}: retired; its tombstone holds the name until root lifts it with access.lift.v1; conduit value set home then registers it again\n"
        )
    );
    let list = binary_value(&controller, &["value", "list"]);
    assert_eq!(list.status.code(), Some(0));
    assert!(!stdin_free(&list).contains("\"name\":\"home\""));
    let stone = tombstone(&controller, "home").await;
    let before = controller.write_requests();
    let (code, output, transcript, asked) =
        scripted(&controller, &["set", "home"], true, &[HOME, "y"]).await;
    assert_eq!((code, asked), (2, 0));
    assert!(output.is_empty());
    assert_eq!(
        transcript,
        [tombstone_refusal(&controller.directory(), &stone)]
    );
    assert_eq!(controller.write_requests(), before);
    call(&controller, "access.lift.v1", json!({"id":stone["id"]})).await;
    let (code, output, _, _) = scripted(&controller, &["set", "home"], true, &[HOME, "y"]).await;
    assert_eq!(code, 2);
    assert!(output.is_empty());
    let new_id = register(&controller, "home", HOME, None).await;
    assert_ne!(new_id, home);
    let before = controller.write_requests();
    let absent = binary_value(&controller, &["value", "unset", "absent"]);
    assert_eq!(absent.status.code(), Some(2));
    assert!(absent.stdout.is_empty());
    assert_eq!(
        String::from_utf8(absent.stderr).unwrap(),
        "conduit value unset: root sees no value Resource named absent; conduit value list names those it sees; nothing was sent\n"
    );
    assert_eq!(controller.write_requests(), before);
    controller.close().await;
}

#[tokio::test]
async fn value_set_machine_resolves_the_authored_name() {
    let controller = Controller::start().await;
    let (code, output, _, asks) = scripted(
        &controller,
        &["set", "path", "--machine", "local"],
        true,
        &["/work", "y"],
    )
    .await;
    assert_eq!((code, asks), (2, 1), "{output}");
    assert!(output.is_empty());
    register(&controller, "path", "/work", Some("local")).await;
    let held = inspect(&controller, "path").await;
    assert_eq!(held["declared"]["config"]["machine"]["kind"], "Machine");
    assert!(held["declared"]["config"]["machine"]["id"].is_string());
    assert_eq!(held["declared"]["config"]["value"], "/work");
}
