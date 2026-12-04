use conduit_core::{State, access::PublicationView, schemas};
use conduit_shell::{MissingExecutor, Shell, boundary, server};
use root_adopts_probe::{
    Result, established, is_client_operation, make_double, management, older_store, repository,
};
use serde_json::{Value, json};
use std::{fs, path::Path};

fn emit(arm: &str, step: &str, observed: Value) {
    println!("{}", json!({"arm":arm,"step":step,"observed":observed}));
}

fn root(shell: &Shell) -> Result<String> {
    shell
        .state()?
        .objects
        .iter()
        .find(|o| o["kind"] == "Interface" && o["name"] == "root" && o.get("spec").is_none())
        .and_then(|o| o["id"].as_str())
        .map(str::to_owned)
        .ok_or("root absent".into())
}

fn reference(value: &Value) -> &Value {
    value.get("id").unwrap_or(value)
}

fn named(state: &State, value: &Value) -> Value {
    if value.is_null() {
        return Value::Null;
    }
    state
        .objects
        .iter()
        .chain(state.tombstones.values())
        .find(|o| &o["id"] == reference(value))
        .map(|o| json!({"kind":o["kind"],"name":o["name"]}))
        .unwrap_or_else(|| {
            if value.get("kind").is_some() || value.get("name").is_some() {
                json!({"kind":value["kind"],"name":value["name"]})
            } else {
                json!({"unresolved":true})
            }
        })
}

fn provenance(state: &State, value: &Value) -> Value {
    if value.is_null() {
        return Value::Null;
    }
    let mut out = json!({});
    if let Some(cause) = value.get("cause") {
        out["cause"] = cause.clone();
    }
    for field in ["actor", "sentBy"] {
        if let Some(actor) = value.get(field) {
            out[field] = named(state, actor);
        }
    }
    if let Some(invocation) = value.get("invocation") {
        out["invocation"] = invocation.clone();
    }
    if let Some(through) = value.get("openedThrough") {
        out["openedThrough"] = through
            .as_array()
            .map(|list| json!(list.iter().map(|v| named(state, v)).collect::<Vec<_>>()))
            .unwrap_or_else(|| named(state, through));
    }
    out
}

fn records(shell: &Shell, start: usize) -> Result<Value> {
    let state = shell.state()?;
    Ok(json!(state.records.iter().skip(start).map(|record| {
        let data = &record["data"];
        let conduit = state.objects.iter().chain(state.tombstones.values()).find(|o| &o["id"] == reference(&data["conduit"]));
        json!({"kind":record["type"],"actor":named(&state, &data["actor"]),"caller":named(&state, &data["caller"]),"operation":data["operation"],"conduit":named(&state, &data["conduit"]),"provenance":provenance(&state, &conduit.map(|o| o["provenance"].clone()).unwrap_or(Value::Null))})
    }).collect::<Vec<_>>()))
}

// Only allowlisted reply fields leave the process; never print inputs or client files.
fn summary(shell: &Shell, reply: &Value) -> Value {
    let prefix = &shell.context.meta_prefix;
    let metadata = reply
        .get("_meta")
        .or_else(|| reply.pointer("/error/data"))
        .unwrap_or(&Value::Null);
    let diagnostics = reply.pointer("/structuredContent/diagnostics").or_else(|| reply.pointer("/error/data/diagnostics")).and_then(Value::as_array).map(|items| items.iter().map(|d| json!({"ruleId":d["ruleId"],"message":d["message"]["text"].as_str().or_else(|| d["message"].as_str()).unwrap_or("").chars().take(300).collect::<String>()})).collect::<Vec<_>>()).unwrap_or_default();
    json!({"submitted":true,"outcome":metadata[format!("{prefix}outcome")],"reason":metadata[format!("{prefix}reason")],"diagnostics":diagnostics})
}

fn call(shell: &Shell, tool: &str, arguments: Value) -> Result<(Value, Value)> {
    let start = shell.state()?.records.len();
    let reply = shell.submit(json!({"kind":"invoke","request":{"identity":{"kind":"instance","id":root(shell)?},"tool":tool,"arguments":arguments}}), &MissingExecutor);
    let (mut observed, raw) = match reply {
        Ok(reply) => (summary(shell, &reply), reply),
        Err(error) => (json!({"submitted":true,"engine_error":error}), Value::Null),
    };
    observed["tool"] = json!(tool);
    observed["records"] = records(shell, start)?;
    Ok((observed, raw))
}

