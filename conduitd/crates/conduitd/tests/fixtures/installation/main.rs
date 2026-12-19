use conduitd::daemon::{local_name, object_id, reference_id, set_up_objects};
use conduitd::{Config, MissingExecutor, Result, Shell, boundary, runner::Runner, user_config};
use serde_json::{Value, json};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn serving_records(store: &Path) -> Result<()> {
    let runtime = tokio::runtime::Runtime::new().map_err(|e| e.to_string())?;
    let export = runtime
        .block_on(conduitd::client_api::fixture::export(store))
        .map_err(|e| {
            format!(
                "another process holds the store; conduitd run does not answer at {:?}: {e}",
                store.join("client.sock")
            )
        })?;
    print_records(export)
}

fn run() -> Result<()> {
    conduitd::client_api::fixture::activate();
    let mut args = std::env::args().skip(1);
    let command = args.next().ok_or("expected a fixture command")?;
    if command == "value" {
        let mut person = conduitd::sign_in::Terminal;
        let arguments: Vec<_> = args.collect();
        let code = tokio::runtime::Runtime::new()
            .unwrap()
            .block_on(conduitd::value::run(
                &arguments,
                &mut person,
                false,
                &mut std::io::stdout().lock(),
            ));
        std::process::exit(code);
    }
    if command == "controller" {
        assert_eq!(args.next().as_deref(), Some("init"));
        assert_eq!(args.next().as_deref(), Some("--config"));
        return conduitd::client_api::fixture::initialize(Path::new(&args.next().unwrap()));
    }
    let mut key = None;
    let mut store = None;
    let mut project = None;
    let mut packages = Vec::new();
    let mut config = Config::default();
    let mut url = None;
    let mut positional = Vec::new();
    let mut caller = None;
    let mut arguments_file = None;
    let mut agent = None;
    let mut setup = false;
    let mut install_mirrors = Vec::new();
    let mut install_dry_run = false;
    while let Some(arg) = args.next() {
        // ANSWER is passed as given, even where it looks like an option; ACTION is an
        // controller-issued ID and goes through the normal match.
        if command == "answer" && positional.len() == 1 {
            positional.push(arg);
            continue;
        }
        match arg.as_str() {
            "--idempotency-key" => key = args.next(),
            "--package" if command == "register" => {
                packages.push(args.next().ok_or("--package needs ARCHIVE#SHA256")?)
            }
            "--store" => store = Some(PathBuf::from(args.next().ok_or("--store needs DIR")?)),
            "--output-cap-bytes" => {
                config.max_output_bytes = args
                    .next()
                    .ok_or("missing output cap")?
                    .parse()
                    .map_err(|_| "invalid output cap")?
            }
            "--output-age-seconds" => {
                config.max_output_age = std::time::Duration::from_secs(
                    args.next()
                        .ok_or("missing output age")?
                        .parse()
                        .map_err(|_| "invalid output age")?,
                )
            }
            "--url" => url = Some(args.next().ok_or("--url needs controller address")?),
            "--as" if command == "tools" => caller = Some(args.next().ok_or("--as needs OBJECT")?),
            "--mirror" if command == "install" => {
                let Some(directory) = args.next() else {
                    eprintln!("conduit install: --mirror needs DIR");
                    std::process::exit(2);
                };
                install_mirrors.push(PathBuf::from(directory));
            }
            "--dry-run" if command == "install" => install_dry_run = true,
            "--arguments-file" if command == "call" => {
                arguments_file = Some(args.next().ok_or("--arguments-file needs PATH or -")?)
            }
            "--agent" if command == "pending" => {
                agent = Some(args.next().ok_or("--agent needs NAME")?)
            }
            "--setup" if command == "inspect" => setup = true,
            _ if [
                "value",
                "call",
                "install",
                "submit",
                "replace",
                "retire",
                "unregister",
                "pending",
                "answer",
                "sign-in",
            ]
            .contains(&command.as_str())
                && !arg.starts_with('-') =>
            {
                positional.push(arg)
            }
            "--pass-environment" => config
                .pass_environment
                .push(args.next().ok_or("missing environment name")?),
            "--initialize-timeout-seconds" => {
                config.initialize_timeout = std::time::Duration::from_secs(
                    args.next()
                        .ok_or("missing initialize timeout")?
                        .parse()
                        .map_err(|_| "invalid initialize timeout")?,
                )
            }
            "--call-timeout-seconds" => {
                config.call_timeout = std::time::Duration::from_secs(
                    args.next()
                        .ok_or("missing call timeout")?
                        .parse()
                        .map_err(|_| "invalid call timeout")?,
                )
            }
            "--guard-ask-timeout-seconds" => {
                config.guard_ask_timeout = std::time::Duration::from_secs(
                    args.next()
                        .ok_or("missing guard ask timeout")?
                        .parse()
                        .map_err(|_| "invalid guard ask timeout")?,
                )
            }
            _ if command == "register" && !arg.starts_with('-') && project.is_none() => {
                project = Some(PathBuf::from(arg))
            }
            _ => {
                return Err(format!(
                    "{command}: unknown argument {arg:?}; run conduit {command} --help for arguments"
                ));
            }
        }
    }
    let repository = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let contextual = store.is_none();
    let store = match store {
        Some(store) => store,
        None if matches!(command.as_str(), "register") => {
            return Err("--store DIR is required".into());
        }
        None => {
            let runtime = tokio::runtime::Runtime::new().map_err(|e| e.to_string())?;
            match runtime.block_on(conduitd::client_api::fixture::current()) {
                Ok((file, context)) => {
                    eprintln!(
                        "conduit {command}: using {file:?} for store {:?} at {}",
                        context.store,
                        user_config::escape_line_breaks(&context.url)
                    );
                    context.store
                }
                Err(error) => {
                    eprintln!("conduit {command}: {error}; start conduitd run or give --store DIR");
                    std::process::exit(2);
                }
            }
        }
    };
    if command != "init" && !conduitd::store_initialized(&store) {
        return Err(format!(
            "store is not initialized; {} (D-33)",
            conduitd::initialization_advice(&store)
        ));
    }
    if !store.join("fixture.json").is_file() {
        // Exercise missing reference and missing endpoint independently.
        // Neither may open the store or use the retired helper.
        if command == "records" {
            return serving_records(&store);
        }
        return Err("requires a disposable fixture".into());
    }
    if command == "fixture-history" {
        let page = tokio::runtime::Runtime::new()
            .unwrap()
            .block_on(conduitd::client_api::fixture::history(&store))?;
        // Keep cursors and feed payloads out of captured command logs.
        println!(
            "{}",
            json!({"through":page["through"].is_string(),"events":page["events"].as_array().map(Vec::len)})
        );
        return Ok(());
    }
    if let Some(index) = command.strip_prefix("private-read-") {
        let index = index
            .parse::<usize>()
            .ok()
            .filter(|n| (1..=4).contains(n))
            .ok_or("invalid private fixture step")?;
        let ok = tokio::runtime::Runtime::new()
            .map_err(|_| "missing fixture runtime")?
            .block_on(conduitd::client_api::fixture::private_read(
                &store,
                "fixture-secret",
                &format!("synthetic-delivery-{index}"),
                index <= 2,
            ))?;
        return ok
            .then_some(())
            .ok_or_else(|| "private disclosure check failed".into());
    }
    let fixed = Config::for_store(&store)?;
    config.controller_url = url.unwrap_or(fixed.controller_url);
    if [
        "install",
        "submit",
        "replace",
        "retire",
        "unregister",
        "pending",
        "answer",
    ]
    .contains(&command.as_str())
        || (contextual && command == "inspect")
    {
        let runtime = tokio::runtime::Runtime::new().map_err(|e| e.to_string())?;
        return runtime.block_on(conduitd::author::run(
            &command,
            &store,
            &positional,
            &repository,
            conduitd::author::Options {
                agent: agent.as_deref(),
                setup,
                serving_checked: contextual,
                install_mirrors: &install_mirrors,
                install_dry_run,
            },
        ));
    }

    if contextual && command == "records" {
        let runtime = tokio::runtime::Runtime::new().map_err(|e| e.to_string())?;
        return print_records(runtime.block_on(conduitd::server::records_client(&store))?);
    }

    if command == "call" || command == "tools" {
        if command == "call" && !(1..=2).contains(&positional.len()) {
            return Err("call needs TOOL [ARGUMENTS-JSON | --arguments-file PATH|-]".into());
        }
        let arguments = if let Some(path) = arguments_file.as_deref() {
            read_arguments(path, positional.get(1).is_some())?
        } else {
            positional
                .get(1)
                .map(|s| serde_json::from_str(s).map_err(|_| "invalid arguments JSON".to_string()))
                .transpose()?
                .unwrap_or(json!({}))
        };
        let runtime = tokio::runtime::Runtime::new().map_err(|e| e.to_string())?;
        let result = if key.is_some() {
            runtime.block_on(conduitd::client_api::fixture::call(
                &store,
                positional.first().map(String::as_str),
                arguments,
                key.as_deref(),
            ))?
        } else {
            runtime.block_on(conduitd::server::client(
                &store,
                caller.as_deref(),
                positional.first().map(String::as_str),
                arguments,
            ))?
        };
        println!("{result}");
        let asked = format!(
            "{command} {}",
            positional
                .first()
                .map(String::as_str)
                .unwrap_or(caller.as_deref().unwrap_or("Interface/root"))
        );
        return conduitd::author::ensure_success(&result, &asked);
    }
    let role_config = if store.join("fixture.json").is_file() || command == "register" {
        Some(if command == "register" {
            conduitd::daemon::preflight_role(&store)?
        } else {
            user_config::directory()?
        })
    } else {
        None
    };
    let shell = match Shell::open_with_role(
        &store,
        boundary::context(&repository)?,
        config,
        role_config.as_deref(),
    ) {
        Ok(shell) => Arc::new(shell),
        Err(error) if command == "inspect" && error == "store already has an active shell" => {
            let runtime = tokio::runtime::Runtime::new().map_err(|e| e.to_string())?;
            return runtime.block_on(conduitd::author::run(
                "inspect",
                &store,
                &[],
                &repository,
                conduitd::author::Options {
                    setup,
                    ..Default::default()
                },
            ));
        }
        Err(error) if command == "records" && error == "store already has an active shell" => {
            return serving_records(&store);
        }
        Err(error) => return Err(error),
    };
    let mut success = true;
    match command.as_str() {
        "prepare" => {
            // The signal tests installed the scripted packages. This admitted
            // executable must approve their project before opening its grants.
            let project = serde_json::from_reader(io::stdin().lock()).map_err(|e| e.to_string())?;
            conduitd::client_api::fixture::create_s1(&shell, project)?;
            for name in ["root-workspace", "root-history"] {
                let reply = conduitd::client_api::fixture::local(
                    &shell,
                    "access.open.v1",
                    json!({"conduit":name}),
                )?;
                println!("{reply}");
                conduitd::author::ensure_success(&reply, "prepare grant")?;
            }
            let runner = Runner::new(
                &shell,
                role_config.as_deref().unwrap(),
                std::env::current_exe().map_err(|e| e.to_string())?,
            )?;
            let mut objects = shell.state()?.objects.clone();
            objects.retain(|v| matches!(v["kind"].as_str(), Some("Pool" | "Fleet" | "Resource")));
            success &= set_up_objects(&shell, &runner, Some(&objects), None)?;
            // Request each setup through its owner as the signed client (IFC-022,
            // ACC-033). Only the Resources get restart attempts under INST-007.
            for (kind, name, tool) in [
                ("Resource", "shared", "root-workspace.set-up.v1"),
                ("Resource", "history", "root-workspace.set-up.v1"),
                ("Agent", "agent-a", "s1.set-up.v1"),
                ("Agent", "agent-b", "s1.set-up.v1"),
            ] {
                let arguments = json!({"object":{"kind":kind,"name":name}});
                let identity = conduitd::client_api::fixture::setup(&shell, tool, &arguments)?;
                let reply = shell.submit(
                    json!({"kind":"invoke","request":{"identity":identity,"tool":tool,"arguments":arguments}}),
                    &runner,
                )?;
                println!("{reply}");
                conduitd::author::ensure_success(&reply, &format!("prepare {kind}/{name}"))?;
            }
            drop(runner);
            for name in ["shared", "history"] {
                let reply = conduitd::client_api::fixture::local(
                    &shell,
                    "root-workspace.inspect.v1",
                    json!({"object":{"kind":"Resource","name":name}}),
                )?;
                println!("{reply}");
                conduitd::author::ensure_success(&reply, "inspect after teardown")?;
            }
        }
        "records" => {
            let export = shell.submit(json!({"kind":"export-records"}), &MissingExecutor)?;
            return print_records(export);
        }
        "inspect" => {
            let state = shell.state()?;
            let root = object_id(&state, "root")?;
            for object in conduitd::author::inspection_objects(&state.objects, setup) {
                let reference = json!({"kind":object["kind"],"name":object["name"]});
                let tool = if setup {
                    conduitd::author::setup_inspection_tool(&state.objects, &reference)
                } else {
                    let route = state.objects.iter().find(|v| {
                        v["kind"] == "Conduit"
                            && reference_id(&v["consumer"]) == &json!(root)
                            && reference_id(&v["target"]) == reference_id(&object["owner"])
                            && v["open"] == true
                    });
                    route
                        .and_then(local_name)
                        .map(|name| format!("{name}.inspect.v1"))
                        .unwrap_or_else(|| "management.inspect.v1".into())
                };
                let reply = conduitd::client_api::fixture::local(
                    &shell,
                    &tool,
                    json!({"object":reference}),
                )?;
                success &= conduitd::author::succeeded(&reply);
                conduitd::author::print_inspection_row(&state.objects, object, reply, setup);
            }
        }
        "register" => {
            let project = project.ok_or("register needs PROJECT_DIR")?;
            for package in &packages {
                boundary::install_package(&shell, &repository, package)?;
            }
            let spec = conduit_loader::Specification::read(&repository.join("spec"))
                .map_err(|e| e.to_string())?;
            let state = shell.state()?;
            let root = object_id(&state, "root")?;
            let conduit = state
                .objects
                .iter()
                .find(|v| {
                    reference_id(&v["consumer"]) == &json!(root) && v["local_name"] == "management"
                })
                .ok_or("root management route is absent")?;
            let loaded = boundary::project(&project, &spec)?;
            let reply = if loaded.documents.iter().any(|doc| {
                doc.get("from").is_some()
                    && matches!(
                        doc["kind"].as_str(),
                        Some("Pool" | "Interface" | "Resource")
                    )
            }) {
                let result = conduitd::client_api::fixture::local(
                    &shell,
                    "management.register.v1",
                    conduitd::client_api::fixture::project_arguments(loaded),
                )?;
                let mut reply = result["structuredContent"].clone();
                reply["accepted"] = json!(conduitd::author::succeeded(&result));
                reply
            } else {
                shell.submit(json!({"kind":"register-project","snapshots":[],"builtin":shell.context.builtin,"project":loaded,"request":{"sender":root,"caller":root,"conduit":conduit["id"],"target":conduit["target"],"operation":format!("{}#register.v1",shell.context.core_package)}}), &MissingExecutor)?
            };
            println!("{reply}");
            if reply["accepted"] != true {
                return Err("register: project was rejected; see printed diagnostics and correct the project before retrying".into());
            }
            let registered = reply["objects"]
                .as_array()
                .ok_or("registration omitted its objects")?;
            // This CLI workflow explicitly asks for setup after registration. Every open
            // and setup still goes through Invoke and the core's current authority.
            let state = shell.state()?;
            for conduit in state.objects.iter().filter(|v| {
                v["kind"] == "Conduit"
                    && reference_id(&v["consumer"]) == &json!(root)
                    && v["open"] != true
                    && v.get("spec").is_none()
                    && registered.iter().any(|new| new["id"] == v["id"])
            }) {
                let reply = conduitd::client_api::fixture::local(
                    &shell,
                    "access.open.v1",
                    json!({"conduit":conduit["name"]}),
                )?;
                println!("{reply}");
                success &= conduitd::author::succeeded(&reply);
            }
            let runner = Runner::new(
                &shell,
                role_config.as_deref().unwrap(),
                std::env::current_exe().map_err(|e| e.to_string())?,
            )?;
            success &= set_up_objects(&shell, &runner, Some(registered), None)?;
            for diagnostic in runner.diagnostics() {
                eprintln!("runner: {diagnostic}");
            }
        }
        _ => unreachable!(),
    }
    if success {
        Ok(())
    } else {
        Err(format!(
            "{command}: one or more printed results did not succeed; see their diagnostics"
        ))
    }
}

