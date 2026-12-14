//! The provider's program. The controller's own runner starts it and speaks MCP on its stdio.
//! A failure before serving prints one line naming the variable, file or Docker object, never a
//! value; the controller closes this program's standard error, so that line is read by hand.
use docker::{DockerBackend, Ledger, Settings};
use runtime_provider_kit::{
    Options, RuntimeServer,
    gate::{GateConfig, TlsGate},
};
use std::{sync::Arc, time::Duration};

fn main() {
    if let Err(line) = serve() {
        eprintln!("{line}");
        std::process::exit(1);
    }
}

fn serve() -> Result<(), String> {
    let settings = Settings::from_variables(|name| std::env::var_os(name))?;
    let ledger = Arc::new(Ledger::open(&settings.home)?);
    let backend = Arc::new(DockerBackend::new(&settings, ledger.clone())?);
    let options = Options {
        max_lifetime: settings.max_lifetime,
        drain_interval: Duration::from_secs(1),
    };
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .map_err(|_| "the docker provider could not start its async runtime".to_owned())?
        .block_on(async {
            let gate = Arc::new(TlsGate::new(GateConfig::default()));
            let server = RuntimeServer::new(backend.clone(), ledger, gate, options)
                .await
                .map_err(|_| backend.startup_refusal())?;
            server.serve_stdio().await.map_err(|_| {
                "the docker provider's transport ended, and a stop it holds could not be \
                 confirmed; the next start's sweep carries it out"
                    .to_owned()
            })
        })
}