fn publication(shell: &Shell, all_management: bool) -> Result<Value> {
    let state = shell.state()?;
    let consumer = root(shell)?;
    let view = PublicationView::new(&state, &shell.context);
    let mut conduits = Vec::new();
    let mut tools = Vec::new();
    let mut entries = Vec::new();
    for path in state.objects.iter().filter(|o| {
        o["kind"] == "Conduit" && reference(&o["consumer"]) == &consumer && o["open"] == true
    }) {
        conduits.push(json!({"name":path["name"],"local_name":path["local_name"],"operations":path["operations"],"provenance":provenance(&state, &path["provenance"])}));
        let operations = path["operations"].as_array().ok_or("operations absent")?;
        if !operations
            .iter()
            .any(|o| o.as_str().is_some_and(is_client_operation))
            && !(all_management && path["local_name"] == "management")
        {
            continue;
        }
        for operation in operations {
            let op = operation.as_str().ok_or("operation not a string")?;
            match schemas::publish(
                &view,
                &consumer,
                path["id"].as_str().ok_or("Conduit ID absent")?,
                op,
                &shell.context,
            ) {
                Ok((definition, decision)) => {
                    if let Some(name) = definition["tool"]["name"].as_str() {
                        tools.push(name.to_owned());
                    }
                    entries.push(json!({"conduit":path["name"],"operation":operation,"name":definition["tool"]["name"],"reason":definition["reason"],"action":decision.action,"promises":decision.promises}));
                }
                Err(error) => entries.push(
                    json!({"conduit":path["name"],"operation":operation,"engine_error":error}),
                ),
            }
        }
    }
    Ok(
        json!({"open_conduits":conduits,"published_tools":tools,"management_admit_published":tools.iter().any(|t| t == "management.admit-client.v1"),"publications":entries}),
    )
}

fn clients(shell: &Shell, path: &Path) -> Result<Value> {
    let (inspect, reply) = call(
        shell,
        "management.inspect.v1",
        json!({"object":{"kind":"Interface","name":"root"}}),
    )?;
    let count = fs::read_dir(path.join("clients"))
        .map(|entries| entries.count())
        .unwrap_or(0);
    Ok(
        json!({"file_count":count,"inspect":inspect,"status_clients":reply["structuredContent"]["status"]["clients"]}),
    )
}

fn arm_a() -> Result<Value> {
    let directory = tempfile::tempdir().map_err(|_| "scratch creation failed")?;
    let (shell, _before, after) = older_store(directory.path())?;
    let (answer, _) = call(
        &shell,
        "management.admit-client.v1",
        json!({"interface":"root","name":"app"}),
    )?;
    emit(
        "A",
        "A0",
        json!({"store":"<store>","management_operations":after["operations"],"call":answer}),
    );
    if answer["outcome"] != "refused" && answer["reason"] != "refused" {
        for step in 1..=6 {
            emit(
                "A",
                &format!("A{step}"),
                json!({"submitted":false,"skipped":"A0 did not refuse; older store not modelled"}),
            );
        }
        return Ok(answer);
    }
    let api = shell.context.templates["root-management"]["apiVersion"].clone();
    let core = &shell.context.core_package;
    let documents = json!([
        {"apiVersion":api,"kind":"Conduit","metadata":{"name":"client-operations"},"spec":{"capability":format!("{core}#object-management.v1"),"operations":[format!("{core}#admit-client.v1"),format!("{core}#remove-client.v1")]}},
        {"apiVersion":api,"kind":"Conduit","metadata":{"name":"clients"},"from":"client-operations","consumer":{"kind":"Interface","name":"root"},"target":{"kind":"Resource","name":"management"}}
    ]);
    let (registration, _) = call(
        &shell,
        "management.register.v1",
        json!({"documents":documents}),
    )?;
    let registered = registration["outcome"] == "succeeded";
    emit("A", "A1", registration);
    if registered {
        emit(
            "A",
            "A2",
            call(&shell, "access.open.v1", json!({"conduit":"clients"}))?.0,
        );
    } else {
        emit(
            "A",
            "A2",
            json!({"submitted":false,"skipped":"registration did not succeed"}),
        );
    }
    let published = publication(&shell, false)?;
    emit("A", "A3", published.clone());
    let mut calls = Vec::new();
    for operation in ["admit-client.v1", "remove-client.v1"] {
        for tool in published["published_tools"]
            .as_array()
            .ok_or("tool list absent")?
            .iter()
            .filter_map(Value::as_str)
            .filter(|t| t.ends_with(operation))
        {
            let (answer, _) = call(&shell, tool, json!({"interface":"root","name":"app"}))?;
            calls.push(json!({"call":answer,"clients":clients(&shell, directory.path())?}));
        }
    }
    emit(
        "A",
        "A4",
        json!({"calls":calls,"submitted":!calls.is_empty()}),
    );
    let context = shell.context.clone();
    let config = shell.config.clone();
    let start = shell.state()?.records.len();
    drop(shell);
    match Shell::open(directory.path(), context, config) {
        Ok(shell) => {
            emit(
                "A",
                "A5",
                json!({"opened":true,"publication":publication(&shell, false)?,"records":records(&shell, start)?}),
            );
            let close = if registered {
                call(&shell, "access.close.v1", json!({"conduit":"clients"}))?.0
            } else {
                json!({"submitted":false,"skipped":"registration did not succeed"})
            };
            emit(
                "A",
                "A6",
                json!({"close":close,"publication":publication(&shell, false)?}),
            );
        }
        Err(error) => {
            emit("A", "A5", json!({"opened":false,"engine_error":error}));
            emit(
                "A",
                "A6",
                json!({"submitted":false,"skipped":"restart did not open"}),
            );
        }
    }
    directory.close().map_err(|_| "scratch cleanup failed")?;
    Ok(answer)
}

