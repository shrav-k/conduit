use super::*;
use std::process::Output;

pub fn binary(directory: &Path, config: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_fixture-installation"));
    command
        .current_dir(directory)
        .env("CONDUIT_CONFIG_DIR", config);
    command
}

pub fn tool(controller: &Controller, directory: &Path, config: &Path, args: &[&str]) -> Output {
    binary(directory, config)
        .args(args)
        .arg("--store")
        .arg(controller.directory())
        .output()
        .unwrap()
}

pub fn stdin_free(output: &Output) -> &str {
    std::str::from_utf8(&output.stdout).unwrap()
}
