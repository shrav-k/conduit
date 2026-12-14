//! The program run by hand, as the README tells the owner to: a refusal before serving is one
//! line on standard error naming the variable, file or Docker object, never a value.
use docker::{LEDGER_FILE, reasons};
use std::{
    path::Path,
    process::{Command, Stdio},
};

fn refusal(variables: &[(&str, &Path)]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_docker-provider"))
        .env_clear()
        .envs(variables.iter().map(|(name, value)| (name, value)))
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    let line = String::from_utf8(output.stderr).unwrap();
    assert_eq!(line.matches('\n').count(), 1, "one line");
    for (_, value) in variables
        .iter()
        .filter(|(_, value)| value.as_os_str().len() > 3)
    {
        assert!(
            !line.contains(value.to_str().unwrap()),
            "a value was printed"
        );
    }
    line.trim_end().to_owned()
}

#[test]
fn the_program_refuses_to_start_in_one_line_naming_what_failed() {
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    let socket = home.join("absent/docker.sock");
    assert_eq!(
        refusal(&[("CONDUIT_HOME", home)]),
        "the docker provider needs DOCKER_PROVIDER_SOCKET, the setting `socket`, to start"
    );
    assert_eq!(
        refusal(&[("DOCKER_PROVIDER_SOCKET", &socket)]),
        "the docker provider needs CONDUIT_HOME, its state directory (INST-009), to start"
    );
    assert_eq!(
        refusal(&[
            ("CONDUIT_HOME", home),
            ("DOCKER_PROVIDER_SOCKET", Path::new("docker.sock"))
        ]),
        "the docker provider needs DOCKER_PROVIDER_SOCKET, the setting `socket`, to be an absolute path"
    );
    assert_eq!(
        refusal(&[
            ("CONDUIT_HOME", home),
            ("DOCKER_PROVIDER_SOCKET", &socket),
            ("DOCKER_PROVIDER_MAX_LIFETIME", Path::new("0"))
        ]),
        "the docker provider needs DOCKER_PROVIDER_MAX_LIFETIME, the setting `maxLifetime`, to be \
         whole seconds from 1 to 2147483647"
    );
    // No Docker answers at a socket that does not exist, so the provider does not serve.
    assert_eq!(
        refusal(&[("CONDUIT_HOME", home), ("DOCKER_PROVIDER_SOCKET", &socket)]),
        reasons::NO_ANSWER
    );
    std::fs::write(home.join(LEDGER_FILE), "not a ledger").unwrap();
    assert_eq!(
        refusal(&[("CONDUIT_HOME", home), ("DOCKER_PROVIDER_SOCKET", &socket)]),
        "the docker provider cannot read its ledger docker-ledger.json in CONDUIT_HOME"
    );
    assert!(!socket.exists());
}
