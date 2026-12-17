mod help;
use conduitd::{Result, daemon::client_version_line as version_line, user_config::ClientEndpoint};
use serde_json::{Value, json};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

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
    let command = args.next().ok_or("expected a command")?;
    if command == "init" {
        if args.next().is_some() {
            return Err(
                "D-32: init takes no arguments. Use conduit init for a project or conduitd controller init for a controller. No request was sent.".into(),
            );
        }
        return init_project(&PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../.."));
    }
    if !help::known(&command) {
        return Err(
            "D-32: unknown command. Use conduit --help to list commands. No request was sent."
                .into(),
        );
    }
    let mut reference = None;
    let mut rest = Vec::new();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--store"|"--as"|"--url"=>return Err("IFC-061: use --client REF for an admitted client. Direct store and caller selection are unavailable. No request was sent.".into()),
            "--client" if reference.is_none()=>{
                reference=Some(args.next().filter(|v|!v.is_empty()&&!v.starts_with('-')).ok_or("D-32: --client needs a reference. Use --client REF. No request was sent.")?);
            }
            "--client"=>return Err("D-32: supply exactly one --client REF. No request was sent.".into()),
            _=>rest.push(arg)
        }
    }
    let reference =
        reference.ok_or("IFC-061: an explicit --client REF is required. No request was sent.")?;
    let request = match command.as_str() {
        "call" => call(&rest)?,
        "records" if rest.is_empty() => json!({"exchange":"export","scope":"full"}),
        "pending" if rest.is_empty() => json!({"exchange":"inbox"}),
        "inspect" if rest.is_empty() => {
            json!({"operation":"list.v1","route":"management","inputs":{}})
        }
        _ => json!({"command":command,"arguments":rest}),
    };
    let endpoint = ClientEndpoint::read()?;
    let result = send(&endpoint, &reference, &request)?;
    if command == "records" {
        return print_records(result);
    }
    println!("{result}");
    Ok(())
}

fn call(args: &[String]) -> Result<Value> {
    const USAGE: &str = "IFC-065: call needs ROUTE.OPERATION with a JSON object or --arguments-file PATH|-. Use --wait or --cancel with a task ID. No request was sent.";
    if let [flag, id] = args
        && matches!(flag.as_str(), "--wait" | "--cancel")
        && !id.is_empty()
    {
        return Ok(json!({"exchange":"task","taskId":id,"action":flag.trim_start_matches("--")}));
    }
    let detach = args.first().is_some_and(|a| a == "--detach");
    let args = &args[usize::from(detach)..];
    let (route, operation) = args
        .first()
        .and_then(|a| a.split_once('.'))
        .filter(|(route, op)| !route.is_empty() && !op.is_empty())
        .ok_or(USAGE)?;
    let inputs = match &args[1..] {
        [] => json!({}),
        [s] => serde_json::from_str(s).map_err(|_| USAGE)?,
        [flag, file] if flag == "--arguments-file" => read_arguments(file)?,
        _ => return Err(USAGE.into()),
    };
    if !inputs.is_object() {
        return Err(USAGE.into());
    }
    Ok(json!({"operation":operation,"route":route,"inputs":inputs,"detach":detach}))
}

// D2. The shared client owns local transport, proof and reference lookup.
// Without signer custody this command must never open a store or read a token.
fn send(_endpoint: &ClientEndpoint, _reference: &str, _request: &Value) -> Result<Value> {
    Err("IFC-061: this build lacks client signing key custody. No request was sent.".into())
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

fn read_arguments(path: &str) -> Result<Value> {
    let bytes = if path == "-" {
        let mut bytes = Vec::new();
        io::stdin().read_to_end(&mut bytes).map(|_| bytes)
    } else {
        std::fs::read(path)
    }.map_err(|_| "IFC-065: cannot read arguments. Supply --arguments-file PATH|- containing one JSON object. No request was sent.")?;
    serde_json::from_slice(&bytes).map_err(|_| {
        "IFC-067: expected one JSON object in --arguments-file PATH|-. No request was sent.".into()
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
        if help::known(&asked) || matches!(asked.as_str(), "init" | "serve" | "__run-guard") {
            eprintln!("conduit {asked}: {error}");
        } else {
            eprintln!("conduit: {error}");
        }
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
