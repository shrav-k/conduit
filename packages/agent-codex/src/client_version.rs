mod snapshot;
pub(crate) use snapshot::provenance;

use super::{ClientTree, Config, client_command_at, process};
use anyhow::{Context, Result, ensure};
use std::{
    ffi::CString,
    fs,
    os::unix::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::AsyncReadExt,
    process::Command,
    time::{Instant, timeout_at},
};

const NAME: &str = "codex";
pub(super) const RULE: &str = "The codex.v1 client check requires a stable 0.177.x release and, on macOS, OpenAI's Developer ID signature with the codex identifier on the installed file and the running process. Install a supported vendor build (standalone, or npm with one platform payload) and allow process inspection, or bump the range after testing";
const TIMEOUT: Duration = Duration::from_secs(5);

// Ordinary client checks have a separate cap. A guard read instead gives
// resolution, the version probe, confirmation and the request one deadline.
pub(super) fn check_deadline(deadline: Instant) -> Instant {
    deadline.min(Instant::now() + TIMEOUT)
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct FileId {
    dev: u64,
    ino: u64,
    ctime: i64,
    ns: i64,
}
impl FileId {
    fn of(m: &fs::Metadata) -> Self {
        Self {
            dev: m.dev(),
            ino: m.ino(),
            ctime: m.ctime(),
            ns: m.ctime_nsec(),
        }
    }
}

#[derive(Debug)]
pub(super) struct Lost;
impl std::fmt::Display for Lost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "client: codex executable changed or could not be verified. {RULE}"
        )
    }
}
impl std::error::Error for Lost {}

// Follow command aliases without losing the npm package boundary when the
// package itself is a symlink. Never interpret or execute the JS entry.
fn payload(entry: &Path) -> Option<(PathBuf, Option<PathBuf>)> {
    let mut path = entry.to_owned();
    for _ in 0..40 {
        if path.ends_with("@openai/codex/bin/codex.js") {
            let package = path.parent()?.parent()?.canonicalize().ok()?;
            if path.canonicalize().ok()? != package.join("bin/codex.js") {
                return None;
            }
            return Some((npm_payload(&package)?, Some(package)));
        }
        if !path.symlink_metadata().ok()?.is_symlink() {
            let canonical = path.canonicalize().ok()?;
            if canonical != path && canonical.ends_with("@openai/codex/bin/codex.js") {
                path = canonical;
                continue;
            }
            return Some((canonical, None));
        }
        path = path.parent()?.join(path.read_link().ok()?);
    }
    None
}

fn npm_payload(package: &Path) -> Option<PathBuf> {
    let (platform, target) = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => ("darwin-arm64", "aarch64-apple-darwin"),
        ("macos", "x86_64") => ("darwin-x64", "x86_64-apple-darwin"),
        ("linux", "aarch64") => ("linux-arm64", "aarch64-unknown-linux-musl"),
        ("linux", "x86_64") => ("linux-x64", "x86_64-unknown-linux-musl"),
        _ => return None,
    };
    let name = format!("codex-{platform}");
    let mut roots = vec![package.join("node_modules/@openai").join(&name)];
    if let Some(scope) = package.parent().filter(|p| p.ends_with("@openai")) {
        roots.push(scope.join(&name));
    }
    roots.push(package.to_owned());
    let mut resolved = None;
    for root in roots {
        // npm can link an entire platform package. Once that root is
        // resolved, neither the directories below it nor the final file
        // may redirect to another target, even elsewhere in the package.
        match root.symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return None,
            Ok(_) => {}
        }
        let root = root.canonicalize().ok()?;
        let binary = root.join("vendor").join(target).join("bin/codex");
        match binary.symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && root == package => continue,
            Err(_) => return None,
            Ok(_) => {}
        }
        if binary.canonicalize().ok()? != binary
            || resolved.as_ref().is_some_and(|old| old != &binary)
        {
            return None;
        }
        resolved = Some(binary);
    }
    resolved
}

