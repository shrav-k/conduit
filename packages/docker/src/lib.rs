//! The `docker` package: a runtime provider on the provider kit whose one backend runs each run
//! in one Docker container, from a pinned image, in one closed shape. README.md is its contract.
mod backend;
mod channel;
mod ledger;
mod settings;
pub mod shape;

pub use backend::{DockerBackend, Staged};
pub use ledger::{LEDGER_FILE, Ledger};
pub use settings::{
    DEFAULT_MAX_LIFETIME, MAX_LIFETIME_VARIABLE, SOCKET_VARIABLE, Settings, image_reference,
    local_hostname, provider_label,
};

/// The program the package's manifest starts, packed as `bin/docker-provider`.
pub const PROGRAM: &str = "docker-provider";

/// Every reason this package gives. Each names a setting or a step, never a value.
pub mod reasons {
    pub const PACKAGE_ARGUMENTS: &str =
        "the docker provider takes no package arguments in this version";
    pub const IMAGE_ABSENT: &str = "the image that `image` names is not on this Docker host, \
                                    and the docker provider pulls nothing";
    pub const IMAGE_FORM: &str = "the setting `image` must name an image by its digest, \
                                  as NAME@sha256: and 64 lowercase hex digits";
    pub const NO_ANSWER: &str = "the Docker host at `socket` did not answer";
    /// `Docker refused the STEP`, for the steps a start takes in order.
    pub fn refused(step: &str) -> &'static str {
        match step {
            "container" => "Docker refused the container",
            "attach" => "Docker refused the attach",
            "start" => "Docker refused the start",
            _ => "Docker refused the launch",
        }
    }
}
