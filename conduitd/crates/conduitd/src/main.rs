mod help;
use conduitd::daemon::{
    client_version_line as version_line, local_name, object_id, reference_id, set_up_objects,
};
use conduitd::{Config, MissingExecutor, Result, Shell, boundary, runner::Runner, user_config};
use serde_json::{Value, json};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn run() -> Result<()> {
    let raw: Vec<_> = std::env::args().skip(1).collect();
    if raw.is_empty() || raw[0] == "--help" {
        return help::print(None);
    }
    if raw == ["--version"] {
        println!("{}", version_line());
        return Ok(());
    }
    if raw[0] == "serve" {
        return Err(
            "conduit serve is now conduitd run, which reads conduitd.yaml; run conduitd --help (D-32); nothing was written"
                .into(),
        );
    }
    if raw[0] == "init" {
        if raw[1..].iter().any(|arg| arg == "--store") {
            return Err("conduit init --store is now conduitd controller init, which reads conduitd.yaml (D-32, D-33); run conduitd --help; nothing was written".into());
        }
        if raw[1..].iter().any(|arg| arg == "--grace-period-seconds") {
            return Err("init: --grace-period-seconds belonged to conduit serve, which is now conduitd run (stop.gracePeriodSeconds in conduitd.yaml) (D-32); nothing was written".into());
        }
        if let Some(option) = raw[1..].iter().find(|arg| {
            matches!(
                arg.as_str(),
                "--label"
                    | "--trust-domain"
                    | "--url"
                    | "--output-cap-bytes"
                    | "--output-age-seconds"
                    | "--initialize-timeout-seconds"
                    | "--call-timeout-seconds"
                    | "--guard-ask-timeout-seconds"
                    | "--pass-environment"
            )
        }) {
            return Err(format!(
                "init: {option} belonged to conduit init --store, which is now conduitd controller init (D-32); nothing was written"
            ));
        }
    }
    let help_requested = if raw[0] == "answer" {
        raw[1..] == ["--help"]
    } else {
        (1..raw.len()).any(|i| {
            raw[i] == "--help"
                && !matches!(
                    (raw[0].as_str(), raw[i - 1].as_str()),
                    ("sign-in", "--login") | ("call", "--arguments-file") | ("pending", "--agent")
                )
        })
    };
    if help_requested {
        return help::print(Some(&raw[0]));
    }
    let mut args = raw.into_iter();
    let command = args
        .next()
        .ok_or("usage: conduit COMMAND [ARGUMENTS]; run conduit --help for commands")?;
    if command == "value" {
        use std::io::IsTerminal;
        let runtime = tokio::runtime::Runtime::new().map_err(|error| error.to_string())?;
        let arguments: Vec<_> = args.collect();
        let mut person = conduitd::sign_in::Terminal;
        let code = runtime.block_on(conduitd::value::run(
            &arguments,
            &mut person,
            std::io::stdin().is_terminal(),
            &mut std::io::stdout().lock(),
        ));
        if code != 0 {
            std::process::exit(code);
        }
        return Ok(());
    }
    if ![
        "init",
        "register",
        "inspect",
        "pending",
        "answer",
        "sign-in",
        "records",
        "call",
        "tools",
        "install",
        "submit",
        "replace",
        "retire",
        "unregister",
    ]
    .contains(&command.as_str())
    {
        return Err(format!(
            "unknown command {command:?}; run conduit --help for commands"
        ));
    }
    let mut store = None;
    let mut project = None;
    let mut packages = Vec::new();
    let mut config = Config::default();
    let mut url = None;
    let mut positional = Vec::new();
    let mut caller = None;
    let mut login = None;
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
            "--help" if command == "answer" => return help::print(Some(&command)),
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
            "--login" if command == "sign-in" => {
                login = Some(args.next().ok_or("--login needs NAME")?)
            }
            "--arguments-file" if command == "call" => {
                arguments_file = Some(args.next().ok_or("--arguments-file needs PATH or -")?)
            }
            "--agent" if command == "pending" => {
                agent = Some(args.next().ok_or("--agent needs NAME")?)
            }
            "--setup" if command == "inspect" => setup = true,
            _ if [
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
        None if command == "init" => {
            return init_project(&repository);
        }
        None if matches!(command.as_str(), "register") => {
            return Err("--store DIR is required".into());
        }
        None => {
            let runtime = tokio::runtime::Runtime::new().map_err(|e| e.to_string())?;
            match runtime.block_on(user_config::current()) {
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
    let fixed = Config::for_store(&store)?;
    config.controller_url = url.unwrap_or(fixed.controller_url);
    config.controller_https_url = config.controller_https_url.or(fixed.controller_https_url);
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

    if command == "sign-in" {
        let runtime = tokio::runtime::Runtime::new().map_err(|e| e.to_string())?;
        let mut person = conduitd::sign_in::Terminal;
        return runtime.block_on(conduitd::sign_in::run(
            &store,
            &positional,
            login.as_deref(),
            &repository,
            &mut person,
        ));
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
        let result = runtime.block_on(conduitd::server::client(
            &store,
            caller.as_deref(),
            positional.first().map(String::as_str),
            arguments,
        ))?;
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
    let role_config = if command == "register" {
        Some(conduitd::daemon::preflight_role(&store)?)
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
            let runtime = tokio::runtime::Runtime::new().map_err(|e| e.to_string())?;
            let export = runtime.block_on(conduitd::server::records_client(&store))?;
            return print_records(export);
        }
        Err(error) => return Err(error),
    };
    let mut success = true;
    match command.as_str() {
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
                let reply = shell.submit(json!({"kind":"invoke","request":{"identity":{"kind":"object","id":root},"tool":tool,"arguments":{"object":reference}}}), &MissingExecutor)?;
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
            let reply = shell.submit(json!({"kind":"register-project","snapshots":[],"builtin":shell.context.builtin,"project":boundary::project(&project,&spec)?,"request":{"sender":root,"caller":root,"conduit":conduit["id"],"target":conduit["target"],"operation":format!("{}#register.v1",shell.context.core_package)}}), &MissingExecutor)?;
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
                let reply = shell.submit(json!({"kind":"invoke","request":{"identity":{"kind":"object","id":root},"tool":"access.open.v1","arguments":{"conduit":conduit["name"]}}}), &MissingExecutor)?;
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

fn init_project(repository: &Path) -> Result<()> {
    use std::fs::{self, OpenOptions};
    use std::io::ErrorKind;

    for name in conduit_loader::MANIFEST_NAMES {
        match fs::symlink_metadata(name) {
            Ok(_) => {
                eprintln!("conduit init: {name} already exists; nothing changed");
                return Ok(());
            }
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(format!("init: cannot inspect {name}: {error}")),
        }
    }
    let spec = conduit_loader::Specification::read(&repository.join("spec"))
        .map_err(|error| error.to_string())?;
    let contents = format!("apiVersion: {}\npackages: {{}}\n", spec.names().api_version);
    let file = "conduit.yaml";
    match OpenOptions::new().write(true).create_new(true).open(file) {
        Ok(mut manifest) => {
            if let Err(error) = manifest.write_all(contents.as_bytes()) {
                drop(manifest);
                let _ = fs::remove_file(file);
                return Err(format!("init: cannot write {file}: {error}"));
            }
            Ok(())
        }
        Err(error) if error.kind() == ErrorKind::AlreadyExists => {
            eprintln!("conduit init: {file} already exists; nothing changed");
            Ok(())
        }
        Err(error) => Err(format!("init: cannot create {file}: {error}")),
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