// Preliminary format filter only. The CLI identity on macOS comes from
// the signed requirement. Linux depends on the installation's writers.
fn native_client(file: &fs::File) -> Option<()> {
    use std::os::unix::fs::FileExt;
    let mut magic = [0; 4];
    file.read_exact_at(&mut magic, 0).ok()?;
    #[cfg(target_os = "macos")]
    if !matches!(
        u32::from_be_bytes(magic),
        0xcffaedfe | 0xcafebabe | 0xcafebabf
    ) {
        return None;
    }
    #[cfg(target_os = "linux")]
    if magic != *b"\x7fELF" {
        return None;
    }
    let mut buffer = vec![0; 256 * 1024];
    let mut offset = 0;
    let mut cli = false;
    let mut protocol = false;
    loop {
        let len = file.read_at(&mut buffer, offset).ok()?;
        let contains = |name: &[u8]| {
            // Both slices are live and bounded by their respective lengths.
            !unsafe {
                libc::memmem(
                    buffer.as_ptr().cast(),
                    len,
                    name.as_ptr().cast(),
                    name.len(),
                )
            }
            .is_null()
        };
        cli |= contains(b"codex-cli");
        protocol |= contains(b"turn.completed") || contains(b"account/rateLimits/read");
        if cli && protocol {
            return Some(());
        }
        // Overlap by more than the longest name at a block boundary.
        if len <= 32 {
            return None;
        }
        offset += (len - 32) as u64;
    }
}

struct Payload {
    found: PathBuf,
    path: PathBuf,
    npm_root: Option<PathBuf>,
    file: fs::File,
    id: FileId,
    signature: &'static str,
}

impl Payload {
    fn resolve(c: &Config) -> Result<Self> {
        let found = find(c).with_context(|| format!("client: codex not found on PATH. {RULE}"))?;
        let unsupported = || {
            format!(
                "client: cannot resolve one native Codex payload. Install a resolvable npm layout or a standalone vendor build. {RULE}"
            )
        };
        let (path, npm_root) = payload(&found).with_context(unsupported)?;
        ensure!(is_executable(&path), Lost);
        let file = fs::File::options()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(&path)
            .map_err(|_| Lost)?;
        let id = FileId::of(&file.metadata().map_err(|_| Lost)?);
        native_client(&file).with_context(unsupported)?;
        snapshot::supported_loader(&file).with_context(|| format!(
            "client: unsupported Codex loader layout. Install a standalone vendor build that runs by file identity. {RULE}"
        ))?;
        let signature = (c.client_provenance)(None, &file).with_context(|| {
            format!("client: cannot validate the installed Codex payload's provenance. {RULE}")
        })?;
        let result = Self {
            found,
            path,
            npm_root,
            file,
            id,
            signature,
        };
        result.unchanged()?;
        Ok(result)
    }

    fn unchanged(&self) -> Result<()> {
        ensure!(
            self.path.canonicalize().is_ok_and(|p| p == self.path)
                && self
                    .file
                    .metadata()
                    .is_ok_and(|m| FileId::of(&m) == self.id)
                && self
                    .path
                    .symlink_metadata()
                    .is_ok_and(|m| FileId::of(&m) == self.id),
            Lost
        );
        Ok(())
    }

    fn command(&self, c: &Config, home: &Path, args: &[String]) -> Result<Command> {
        self.unchanged()?;
        let path = snapshot::reference(&self.file).ok_or(Lost)?;
        ensure!(
            path.metadata().is_ok_and(|m| FileId::of(&m) == self.id),
            Lost
        );
        let mut command = client_command_at(c, &path, home, args);
        command.arg0(&self.path);
        if let Some(root) = &self.npm_root {
            command
                .env("CODEX_MANAGED_PACKAGE_ROOT", root)
                .env("CODEX_MANAGED_BY_NPM", "1");
        }
        Ok(command)
    }
}

pub(super) struct Verified {
    image: Payload,
    pub home: PathBuf,
    home_id: (u64, u64),
    pub version: String,
}

fn home_id(home: &Path) -> Result<(u64, u64)> {
    let m = home.symlink_metadata().map_err(|_| Lost)?;
    ensure!(m.is_dir(), Lost);
    Ok((m.dev(), m.ino()))
}