fn read_arguments(path: &str, has_inline: bool) -> Result<Value> {
    let source = if path == "-" {
        "standard input".to_string()
    } else {
        format!("{path:?}")
    };
    if has_inline {
        return Err(format!(
            "cannot combine inline ARGUMENTS-JSON with --arguments-file from {source}"
        ));
    }
    let bytes = if path == "-" {
        let mut bytes = Vec::new();
        io::stdin().read_to_end(&mut bytes).map(|_| bytes)
    } else {
        std::fs::read(path)
    }
    .map_err(|error| format!("cannot read arguments from {source}: {error}"))?;
    serde_json::from_slice(&bytes).map_err(|error| {
        format!(
            "invalid arguments JSON from {source} at line {}, column {}",
            error.line(),
            error.column()
        )
    })
}

fn print_records(export: Value) -> Result<()> {
    for record in export["records"]
        .as_array()
        .ok_or("invalid record export")?
    {
        println!("{record}");
    }
    if export["complete"] != true {
        eprintln!(
            "records: export has gaps: {}; preserve the available records and check retention",
            export["gaps"]
        );
        return Err(
            "records: one or more printed results did not succeed; see their diagnostics".into(),
        );
    }
    Ok(())
}
fn main() {
    conduitd::install_crypto_provider();
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "__http-bridge")
    {
        std::process::exit(conduitd::http_bridge::main_entry());
    }
    let asked = std::env::args().nth(1).unwrap_or_default();
    let result = if asked == "__run-guard" {
        conduitd::runner::guard_main()
    } else {
        run()
    };
    if let Err(error) = &result {
        eprintln!("conduit {asked}: {error}");
    }
    if !matches!(asked.as_str(), "pending" | "__run-guard")
        && let Some(hint) = conduitd::author::unanswered_hint()
    {
        eprintln!("{hint}");
    }
    if result.is_err() {
        std::process::exit(1);
    }
}
