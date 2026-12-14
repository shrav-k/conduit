//! The one closed shape every run takes: the container's create body, its labels, the identity
//! archive and the reading of Docker's states. Pure functions, tested without Docker.
use bollard::models::{
    ContainerCreateBody, ContainerSummaryStateEnum, HostConfig, HostConfigLogConfig, Mount,
    MountType, RestartPolicy, RestartPolicyNameEnum, VolumeCreateRequest,
};
use runtime_provider_kit::{RunState, names, schemas};
use std::collections::{BTreeMap, HashMap};

/// The worker image's user; no run runs as the provider's own user.
pub const RUN_USER: &str = "10001:10001";
pub const RUN_ID: u64 = 10001;
/// The run's one volume is mounted here and holds the identity folder.
pub const VOLUME_TARGET: &str = "/conduit";
/// The folder inside the volume, and so inside the container, that holds the identity files.
pub const IDENTITY_FOLDER: &str = "identity";
pub const IDENTITY_DIR: &str = "/conduit/identity";
pub const WORKING_DIR: &str = "/tmp";
pub const TMPFS_OPTIONS: &str = "rw,noexec,nosuid,nodev,size=16m";
pub const PIDS_LIMIT: i64 = 64;
pub const MEMORY_BYTES: i64 = 256 * 1024 * 1024;
pub const NANO_CPUS: i64 = 1_000_000_000;
/// The provider's label: the SHA-256 of its home, so no path enters Docker.
pub const PROVIDER_LABEL: &str = "conduit.provider";
/// The object's ID from `run.v1`'s `object`.
pub const OBJECT_LABEL: &str = "conduit.object";

/// What one run's create body is built from; the volume is the one `start` made.
pub struct BodyInput<'a> {
    pub image: &'a str,
    pub command: &'a [String],
    pub environment: &'a BTreeMap<String, String>,
    pub controller_url: &'a str,
    pub provider: &'a str,
    pub object: &'a str,
    pub volume: &'a str,
}

pub fn labels(provider: &str, object: &str) -> HashMap<String, String> {
    HashMap::from([
        (PROVIDER_LABEL.to_owned(), provider.to_owned()),
        (OBJECT_LABEL.to_owned(), object.to_owned()),
    ])
}

/// Docker's label filter for one provider, and for one object when given.
pub fn label_filter(provider: &str, object: Option<&str>) -> HashMap<String, Vec<String>> {
    let mut values = vec![format!("{PROVIDER_LABEL}={provider}")];
    if let Some(object) = object {
        values.push(format!("{OBJECT_LABEL}={object}"));
    }
    HashMap::from([("label".to_owned(), values)])
}

pub fn volume_request(provider: &str, object: &str) -> VolumeCreateRequest {
    VolumeCreateRequest {
        labels: Some(labels(provider, object)),
        ..Default::default()
    }
}

/// The only create body this provider sends: no bind, no device, no network, a read-only root.
pub fn create_body(input: &BodyInput<'_>) -> ContainerCreateBody {
    let mut environment: Vec<String> = input
        .environment
        .iter()
        .map(|(name, value)| format!("{name}={value}"))
        .collect();
    environment.push(format!(
        "{}={}",
        names::CONTROLLER_URL_VARIABLE,
        input.controller_url
    ));
    environment.push(format!("{}={IDENTITY_DIR}", names::IDENTITY_DIR_VARIABLE));
    ContainerCreateBody {
        image: Some(input.image.to_owned()),
        entrypoint: Some(Vec::new()),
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
        labels: Some(labels(input.provider, input.object)),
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
            mounts: Some(vec![Mount {
                typ: Some(MountType::VOLUME),
                source: Some(input.volume.to_owned()),
                target: Some(VOLUME_TARGET.to_owned()),
                read_only: Some(false),
                ..Default::default()
            }]),
            ..Default::default()
        }),
        ..Default::default()
    }
}

/// The identity archive the archive call writes into the run's volume: one 0700 folder owned
/// by the run's user, holding each identity file at 0600, owned by that user.
pub fn identity_archive(files: &BTreeMap<String, String>) -> std::io::Result<Vec<u8>> {
    let allowed = schemas::identity_file_names();
    let mut archive = tar::Builder::new(Vec::new());
    let mut folder = tar::Header::new_ustar();
    folder.set_entry_type(tar::EntryType::Directory);
    folder.set_size(0);
    folder.set_mode(0o700);
    owned(&mut folder);
    folder.set_cksum();
    archive.append_data(&mut folder, format!("{IDENTITY_FOLDER}/"), std::io::empty())?;
    for (name, contents) in files {
        if !allowed.contains(&name.as_str()) {
            return Err(std::io::Error::other("identity file outside the schema"));
        }
        let mut file = tar::Header::new_ustar();
        file.set_entry_type(tar::EntryType::Regular);
        file.set_size(contents.len() as u64);
        file.set_mode(0o600);
        owned(&mut file);
        file.set_cksum();
        archive.append_data(
            &mut file,
            format!("{IDENTITY_FOLDER}/{name}"),
            contents.as_bytes(),
        )?;
    }
    archive.into_inner()
}

fn owned(header: &mut tar::Header) {
    header.set_uid(RUN_ID);
    header.set_gid(RUN_ID);
    header.set_mtime(0);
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