impl Verified {
    pub(super) fn report(&self) -> String {
        format!(
            "client: codex {} at {}, within the tested range 0.177.x",
            self.version,
            self.image.found.display()
        )
    }

    pub(super) fn unchanged(&self) -> Result<()> {
        ensure!(home_id(&self.home)? == self.home_id, Lost);
        self.image.unchanged()
    }

    pub(super) fn command(&self, c: &Config, home: &Path, args: &[String]) -> Result<Command> {
        ensure!(self.home == home && home_id(home)? == self.home_id, Lost);
        self.image.command(c, home, args)
    }

    // The follow-up must still have the same CLI identity before it can
    // create an app-server. Do not consult the installer or PATH again.
    pub(super) async fn revalidate(self: &Arc<Self>, c: &Config, until: Instant) -> Result<()> {
        self.unchanged()?;
        let client = self.clone();
        let provenance = c.client_provenance;
        let verify = tokio::task::spawn_blocking(move || {
            provenance(None, &client.image.file) == Some(client.image.signature)
        });
        ensure!(
            matches!(timeout_at(until, verify).await, Ok(Ok(true))),
            Lost
        );
        self.unchanged()
    }

    pub(super) async fn confirm(
        self: &Arc<Self>,
        c: &Config,
        pid: i32,
        deadline: Instant,
    ) -> Result<()> {
        let client = Arc::clone(self);
        let provenance = c.client_provenance;
        let check = tokio::task::spawn_blocking(move || {
            let image = &client.image;
            snapshot::matches(pid, &image.id)
                && provenance(Some(pid), &image.file) == Some(image.signature)
                && snapshot::matches(pid, &image.id)
        });
        ensure!(
            timeout_at(deadline, check)
                .await
                .is_ok_and(|v| matches!(v, Ok(true))),
            "client: cannot confirm the running Codex payload or validate its signature. {RULE}"
        );
        self.unchanged()
    }

    pub(super) fn record(
        &self,
        index: Option<u64>,
        invocation: Option<&str>,
        turn: usize,
    ) -> Result<()> {
        use std::io::Write;
        let path = self.home.join("client-versions.jsonl");
        let mut file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)?;
        let m = file.metadata()?;
        ensure!(
            m.is_file() && m.nlink() == 1 && m.mode() & 0o077 == 0,
            "unsafe client record"
        );
        let mut line = serde_json::to_vec(&serde_json::json!({
            "index":index,"invocation":invocation,"turn":turn,"version":self.version,"signature":self.image.signature
        }))?;
        line.push(b'\n');
        file.write_all(&line)?;
        file.sync_data()?;
        Ok(())
    }
}

pub(super) type Cache = tokio::sync::Mutex<Option<Arc<Verified>>>;

pub(super) async fn check_login(
    c: &Config,
    tree: &ClientTree,
    home: &Path,
    deadline: Instant,
    start_error: &'static str,
) -> Result<Arc<Verified>> {
    check(c, tree, home.to_owned(), deadline)
        .await
        .map_err(|error| anyhow::anyhow!("{start_error}. {error}"))
}

pub(super) async fn check(
    c: &Config,
    tree: &ClientTree,
    home: PathBuf,
    deadline: Instant,
) -> Result<Arc<Verified>> {
    check_reader(c, tree, home, check_deadline(deadline), None).await
}

pub(super) async fn check_reader(
    c: &Config,
    tree: &ClientTree,
    home: PathBuf,
    deadline: Instant,
    cached: Option<Arc<Verified>>,
) -> Result<Arc<Verified>> {
    let config = c.clone();
    let image = timeout_at(
        deadline,
        tokio::task::spawn_blocking(move || Payload::resolve(&config)),
    )
    .await
    .map_err(|_| Lost)?
    .map_err(|_| Lost)??;
    let home_id = home_id(&home)?;
    let version = if let Some(old) = cached
        && old.image.id == image.id
        && old.image.signature == image.signature
        && old.home == home
        && old.home_id == home_id
    {
        old.version.clone()
    } else {
        let mut command = image.command(c, &home, &["--version".into()])?;
        command.env("HOME", &home);
        version(command, tree, deadline, &image.found).await?
    };
    let client = Arc::new(Verified {
        image,
        home,
        home_id,
        version,
    });
    client.unchanged()?;
    ensure!(Instant::now() < deadline, Lost);
    Ok(client)
}

