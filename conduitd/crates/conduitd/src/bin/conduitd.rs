fn main() {
    conduitd::install_crypto_provider();
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "__http-bridge")
    {
        std::process::exit(conduitd::http_bridge::main_entry());
    }
    let arguments: Vec<_> = std::env::args().skip(1).collect();
    let result = if arguments.first().is_some_and(|arg| arg == "__run-guard") {
        conduitd::runner::guard_main()
    } else {
        conduitd::daemon::main_entry(&arguments)
    };
    if let Err(error) = result {
        eprintln!("conduitd: {error}");
        std::process::exit(1);
    }
}