fn arm_b(a0: Value) -> Result<()> {
    let double = tempfile::tempdir().map_err(|_| "double scratch failed")?;
    let edits = make_double(double.path())?;
    let context = match boundary::context(double.path()) {
        Ok(context) => {
            emit("B", "B0", json!({"loaded":true,"edits":edits}));
            context
        }
        Err(error) => {
            emit(
                "B",
                "B0",
                json!({"loaded":false,"edits":edits,"engine_error":error}),
            );
            for step in 1..=3 {
                emit(
                    "B",
                    &format!("B{step}"),
                    json!({"shown":false,"reason":"double did not load"}),
                );
            }
            return Ok(());
        }
    };
    let directory = tempfile::tempdir().map_err(|_| "B scratch failed")?;
    let shell = established(directory.path(), &repository())?;
    let before = management(&shell)?;
    let today = shell.context.clone();
    let config = shell.config.clone();
    let start = shell.state()?.records.len();
    drop(shell);
    match Shell::open(directory.path(), context, config.clone()) {
        Ok(shell) => {
            let preflight = match server::preflight(&shell) {
                Ok(()) => json!({"passed":true}),
                Err(error) => json!({"passed":false,"engine_error":error}),
            };
            let publication = publication(&shell, true)?;
            let inspection = call(
                &shell,
                "management.inspect.v1",
                json!({"object":{"kind":"Interface","name":"root"}}),
            )?
            .0;
            let admission = call(
                &shell,
                "management.admit-client.v1",
                json!({"interface":"root","name":"app"}),
            )?
            .0;
            let after = management(&shell)?;
            emit(
                "B",
                "B1",
                json!({"opened":true,"preflight":preflight,"publication":publication,"inspect":inspection,"admit":admission,"stored_operations_before":before["operations"],"stored_operations_after":after["operations"],"stored_list_changed":before["operations"] != after["operations"],"records":records(&shell, start)?}),
            );
        }
        Err(error) => emit("B", "B1", json!({"opened":false,"engine_error":error})),
    }
    match Shell::open(directory.path(), today.clone(), config) {
        Ok(shell) => emit(
            "B",
            "B2",
            json!({"opened":true,"management_operations":management(&shell)?["operations"],"publication":publication(&shell, false)?}),
        ),
        Err(error) => emit("B", "B2", json!({"opened":false,"engine_error":error})),
    }
    let old = tempfile::tempdir().map_err(|_| "old scratch failed")?;
    match established(old.path(), double.path()) {
        Ok(shell) => {
            let before = management(&shell)?;
            let config = shell.config.clone();
            drop(shell);
            match Shell::open(old.path(), today, config) {
                Ok(shell) => {
                    let (answer, _) = call(
                        &shell,
                        "management.admit-client.v1",
                        json!({"interface":"root","name":"app"}),
                    )?;
                    emit(
                        "B",
                        "B3",
                        json!({"first_started_under_double":true,"opened_today":true,"double_management_operations":before["operations"],"management_operations":management(&shell)?["operations"],"admit":answer,"A0_admit":a0}),
                    );
                }
                Err(error) => emit(
                    "B",
                    "B3",
                    json!({"first_started_under_double":true,"opened_today":false,"engine_error":error}),
                ),
            }
        }
        Err(error) => emit(
            "B",
            "B3",
            json!({"first_started_under_double":false,"engine_error":error}),
        ),
    }
    old.close().map_err(|_| "old scratch cleanup failed")?;
    directory.close().map_err(|_| "B scratch cleanup failed")?;
    double.close().map_err(|_| "double cleanup failed")?;
    Ok(())
}

fn main() {
    if std::env::args_os().len() != 1 {
        emit(
            "probe",
            "arguments",
            json!({"failed":true,"reason":"takes no arguments"}),
        );
        std::process::exit(1);
    }
    if let Err(_error) = arm_a().and_then(arm_b) {
        // An unexpected harness error may contain private paths; do not print it.
        emit(
            "probe",
            "failure",
            json!({"failed":true,"reason":"probe could not complete"}),
        );
        std::process::exit(1);
    }
}
