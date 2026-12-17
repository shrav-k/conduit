#![forbid(unsafe_code)]

#[cfg(target_os = "macos")]
mod desktop;

#[cfg(target_os = "macos")]
fn main() {
    desktop::run()
}

#[cfg(not(target_os = "macos"))]
fn main() -> std::process::ExitCode {
    eprintln!("The desktop reader needs macOS for its native window policy (D-74). Use the CLI.");
    std::process::ExitCode::FAILURE
}
