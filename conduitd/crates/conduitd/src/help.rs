pub(super) const COMMANDS: [(&str, &str, &str); 15] = [
    ("init", "", "init"),
    (
        "register",
        "PROJECT_DIR [--package ARCHIVE#SHA256]",
        "register --client REF ./project",
    ),
    ("submit", "PROJECT_DIR", "submit --client REF ./project"),
    (
        "replace",
        "PROJECT_DIR KIND/NAME",
        "replace --client REF ./project Resource/directory-template",
    ),
    (
        "install",
        "[ARCHIVE#SHA256] [--mirror DIR] [--dry-run]",
        "install --client REF ./package.tar.gz#SHA256",
    ),
    (
        "retire",
        "KIND/NAME",
        "retire --client REF Resource/directory",
    ),
    (
        "unregister",
        "KIND/NAME",
        "unregister --client REF Resource/directory",
    ),
    ("inspect", "[--setup]", "inspect --client REF"),
    ("pending", "[--agent NAME]", "pending --client REF"),
    (
        "answer",
        "ACTION ANSWER",
        "answer --client REF 00000000-0000-4000-8000-000000000001 dismissed",
    ),
    (
        "sign-in",
        "KIND/NAME [--login NAME]",
        "sign-in --client REF Agent/a",
    ),
    ("records", "", "records --client REF"),
    ("tools", "", "tools --client REF"),
    (
        "call",
        "[--detach] ROUTE.OPERATION [ARGUMENTS-JSON | --arguments-file PATH|-] | --wait ID | --cancel ID",
        "call --client REF management.inspect.v1 '{\"object\":{\"kind\":\"Interface\",\"name\":\"root\"}}'",
    ),
    (
        "value",
        "set NAME [--machine MACHINE] | list [--show] | unset NAME",
        "value --client REF set example-account",
    ),
];
const DESCRIPTIONS: [&str; 15] = [
    "Create the project's conduit.yaml skeleton unless a manifest already exists.",
    "Request registration through the controller. --package explicitly installs an archive before registration.",
    "Submit a project to conduitd run, open root's submitted Conduits and set up objects. Prints each attempted step after its results; completed steps persist on failure. Relative fetch/program values must be made absolute.",
    "Replace the named template with the matching template in PROJECT_DIR, using its current revision.",
    "Install an archive's missing dependencies first, one request per archive, then install and pin the named archive at its exact version and digest. Without an archive, restore the manifest's pins. Find dependencies in the per-user cache, at an absolute file: fetch, then in --mirror directories and configured mirrors. Keep verified archives by lowercase digest. --dry-run prints the proposed installs and pin without sending installs or writing files.",
    "Retire an object through conduitd run, routing Resources through their owning Pool.",
    "Unregister an object through conduitd run using its current revision; retire live objects first.",
    "Inspect every object as root, one JSON line each. --setup shows each object's last setup. Uses the admitted root client. Refused inspections also cause a nonzero exit.",
    "List the pending actions raised at root through conduitd run, one JSON line each as list.v1 gives them. --agent NAME selects actions naming that Agent. Prints nothing when none is raised.",
    "Answer a setup action raised at root through conduitd run, through root's Conduit to the target that authorizes inspection of its subject; a setup takes dismissed. Sends nothing for an action not raised at root or of another kind.",
    "Sign in an Agent or Resource through conduitd run and root's Conduit to its owner: shows the controller's message and the full URL, opens the browser only after you type y, and retries each time you press Enter until the controller answers. --login asks for one of the Type's stated logins; the controller refuses it where the sign-in hook is plain, as in the 0.2.0 Agent packages. Carries no return from another machine.",
    "Export ordered CloudEvents as JSON lines. Uses conduitd run while it holds the store. Gaps cause a nonzero exit.",
    "List tools for the acting Interface. Set up the object first and open its Conduits if its list is empty.",
    "Call a presented root tool once through conduitd run. Arguments must be a JSON object (default {}). --arguments-file - reads standard input to its end. Failed or unknown outcomes cause a nonzero exit.",
    "Keep system values, such as an account, as value Resources root registers, which documents name under values:. set shows the value as typed, echoes it and saves it only on y, never from an argument; a script registers one as root. list gives each value's name, Machine and the objects it fills, the value only with --show. unset retires a value no object names. A value is not secret: inspect and records show it; a password or token goes on a secret Resource, named by a secret reference (SEC-001).",
];
pub fn known(command: &str) -> bool {
    COMMANDS.iter().any(|(name, _, _)| *name == command)
}
pub fn print(command: Option<&str>) -> Result<(), String> {
    if let Some(name) = command {
        if !COMMANDS.iter().any(|(c, _, _)| *c == name) {
            return Err("D-32: help for unknown command. Use conduit --help to list commands. No request was sent.".into());
        }
    } else {
        println!("Conduit author commands. Usage: conduit COMMAND [ARGUMENTS]\n");
        println!(
            "conduit --version\n  Show the crate version and build commit without opening a store. Uncommitted changes are omitted.\n"
        );
    }
    for (i, (name, arguments, example)) in COMMANDS.iter().enumerate() {
        if command.is_none_or(|c| c == *name) {
            let store = if *name == "init" { "" } else { "--client REF" };
            let usage = format!("conduit {name} {store} {arguments}");
            println!(
                "{}\n  {}\n  Example: conduit {example}\n",
                usage.trim_end(),
                DESCRIPTIONS[i]
            );
        }
    }
    println!(
        "Select an admitted client with --client REF (IFC-061). Root commands need a root client. CONDUIT_CONFIG_DIR locates the public controller context. This build cannot send commands until the shared client is linked."
    );
    Ok(())
}