async fn version(
    command: Command,
    tree: &ClientTree,
    deadline: Instant,
    display: &Path,
) -> Result<String> {
    let bytes = probe(command, tree, deadline).await;
    let version = bytes
        .as_deref()
        .and_then(|b| std::str::from_utf8(b).ok())
        .map(|s| s.strip_suffix('\n').unwrap_or(s))
        .and_then(|s| s.strip_prefix("codex-cli "))
        .filter(|v| valid_version(v))
        .with_context(|| {
            format!(
                "client: codex at {} gave no version this release can read from --version. {RULE}",
                display.display()
            )
        })?;
    ensure!(
        version.strip_prefix("0.177.").is_some_and(number),
        "client: codex {version} at {} is outside the tested range. {RULE}",
        display.display()
    );
    Ok(version.into())
}

fn find(config: &Config) -> Option<PathBuf> {
    if config.program != Path::new(NAME) {
        return Some(config.client_directory().join(&config.program));
    }
    std::env::split_paths(config.env.get("PATH")?)
        .filter(|entry| entry.is_absolute())
        .map(|entry| entry.join(NAME))
        .find(|path| is_executable(path))
}

fn is_executable(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    let Ok(path) = CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    // Keep the path as found while asking the OS whether it is executable.
    unsafe { libc::access(path.as_ptr(), libc::X_OK) == 0 }
}

async fn probe(mut command: Command, tree: &ClientTree, deadline: Instant) -> Option<Vec<u8>> {
    let mut child = {
        let mut state = tree.0.lock().unwrap();
        if state.closed || Instant::now() >= deadline {
            return None;
        }
        let child = command
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let pid = child.id()? as i32;
        state
            .groups
            .insert(pid, process(pid).ok().flatten().map(|p| p.start));
        child
    };
    let group = child.id()? as libc::pid_t;
    let output = timeout_at(deadline, async {
        let mut bytes = Vec::new();
        child
            .stdout
            .take()?
            .take(257)
            .read_to_end(&mut bytes)
            .await
            .ok()?;
        (bytes.len() <= 256).then_some(bytes)
    })
    .await;
    if let Ok(Some(bytes)) = output
        && let Ok(Ok(status)) = timeout_at(deadline, child.wait()).await
    {
        tree.0.lock().unwrap().groups.remove(&group);
        return status.success().then_some(bytes);
    }

    // Signal the new group before reaping its leader, so launchers cannot leave
    // a client behind on a timeout, an oversized reply, or an unreadable pipe.
    unsafe { libc::kill(-group, libc::SIGKILL) };
    let _ = child.start_kill();
    let _ = child.wait().await;
    tree.0.lock().unwrap().groups.remove(&group);
    None
}

fn identifiers(text: &str, prerelease: bool) -> bool {
    text.split('.').all(|id| {
        !id.is_empty()
            && id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
            && (!prerelease || !id.bytes().all(|byte| byte.is_ascii_digit()) || number(id))
    })
}

fn number(text: &str) -> bool {
    !text.is_empty()
        && text.bytes().all(|byte| byte.is_ascii_digit())
        && (text.len() == 1 || !text.starts_with('0'))
}

fn valid_version(version: &str) -> bool {
    let version = match version.split_once('+') {
        Some((version, build)) if identifiers(build, false) => version,
        Some(_) => return false,
        None => version,
    };
    let core = match version.split_once('-') {
        Some((core, prerelease)) if identifiers(prerelease, true) => core,
        Some(_) => return false,
        None => version,
    };
    let mut parts = core.split('.');
    (0..3).all(|_| parts.next().is_some_and(number)) && parts.next().is_none()
}
