//! Build only for the owner's disposable, attended check.
fn main() -> std::process::ExitCode {
    conduit_client::attended::run()
}
