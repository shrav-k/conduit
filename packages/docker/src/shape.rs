//! The one closed shape every run takes: the container's create body, its labels, the identity
//! frame and the reading of Docker's states. Pure functions, tested without Docker.
use bollard::models::{
    ContainerCreateBody, ContainerSummaryStateEnum, HostConfig, HostConfigLogConfig, RestartPolicy,
    RestartPolicyNameEnum,
};
use runtime_provider_kit::{CallContext, RunState, names};
use std::collections::{BTreeMap, HashMap};

/// The worker image's user; no run runs as the provider's own user.
pub const RUN_USER: &str = "10001:10001";
pub const BOOTSTRAP: &str = include_str!("bootstrap.py");
pub const IDENTITY_DIR: &str = "/tmp/identity";
pub const WORKING_DIR: &str = "/tmp";
pub const TMPFS_OPTIONS: &str = "rw,noexec,nosuid,nodev,size=16m";
pub const PIDS_LIMIT: i64 = 64;
pub const MEMORY_BYTES: i64 = 256 * 1024 * 1024;
pub const NANO_CPUS: i64 = 1_000_000_000;
/// The provider's label: the SHA-256 of its home, so no path enters Docker.
pub const PROVIDER_LABEL: &str = "conduit.provider";
pub const OBJECT_LABEL: &str = "conduit.object";
pub const MACHINE_LABEL: &str = "conduit.machine";
pub const INSTANCE_LABEL: &str = "conduit.instance";
pub const OWNER_LABEL: &str = "conduit.owner";

pub struct BodyInput<'a> {
    pub image: &'a str,
    pub command: &'a [String],
    pub environment: &'a BTreeMap<String, String>,
    pub provider: &'a str,
    pub object: &'a str,
    pub context: &'a CallContext,
}

pub fn labels(provider: &str, object: &str, context: &CallContext) -> HashMap<String, String> {
    HashMap::from([
        (PROVIDER_LABEL.to_owned(), provider.into()),
        (OBJECT_LABEL.to_owned(), object.into()),
        (MACHINE_LABEL.to_owned(), context.machine_id.clone()),
        (INSTANCE_LABEL.to_owned(), context.instance.clone()),
        (OWNER_LABEL.to_owned(), context.provider.clone()),
    ])
}
pub fn label_filter(
    provider: &str,
    target: Option<(&str, &CallContext)>,
) -> HashMap<String, Vec<String>> {
    let mut values = match target {
        Some((object, context)) => labels(provider, object, context)
            .into_iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect(),
        None => vec![format!("{PROVIDER_LABEL}={provider}")],
    };
    values.sort();
    HashMap::from([("label".into(), values)])
}
/// The only create body this provider sends: no bind, no device, no network, a read-only root.
pub fn create_body(input: &BodyInput<'_>) -> ContainerCreateBody {
    let mut environment: Vec<String> = input
        .environment
        .iter()
        .map(|(name, value)| format!("{name}={value}"))
        .collect();
    environment.push("CONDUIT_HOME=/tmp/home".into());
    environment.push("CONDUIT_ISOLATION=container".into());
    environment.push(format!("{}={IDENTITY_DIR}", names::IDENTITY_DIR_VARIABLE));
    ContainerCreateBody {
        image: Some(input.image.to_owned()),
        entrypoint: Some(
            ["/usr/bin/python3", "-I", "-S", "-c", BOOTSTRAP]
                .map(String::from)
                .to_vec(),
        ),
        cmd: Some(input.command.to_vec()),
        user: Some(RUN_USER.to_owned()),
        working_dir: Some(WORKING_DIR.to_owned()),
        env: Some(environment),
        open_stdin: Some(true),
        stdin_once: Some(true),
        attach_stdin: Some(true),
        attach_stdout: Some(true),
        attach_stderr: Some(true),
        tty: Some(false),
        labels: Some(labels(input.provider, input.object, input.context)),
        host_config: Some(HostConfig {
            readonly_rootfs: Some(true),
            tmpfs: Some(HashMap::from([(
                WORKING_DIR.to_owned(),
                TMPFS_OPTIONS.to_owned(),
            )])),
            cap_drop: Some(vec!["ALL".to_owned()]),
            security_opt: Some(vec!["no-new-privileges".to_owned()]),
            network_mode: Some("none".to_owned()),
            pids_limit: Some(PIDS_LIMIT),
            memory: Some(MEMORY_BYTES),
            nano_cpus: Some(NANO_CPUS),
            restart_policy: Some(RestartPolicy {
                name: Some(RestartPolicyNameEnum::NO),
                maximum_retry_count: None,
            }),
            auto_remove: Some(false),
            log_config: Some(HostConfigLogConfig {
                typ: Some("none".to_owned()),
                config: None,
            }),
            ..Default::default()
        }),
        ..Default::default()
    }
}

/// Docker's states for every container this provider holds for one object, as the kit's state.
pub fn run_state(states: &[Option<ContainerSummaryStateEnum>]) -> RunState {
    use ContainerSummaryStateEnum as S;
    let mut state = RunState::Stopped;
    for observed in states {
        match observed {
            Some(S::EXITED | S::DEAD) => {}
            Some(
                S::CREATED | S::RUNNING | S::PAUSED | S::RESTARTING | S::REMOVING | S::STOPPING,
            ) => state = RunState::Running,
            Some(S::EMPTY | S::STOPPED) | None => return RunState::Unknown,
        }
    }
    state
}

/// Docker's image references by digest: NAME, possibly with a tag, then `@sha256:` and 64
/// lowercase hex digits; the Type's schema states the same pattern.
pub fn image_by_digest(image: &str) -> bool {
    let Some((name, digest)) = image.split_once('@') else {
        return false;
    };
    let Some(hex) = digest.strip_prefix("sha256:") else {
        return false;
    };
    name.chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphanumeric())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '/' | ':' | '-'))
        && hex.len() == 64
        && hex.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f'))
}
