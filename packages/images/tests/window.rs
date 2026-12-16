//! Disposable checks for the scheduled linux/arm64 window. Never pull.
//! The operator verifies the OCI chain separately before supplying its digest.
use conduit_images::*;
use std::{
    fs,
    io::{ErrorKind, Read, Write},
    net::Ipv4Addr,
    os::fd::OwnedFd,
    os::unix::fs::PermissionsExt,
    os::unix::{
        net::UnixStream,
        process::{CommandExt, ExitStatusExt},
    },
    panic::{AssertUnwindSafe, catch_unwind, resume_unwind},
    path::{Path, PathBuf},
    process::{Command, ExitStatus, Output, Stdio},
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const ORDER_LABEL: &str = "conduit.test=v-21";
const PROXY: &str = "10.231.21.2";
const SUBNET: &str = "10.231.21.0/28";
const CONTROL: &str = "control.invalid";
const NAMES: [&str; 6] = [
    "chatgpt.com",
    "ab.chatgpt.com",
    "github.com",
    "api.github.com",
    "auth.openai.com",
    CONTROL,
];
const CLI: &str = "/opt/codex/bin/codex";

const STDERR_LIMIT: usize = 8192;
const TRUNCATED: &str = "\n[stderr truncated]";

// Keep a prefix in memory but continue draining both streams until the deadline.
fn append_stderr(bytes: &mut Vec<u8>, chunk: &[u8]) {
    let room = STDERR_LIMIT - bytes.len();
    bytes.extend_from_slice(&chunk[..room.min(chunk.len())]);
    if chunk.len() > room {
        bytes.truncate(STDERR_LIMIT - TRUNCATED.len());
        bytes.extend_from_slice(TRUNCATED.as_bytes());
    }
}

// Only constants leave this function. Even a continuation line or a prefix
// cut in the middle of an endpoint can contain private data.
fn diagnostic(line: &[u8]) -> &'static str {
    const WITHHELD: &str = "[diagnostic withheld]";
    let Some(line) = line.strip_suffix(b"\n") else {
        return WITHHELD;
    };
    let Ok(line) = std::str::from_utf8(line) else {
        return WITHHELD;
    };
    match line {
        "Worker must run as the unprivileged user and group." => "wrong worker identity",
        "Worker requires tini as PID one." => "wrong worker init",
        "Worker homes do not match the state volume layout." => "wrong worker home layout",
        "Worker path does not select the standalone CLI." => "wrong standalone client",
        "Worker cannot traverse the root-owned system directory /etc/codex" => {
            "system directory inaccessible"
        }
        "Fresh volume needs a writable private directory at /conduit/state"
        | "Fresh volume needs a writable private directory at /conduit/state/home"
        | "Fresh volume needs a writable private directory at /conduit/state/codex" => {
            "private worker state inaccessible"
        }
        "Worker needs a readable root-owned regular file at /etc/codex/config.toml"
        | "Worker needs a readable root-owned regular file at /etc/codex/requirements.toml" => {
            "worker configuration inaccessible"
        }
        "Worker tool directory missing." => "worker tool directory missing",
        "Worker tree contains a link, wrong owner or unsafe write permission." => {
            "unsafe worker tree"
        }
        "Worker release is missing a regular executable companion." => "worker companion missing",
        "Worker executable resolves outside the pinned path." => "unexpected worker executable",
        "Fresh worker home already contains a login file." => "worker home was not empty",
        "Dummy login method must be refused with status one." => "wrong dummy refusal status",
        "Refused method left a login file behind." => "refusal left login state",
        "Control failed without the required TLS refusal." => "control TLS refusal missing",
        "Control could not reach the listener after five attempts." => {
            "control listener unreachable"
        }
        _ => {
            let lower = line.to_ascii_lowercase();
            [
                "permission denied",
                "operation not permitted",
                "no such file or directory",
                "read-only file system",
                "connection refused",
                "no space left on device",
                "no such host",
                "no such container",
                "no such image",
                "no such volume",
                "network is unreachable",
                "address already in use",
                "context deadline exceeded",
                "cannot connect to the docker daemon",
            ]
            .into_iter()
            .find(|cause| lower.contains(cause))
            .unwrap_or(WITHHELD)
        }
    }
}

// Reasons are exit statuses and fixed harness errors. Never render a daemon
// string, process environment, shell script, object name or endpoint.
fn failure(args: &[&str], reason: impl std::fmt::Display, stderr: &[u8]) -> String {
    let mut argv = vec!["docker"];
    for &arg in args {
        argv.push(match arg {
            "container" | "image" | "volume" | "network" | "inspect" | "ls" | "rm" | "run"
            | "create" | "connect" | "start" | "stop" | "exec" | "logs" | "cp" | "-a" | "-q"
            | "-i" | "-t" | "--force" | "--format" | "--all" | "--quiet" | "--no-trunc"
            | "--filter" | "--read-only" | "--pull=never" => arg,
            _ => "<redacted>",
        });
    }
    let mut message =
        format!("Window command failed (D-06). Docker {reason}. argv={argv:?}, stderr:");
    if stderr.is_empty() {
        message.push_str(" <empty>");
        return message;
    }
    let end = message.len() + STDERR_LIMIT - TRUNCATED.len();
    let original = stderr.strip_suffix(TRUNCATED.as_bytes());
    for line in original.unwrap_or(stderr).split_inclusive(|&b| b == b'\n') {
        let safe = diagnostic(line);
        if message.len() + 1 + safe.len() > end {
            message.push_str(TRUNCATED);
            return message;
        }
        message.push('\n');
        message.push_str(safe);
    }
    if original.is_some() {
        message.push_str(TRUNCATED);
    }
    message
}

fn invoke(args: &[&str], input: &[u8], seconds: u64) -> Output {
    invoke_until(
        args,
        input,
        Instant::now() + Duration::from_secs(seconds),
        None,
    )
}

fn invoke_until(args: &[&str], input: &[u8], deadline: Instant, cwd: Option<&Path>) -> Output {
    let mut command = Command::new("docker");
    if let Some(dir) = cwd {
        command.current_dir(dir);
    }
    run_command(command, args, input, deadline)
}

// Only the parent endpoints are nonblocking. One loop owns all three and
// can close them immediately, even if a descendant retains a writer.
fn channel() -> std::io::Result<(UnixStream, Stdio)> {
    let (parent, child) = UnixStream::pair()?;
    parent.set_nonblocking(true)?;
    Ok((parent, Stdio::from(OwnedFd::from(child))))
}

fn transfer(result: std::io::Result<usize>) -> std::io::Result<Option<usize>> {
    match result {
        Ok(n) => Ok(Some(n)),
        Err(e) if matches!(e.kind(), ErrorKind::Interrupted | ErrorKind::WouldBlock) => Ok(None),
        Err(e) => Err(e),
    }
}

// Process-group ownership. Each command leads a new process group. The one
// invariant: the harness alone waits for the leader, and keeps it unreaped
// (running, or a zombie observed with WNOWAIT) until no other member of its
// group can run. While the leader is unreaped its PID, and so the group ID,
// cannot be reused, so every signal reaches only this group. This holds for
// success, refusal, timeout and I/O failure alike. The standard library
// never waits for the leader, and no signal targets a single numeric PID.
//
// Limit: a descendant that leaves the group with setsid or setpgid escapes
// this runner. The window's before-and-after inventory catches what it leaves.
//
// The images crate has no dependencies, so the system interfaces are declared
// here. The Darwin layouts were checked against the SDK headers. The Linux
// layouts are the 64-bit glibc and musl ones. The size assertions guard both.
#[cfg(target_os = "macos")]
mod sys {
    pub const SIGCHLD: i32 = 20;
    pub const SA_NOCLDWAIT: i32 = 0x20;
    pub const WNOWAIT: i32 = 0x20;
    #[repr(C)]
    pub struct SigAction {
        pub handler: usize,
        pub mask: u32,
        pub flags: i32,
    }
    #[repr(C, align(8))]
    pub struct SigInfo {
        pub signo: i32,
        pub errno: i32,
        pub code: i32,
        pub pid: i32,
        pub uid: u32,
        pub status: i32,
        pub rest: [u8; 80],
    }
    const _: () = assert!(size_of::<SigAction>() == 16 && size_of::<SigInfo>() == 104);
}

#[cfg(target_os = "linux")]
mod sys {
    pub const SIGCHLD: i32 = 17;
    pub const SA_NOCLDWAIT: i32 = 2;
    pub const WNOWAIT: i32 = 0x0100_0000;
    #[repr(C)]
    pub struct SigAction {
        pub handler: usize,
        pub mask: [u64; 16],
        pub flags: i32,
        pub restorer: usize,
    }
    #[repr(C, align(8))]
    pub struct SigInfo {
        pub signo: i32,
        pub errno: i32,
        pub code: i32,
        pub pad: i32,
        pub pid: i32,
        pub uid: u32,
        pub status: i32,
        pub rest: [u8; 100],
    }
    const _: () = assert!(size_of::<SigAction>() == 152 && size_of::<SigInfo>() == 128);
}

const SIGKILL: i32 = 9;
const SIGTERM: i32 = 15;
const SIG_IGN: usize = 1;
const P_PID: i32 = 1;
const WNOHANG: i32 = 1;
const WEXITED: i32 = 4;
const CLD_EXITED: i32 = 1;
const CLD_KILLED: i32 = 2;
const CLD_DUMPED: i32 = 3;
const EPERM: i32 = 1;
const ESRCH: i32 = 3;
const EINTR: i32 = 4;
const ECHILD: i32 = 10;

unsafe extern "C" {
    fn waitid(kind: i32, id: u32, info: *mut sys::SigInfo, options: i32) -> i32;
    fn killpg(group: i32, signal: i32) -> i32;
    fn sigaction(signal: i32, action: *const sys::SigAction, old: *mut sys::SigAction) -> i32;
}

// Cleanup always has this much time of its own, even after the command
// deadline. TERM first, then KILL repeated until the group is empty.
const TERM_GRACE: Duration = Duration::from_millis(250);
const KILL_GRACE: Duration = Duration::from_secs(2);
const CLEANUP_POLL: Duration = Duration::from_millis(5);
// Darwin lists a group in one snapshot. Linux reads /proc entry by entry,
// so a child forked behind the cursor appears on the next pass.
const QUIET_PASSES: u32 = if cfg!(target_os = "linux") { 2 } else { 1 };

// Every group signal attempt, including refused ones. Tests read it.
static SIGNALS_SENT: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone, Copy, Debug)]
enum Fault {
    Deadline,
    StdoutLimit,
    Io(ErrorKind),
    // waitid reported ECHILD: something other than this runner reaped the
    // leader, so its group ID may be free. Nothing may be signaled.
    Ownership,
    Wait(ErrorKind),
    Signal(ErrorKind),
    Membership(ErrorKind),
    Survivors,
}

impl std::fmt::Display for Fault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Deadline => f.write_str("command deadline expired"),
            Self::StdoutLimit => f.write_str("stdout limit exceeded"),
            Self::Io(kind) => write!(f, "command I/O failed ({kind:?})"),
            Self::Ownership => f.write_str("leader reaped outside the harness"),
            Self::Wait(kind) => write!(f, "leader wait failed ({kind:?})"),
            Self::Signal(kind) => write!(f, "group signal failed ({kind:?})"),
            Self::Membership(kind) => write!(f, "group membership unreadable ({kind:?})"),
            Self::Survivors => f.write_str("group members survived SIGKILL"),
        }
    }
}

fn siginfo() -> sys::SigInfo {
    // SAFETY: plain integers and bytes, for which all zeroes are valid.
    unsafe { std::mem::zeroed() }
}

fn wait_fault() -> Fault {
    let error = std::io::Error::last_os_error();
    if error.raw_os_error() == Some(ECHILD) {
        Fault::Ownership
    } else {
        Fault::Wait(error.kind())
    }
}

// Reports whether the leader has exited, leaving it waitable.
fn leader_exited(pid: i32) -> Result<bool, Fault> {
    loop {
        let mut info = siginfo();
        // SAFETY: info is a zeroed siginfo_t of the platform layout. P_PID
        // selects only this child. WNOWAIT keeps it, and its group ID, reserved.
        let rc = unsafe {
            waitid(
                P_PID,
                pid as u32,
                &mut info,
                WEXITED | WNOHANG | sys::WNOWAIT,
            )
        };
        if rc == 0 {
            return Ok(info.pid == pid);
        }
        if std::io::Error::last_os_error().raw_os_error() != Some(EINTR) {
            return Err(wait_fault());
        }
    }
}

// The sole reaping point. Callers have seen the leader exit.
fn reap(pid: i32) -> Result<ExitStatus, Fault> {
    loop {
        let mut info = siginfo();
        // SAFETY: as above, without WNOWAIT.
        let rc = unsafe { waitid(P_PID, pid as u32, &mut info, WEXITED | WNOHANG) };
        if rc == 0 {
            let status = info.status & 0x7f;
            let raw = match info.code {
                _ if info.pid != pid => return Err(Fault::Wait(ErrorKind::WouldBlock)),
                CLD_EXITED => (info.status & 0xff) << 8,
                CLD_KILLED => status,
                CLD_DUMPED => status | 0x80,
                _ => return Err(Fault::Wait(ErrorKind::InvalidData)),
            };
            return Ok(ExitStatus::from_raw(raw));
        }
        if std::io::Error::last_os_error().raw_os_error() != Some(EINTR) {
            return Err(wait_fault());
        }
    }
}

// Callers confirm ownership with leader_exited immediately before.
fn signal_group(group: i32, signal: i32) -> Result<(), Fault> {
    SIGNALS_SENT.fetch_add(1, Ordering::SeqCst);
    // SAFETY: no pointers. The unreaped leader reserves this group ID.
    if unsafe { killpg(group, signal) } == 0 {
        return Ok(());
    }
    let error = std::io::Error::last_os_error();
    match error.raw_os_error() {
        // Darwin refuses a group holding only the zombie leader with EPERM.
        // A member that really refuses a signal stays visible to enumeration.
        Some(EPERM | ESRCH) => Ok(()),
        _ => Err(Fault::Signal(error.kind())),
    }
}

// Members of the group other than its leader. Zombies of exited members
// count until their new parent reaps them, which launchd does at once.
#[cfg(target_os = "macos")]
fn other_members(group: i32) -> std::io::Result<usize> {
    unsafe extern "C" {
        fn proc_listpids(kind: u32, info: u32, buffer: *mut i32, size: i32) -> i32;
        fn __error() -> *mut i32;
    }
    const PROC_PGRP_ONLY: u32 = 2;
    let mut ids = vec![0i32; 64];
    loop {
        let size = i32::try_from(size_of_val(&ids[..])).unwrap();
        // SAFETY: errno is thread-local and cleared so that an empty group
        // can be told from a failure. ids is writable for size bytes.
        let bytes = unsafe {
            *__error() = 0;
            proc_listpids(PROC_PGRP_ONLY, group as u32, ids.as_mut_ptr(), size)
        };
        let error = std::io::Error::last_os_error();
        if bytes <= 0 && error.raw_os_error() != Some(0) {
            return Err(error);
        }
        let listed = usize::try_from(bytes).unwrap_or(0) / size_of::<i32>();
        // A full buffer may have been cut short. Ask again with more room.
        if listed < ids.len() {
            return Ok(ids[..listed].iter().filter(|&&id| id != group).count());
        }
        ids.resize(ids.len() * 2, 0);
    }
}

// Members of the group other than its leader that can still run. Zombies
// are skipped because a container's PID 1 may never reap them.
#[cfg(target_os = "linux")]
fn other_members(group: i32) -> std::io::Result<usize> {
    let mut running = 0;
    for entry in fs::read_dir("/proc")? {
        let entry = entry?;
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|n| n.parse::<i32>().ok())
        else {
            continue;
        };
        if pid == group {
            continue;
        }
        let stat = match fs::read(entry.path().join("stat")) {
            Ok(stat) => stat,
            Err(e) if e.kind() == ErrorKind::NotFound || e.raw_os_error() == Some(ESRCH) => {
                continue;
            }
            Err(e) => return Err(e),
        };
        // "pid (comm) state ppid pgrp ...", where comm may contain ')'.
        let close = stat
            .iter()
            .rposition(|&b| b == b')')
            .ok_or(ErrorKind::InvalidData)?;
        let mut fields = stat[close + 1..]
            .split(|&b| b == b' ')
            .filter(|f| !f.is_empty());
        let (Some(state), Some(_), Some(pgrp)) = (fields.next(), fields.next(), fields.next())
        else {
            return Err(ErrorKind::InvalidData.into());
        };
        let member = std::str::from_utf8(pgrp).ok().and_then(|p| p.parse().ok()) == Some(group);
        if member && !matches!(state, b"Z" | b"X" | b"x") {
            running += 1;
        }
    }
    Ok(running)
}

// TERM, then KILL on a deadline, until the leader has exited and no other
// member remains; only then reap. The leader is checked before the members:
// once it has exited and no other member is left, nothing can join.
fn stop_and_reap(
    pid: i32,
    list_members: fn(i32) -> std::io::Result<usize>,
) -> Result<ExitStatus, Fault> {
    let start = Instant::now();
    leader_exited(pid)?;
    signal_group(pid, SIGTERM)?;
    let mut quiet = 0;
    loop {
        let exited = leader_exited(pid)?;
        let others = match list_members(pid) {
            Ok(n) => n,
            Err(e) => {
                // Stop uncounted helpers only while the leader reserves the group ID.
                if leader_exited(pid).is_ok() {
                    let _ = signal_group(pid, SIGKILL);
                }
                return Err(Fault::Membership(e.kind()));
            }
        };
        quiet = if exited && others == 0 { quiet + 1 } else { 0 };
        if quiet >= QUIET_PASSES {
            return reap(pid);
        }
        let elapsed = start.elapsed();
        if elapsed >= TERM_GRACE + KILL_GRACE {
            return Err(Fault::Survivors);
        }
        // Repeat KILL: a member forked while an earlier signal was being
        // delivered can miss it on Darwin.
        if quiet == 0 && elapsed >= TERM_GRACE {
            signal_group(pid, SIGKILL)?;
        }
        thread::sleep(CLEANUP_POLL);
    }
}

// Automatic reaping (SIGCHLD ignored or SA_NOCLDWAIT) would let the kernel
// reap the leader and free its group ID while it might still be signaled.
fn refuse_automatic_reaping(args: &[&str]) {
    // SAFETY: plain integers, for which all zeroes are valid.
    let mut old: sys::SigAction = unsafe { std::mem::zeroed() };
    // SAFETY: a null action only reads the current disposition.
    let rc = unsafe { sigaction(sys::SIGCHLD, std::ptr::null(), &mut old) };
    let reason = if rc != 0 {
        "launch refused: the SIGCHLD disposition is unreadable, so the harness cannot own the leader's wait"
    } else if old.handler == SIG_IGN || old.flags & sys::SA_NOCLDWAIT != 0 {
        "launch refused: SIGCHLD is ignored or SA_NOCLDWAIT is set, so the kernel would reap the leader"
    } else {
        return;
    };
    panic!("{}", failure(args, reason, &[]));
}

fn run_command(command: Command, args: &[&str], input: &[u8], deadline: Instant) -> Output {
    refuse_automatic_reaping(args);
    run_group(command, args, input, deadline, other_members)
}

// Darwin cannot create a socket pair close-on-exec atomically, and the
// standard library's posix_spawn passes on every inheritable descriptor. A
// command launched from another test thread in between could inherit a new
// pair and hold this command's output open. One lock spans both steps.
static LAUNCH: Mutex<()> = Mutex::new(());

// Callers have established that this process does not reap automatically.
fn run_group(
    mut command: Command,
    args: &[&str],
    mut input: &[u8],
    deadline: Instant,
    list_members: fn(i32) -> std::io::Result<usize>,
) -> Output {
    let launch = LAUNCH
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let open = || {
        channel().unwrap_or_else(|e| {
            panic!(
                "{}",
                failure(
                    args,
                    format_args!("stream setup failed ({:?})", e.kind()),
                    &[]
                )
            )
        })
    };
    let (stdin, child_in) = open();
    let mut stdin = Some(stdin);
    let (mut stdout, child_out) = open();
    let (mut stderr, child_err) = open();
    assert!(
        Instant::now() < deadline,
        "{}",
        failure(args, "deadline expired before launch", &[])
    );
    let child = command
        .args(args)
        .process_group(0)
        .stdin(child_in)
        .stdout(child_out)
        .stderr(child_err)
        .spawn()
        .unwrap_or_else(|e| {
            panic!(
                "{}",
                failure(args, format_args!("launch failed ({:?})", e.kind()), &[])
            )
        });
    // Only waitid above observes or reaps this PID. Dropping a Child never
    // waits, and none of its wait or kill methods are used.
    let pid = child.id() as i32;
    drop(child);
    // Command retains copies of the child endpoints until it is dropped.
    drop(command);
    drop(launch);
    let mut out = Vec::new();
    let mut err = Vec::new();
    // Inventory and the cumulative access log can contain many rows.
    // Other commands return a single inspection, fixture report or echo.
    let stdout_limit = if matches!(args, ["logs" | "ls", ..] | [_, "ls", ..]) {
        1024 * 1024
    } else {
        (64 * 1024).max(input.len())
    };
    let operation: Result<(), Fault> = (|| {
        let io = |e: std::io::Error| Fault::Io(e.kind());
        let mut buf = [0; 16384];
        let (mut out_done, mut err_done) = (false, false);
        loop {
            if Instant::now() >= deadline {
                return Err(Fault::Deadline);
            }
            let mut progress = false;
            if input.is_empty() {
                stdin.take();
            } else if let Some(n) = transfer(stdin.as_mut().unwrap().write(input)).map_err(io)? {
                if n == 0 {
                    return Err(Fault::Io(ErrorKind::WriteZero));
                }
                input = &input[n..];
                progress = true;
            }
            if !out_done && let Some(n) = transfer(stdout.read(&mut buf)).map_err(io)? {
                if n > stdout_limit - out.len() {
                    return Err(Fault::StdoutLimit);
                }
                out.extend_from_slice(&buf[..n]);
                out_done = n == 0;
                progress = true;
            }
            if !err_done && let Some(n) = transfer(stderr.read(&mut buf)).map_err(io)? {
                append_stderr(&mut err, &buf[..n]);
                err_done = n == 0;
                progress = true;
            }
            // Complete only when every writer has closed and the leader has
            // exited. Either alone leaves the deadline in charge.
            if stdin.is_none() && out_done && err_done && leader_exited(pid)? {
                return Ok(());
            }
            if !progress {
                thread::sleep(
                    Duration::from_millis(10)
                        .min(deadline.saturating_duration_since(Instant::now())),
                );
            }
        }
    })();
    // Close the parent endpoints first, so blocked writers fail rather than wait.
    drop((stdin, stdout, stderr));
    // Cleanup runs on every outcome. After lost ownership nothing is signaled.
    let stopped = match operation {
        Err(Fault::Ownership) => Err(Fault::Ownership),
        _ => stop_and_reap(pid, list_members),
    };
    let (cleanup, status) = match &stopped {
        Ok(status) => ("group signaled and stopped".to_owned(), status.to_string()),
        Err(Fault::Ownership) => (
            "no signal after lost ownership".to_owned(),
            "exit status lost".to_owned(),
        ),
        // The leader stays unreaped, so its group ID stays reserved.
        Err(fault) => (fault.to_string(), "leader left unreaped".to_owned()),
    };
    let cause = match operation {
        Ok(()) => match stopped {
            Ok(status) => {
                return Output {
                    status,
                    stdout: out,
                    stderr: err,
                };
            }
            Err(Fault::Ownership) => Fault::Ownership.to_string(),
            Err(_) => "group cleanup failed".to_owned(),
        },
        Err(fault) => fault.to_string(),
    };
    panic!(
        "{}",
        failure(args, format_args!("{cause} ({cleanup}, {status})"), &err)
    )
}

fn docker(args: &[&str]) -> String {
    docker_in(args, None)
}

fn docker_in(args: &[&str], cwd: Option<&Path>) -> String {
    docker_until(args, cwd, Instant::now() + Duration::from_secs(30))
}

fn docker_until(args: &[&str], cwd: Option<&Path>, deadline: Instant) -> String {
    let out = invoke_until(args, &[], deadline, cwd);
    assert!(
        out.status.success(),
        "{}",
        failure(args, out.status, &out.stderr)
    );
    String::from_utf8(out.stdout)
        .unwrap_or_else(|_| {
            panic!(
                "{}",
                failure(args, "returned non-UTF-8 output", &out.stderr)
            )
        })
        .trim()
        .to_owned()
}

#[test]
fn failures_keep_safe_argv_and_bounded_stderr_without_host_details() {
    let args = ["start", "-a", "test-id"];
    let mut captured = Vec::new();
    append_stderr(&mut captured, b"permission denied\n");
    append_stderr(&mut captured, &vec![b'x'; STDERR_LIMIT * 3]);
    assert_eq!(captured.len(), STDERR_LIMIT);
    let text = failure(&args, "exit status: 1", &captured);
    assert!(text.contains(r#"argv=["docker", "start", "-a", "<redacted>"]"#));
    assert!(text.contains("permission denied") && text.ends_with("[stderr truncated]"));
    let noisy = failure(&args, "failed", &b"=\n".repeat(STDERR_LIMIT / 2));
    assert!(noisy.ends_with(TRUNCATED));
    assert!(noisy.split_once("stderr:").unwrap().1.len() <= STDERR_LIMIT);
    let sensitive = failure(
        &args,
        "failed",
        b"open /private/synthetic/file: permission denied\nTOKEN=synthetic\n",
    );
    assert!(!sensitive.contains("synthetic") && sensitive.contains("permission denied"));
    assert!(failure(&args, "failed", &[]).ends_with("<empty>"));
    assert!(
        failure(
            &["cp", "lds.yaml", "id:/run/conduit/envoy/lds.yaml"],
            "failed",
            b"bad copy"
        )
        .contains(r#"["docker", "cp", "<redacted>", "<redacted>"]"#)
    );
}

#[test]
fn command_regression_only_fixed_causes_survive_daemon_errors() {
    let mut cut = vec![b' '; STDERR_LIMIT - TRUNCATED.len() - "fixturebox".len()];
    cut.extend_from_slice(b"fixturebox.example.invalid: permission denied");
    let cases: &[(&[u8], &str)] = &[
        (b"dial tcp: lookup fixturebox: no such host\n", "fixturebox"),
        (
            b"dial tcp [2001:db8::5]:2376: connect: connection refused\n",
            "2001:db8::5",
        ),
        (
            b"credential helper returned:\nFixtureOpaqueValue42\n",
            "FixtureOpaqueValue42",
        ),
        (&cut, "fixturebo"),
    ];
    let untrusted = failure(
        &["exec", "fixturebox", "opaque", "/private/file"],
        "exit status: 1",
        b"arbitrary unrecognized words\n\xff\npermission denied",
    );
    assert!(untrusted.contains("D-06") && untrusted.contains("exit status: 1"));
    assert!(untrusted.contains("exec") && untrusted.matches("[diagnostic withheld]").count() == 3);
    for private in [
        "fixturebox",
        "opaque",
        "/private",
        "arbitrary",
        "permission denied",
    ] {
        assert!(!untrusted.contains(private));
    }
    let mut leaks = Vec::new();
    for (i, &(diagnostic, private)) in cases.iter().enumerate() {
        let mut captured = Vec::new();
        append_stderr(&mut captured, diagnostic);
        let msg = failure(&["start", "-a", "test-id"], "exit status: 1", &captured);
        if msg.contains(private) {
            leaks.push(i);
        }
    }
    assert!(
        leaks.is_empty(),
        "private data exposed in synthetic cases {leaks:?}"
    );
}

fn offline_shell(script: &str, input: &[u8], deadline: Instant) -> Output {
    let mut command = Command::new("/bin/sh");
    command.env_clear().env("HOME", std::env::temp_dir());
    run_command(command, &["-c", script], input, deadline)
}

fn expect_deadline(script: &str) {
    let start = Instant::now();
    let result = catch_unwind(|| offline_shell(script, &[], start + Duration::from_secs(1)));
    assert!(
        start.elapsed() < Duration::from_secs(2),
        "Inherited writer exceeded the one-second command budget and tolerance"
    );
    let error = result.expect_err("The deadline must reject output held open after child exit");
    assert!(
        error
            .downcast_ref::<String>()
            .is_some_and(|msg| msg.contains("deadline") && msg.contains("group signaled"))
    );
}

#[test]
fn command_regression_deadline_covers_inherited_stdout() {
    expect_deadline("/bin/sleep 3 </dev/null 2>/dev/null & exit 0");
}

#[test]
fn command_regression_deadline_covers_inherited_stderr() {
    expect_deadline("/bin/sleep 3 </dev/null >/dev/null & exit 0");
}

fn check_closed_writer(exit_code: i32) {
    let dir = std::env::temp_dir().join(format!("writer-{}-{exit_code}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let mut cmd = Command::new("/bin/sh");
    cmd.env_clear().current_dir(&dir);
    let deadline = Instant::now() + Duration::from_millis(700);
    let script = r#"
        (
            /bin/sleep 0.1
            exec >/dev/null 2>&1
            i=0
            while [ "$i" -lt 100 ]; do
                if test -f after; then echo alive > late; exit 0; fi
                i=$((i+1))
                /bin/sleep 0.02
            done
        ) </dev/null &
        exit 7
    "#;
    let script = script.replace("exit 7", &format!("exit {exit_code}"));
    let output = run_command(cmd, &["-c", &script], &[], deadline);
    assert_eq!(output.status.code(), Some(exit_code));
    assert!(Instant::now() < deadline);
    thread::sleep(deadline.saturating_duration_since(Instant::now()) + Duration::from_millis(100));
    fs::write(dir.join("after"), b"").unwrap();
    thread::sleep(Duration::from_millis(350));
    let late = dir.join("late").exists();
    fs::remove_file(dir.join("after")).unwrap();
    if late {
        fs::remove_file(dir.join("late")).unwrap();
    }
    fs::remove_dir(dir).unwrap();
    assert!(!late, "helper ran after return and past deadline");
}

#[test]
fn failed_leader_must_leave_no_helper() {
    check_closed_writer(7);
}

#[test]
fn successful_leader_must_leave_no_helper() {
    check_closed_writer(0);
}

#[test]
fn command_preserves_exit_status_and_separate_streams() {
    for code in [0, 1, 3, 7] {
        let out = offline_shell(
            &format!("printf result; printf diagnostic >&2; exit {code}"),
            &[],
            Instant::now() + Duration::from_secs(2),
        );
        assert_eq!(out.status.code(), Some(code));
        assert!(out.stdout == b"result" && out.stderr == b"diagnostic");
    }
    // The status comes from waitid, so check the signal encoding as well.
    for (name, signal) in [("TERM", 15), ("KILL", 9)] {
        let out = offline_shell(
            &format!("printf result; kill -{name} $$"),
            &[],
            Instant::now() + Duration::from_secs(2),
        );
        assert!(out.status.code().is_none() && out.status.signal() == Some(signal));
        assert!(out.stdout == b"result" && out.stderr.is_empty());
    }
}

#[test]
fn command_rejects_excess_stdout() {
    let result = catch_unwind(|| {
        offline_shell(
            "/usr/bin/head -c 1048577 /dev/zero",
            &[],
            Instant::now() + Duration::from_secs(3),
        )
    });
    assert!(result.err().is_some_and(|error| {
        error
            .downcast_ref::<String>()
            .is_some_and(|message| message.contains("stdout limit"))
    }));
}

#[test]
fn command_regression_duplex_io_and_stderr_overflow() {
    let data = b"binary\0".repeat(65536);
    let output = offline_shell(
        "/bin/cat; printf err >&2; exit 3",
        &data,
        Instant::now() + Duration::from_secs(5),
    );
    assert!(output.stdout == data && output.stderr == b"err" && output.status.code() == Some(3));
    let output = offline_shell(
        "/bin/cat >&2; printf done",
        &data,
        Instant::now() + Duration::from_secs(5),
    );
    assert!(output.status.success() && output.stdout == b"done");
    assert_eq!(output.stderr.len(), STDERR_LIMIT);
    assert!(output.stderr.ends_with(TRUNCATED.as_bytes()));
}

#[test]
fn command_regression_shared_deadline_covers_the_next_command() {
    let deadline = Instant::now() + Duration::from_millis(500);
    let first = offline_shell("printf ready", &[], deadline);
    assert!(first.status.success() && first.stdout == b"ready");
    let result = catch_unwind(|| offline_shell("/bin/sleep 3", &[], deadline));
    assert!(result.is_err() && deadline.elapsed() < Duration::from_secs(1));
}

fn panic_text(error: &(dyn std::any::Any + Send)) -> String {
    error
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| error.downcast_ref::<&str>().map(|s| (*s).to_owned()))
        .unwrap_or_default()
}

fn scratch(name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, Ordering::SeqCst);
    let dir =
        std::env::temp_dir().join(format!("conduit-harness-{}-{n}-{name}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    dir
}

// The cleanup table: every command outcome against every helper behaviour.
// Each helper polls for `after`, which the test creates only once the call
// has returned, and writes `late` if it ever sees it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Outcome {
    Success,
    ExitSeven,
    Timeout,
    BrokenInput,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Helper {
    KeepsWriters,
    ClosesWriters,
    IgnoresTerm,
    ForksGrandchild,
}

const LINGER: &str = "i=0; while [ $i -lt 200 ]; do if [ -f after ]; then echo late >late; exit 0; fi; i=$((i+1)); /bin/sleep 0.02; done";

fn cell_script(outcome: Outcome, helper: Helper) -> String {
    let helper = match helper {
        Helper::KeepsWriters => format!("( : >ready; {LINGER} ) </dev/null &"),
        Helper::ClosesWriters => {
            format!("( exec >/dev/null 2>&1; : >ready; {LINGER} ) </dev/null &")
        }
        // The ignored disposition is inherited by every sleep it starts.
        Helper::IgnoresTerm => {
            format!("( trap '' TERM; exec >/dev/null 2>&1; : >ready; {LINGER} ) </dev/null &")
        }
        // The intermediate exits at once, so the grandchild is reparented.
        Helper::ForksGrandchild => {
            format!("( ( : >ready; {LINGER} ) & exit 0 ) </dev/null >/dev/null 2>&1 &")
        }
    };
    let finish = match outcome {
        Outcome::Success => "exit 0",
        Outcome::ExitSeven => "exit 7",
        Outcome::Timeout => "exec /bin/sleep 30",
        // Close the only reader of stdin while input is still pending.
        Outcome::BrokenInput => "exec 0<&-; exec /bin/sleep 30",
    };
    format!(
        "echo $$ >leader\n{helper}\ni=0\nwhile [ ! -f ready ]; do\n  i=$((i+1)); if [ $i -gt 2000 ]; then exit 90; fi; /bin/sleep 0.005\ndone\n{finish}\n"
    )
}

fn cleanup_cell(outcome: Outcome, helper: Helper) -> Result<(), String> {
    let dir = scratch(&format!("{outcome:?}-{helper:?}"));
    let mut command = Command::new("/bin/sh");
    command.env_clear().current_dir(&dir);
    let script = cell_script(outcome, helper);
    let input = if outcome == Outcome::BrokenInput {
        vec![0; 1 << 20]
    } else {
        Vec::new()
    };
    // A retained writer keeps the output open, so the deadline decides.
    let expires = outcome == Outcome::Timeout
        || (helper == Helper::KeepsWriters && outcome != Outcome::BrokenInput);
    let budget = Duration::from_millis(if expires { 1500 } else { 10_000 });
    let start = Instant::now();
    let result = catch_unwind(AssertUnwindSafe(|| {
        run_command(command, &["-c", &script], &input, start + budget)
    }));
    let took = start.elapsed();
    let verdict = (|| -> Result<(), String> {
        match (&result, outcome) {
            (Ok(out), Outcome::Success | Outcome::ExitSeven) if !expires => {
                let code = if outcome == Outcome::Success { 0 } else { 7 };
                if out.status.code() != Some(code) {
                    return Err(format!("returned {} instead of code {code}", out.status));
                }
            }
            (Ok(out), _) => return Err(format!("returned {} instead of failing", out.status)),
            (Err(error), _) => {
                let message = panic_text(&**error);
                let cause = if outcome == Outcome::BrokenInput {
                    "command I/O failed"
                } else {
                    "command deadline expired"
                };
                if (!expires && outcome != Outcome::BrokenInput)
                    || !message.contains(cause)
                    || !message.contains("group signaled and stopped")
                {
                    return Err(format!("unexpected failure: {message}"));
                }
            }
        }
        if took > budget + TERM_GRACE + KILL_GRACE + Duration::from_secs(1) {
            return Err(format!("call took {took:?}"));
        }
        if !dir.join("ready").exists() {
            return Err("helper never became ready".to_owned());
        }
        let group = fs::read_to_string(dir.join("leader")).map_err(|e| e.to_string())?;
        let group = group.trim().parse().map_err(|_| "unreadable leader")?;
        let left = other_members(group).map_err(|e| e.to_string())?;
        if left != 0 {
            return Err(format!("{left} group members outlived the call"));
        }
        fs::write(dir.join("after"), b"").map_err(|e| e.to_string())?;
        thread::sleep(Duration::from_millis(400));
        if dir.join("late").exists() {
            return Err("a helper wrote after the call returned".to_owned());
        }
        Ok(())
    })();
    let _ = fs::remove_dir_all(&dir);
    verdict.map_err(|e| format!("{outcome:?} x {helper:?}: {e}"))
}

fn cleanup_row(outcome: Outcome) {
    let failures: Vec<String> = thread::scope(|scope| {
        [
            Helper::KeepsWriters,
            Helper::ClosesWriters,
            Helper::IgnoresTerm,
            Helper::ForksGrandchild,
        ]
        .map(|helper| scope.spawn(move || cleanup_cell(outcome, helper)))
        .into_iter()
        .filter_map(|cell| cell.join().unwrap().err())
        .collect()
    });
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn cleanup_table_success() {
    cleanup_row(Outcome::Success);
}

#[test]
fn cleanup_table_exit_7() {
    cleanup_row(Outcome::ExitSeven);
}

#[test]
fn cleanup_table_timeout() {
    cleanup_row(Outcome::Timeout);
}

#[test]
fn cleanup_table_broken_input() {
    cleanup_row(Outcome::BrokenInput);
}

#[test]
fn membership_failure_stops_a_term_ignoring_helper() {
    let dir = scratch("membership-failure");
    let mut command = Command::new("/bin/sh");
    command.env_clear().current_dir(&dir);
    let script = cell_script(Outcome::Success, Helper::IgnoresTerm);
    let args = ["-c", &script];
    refuse_automatic_reaping(&args);
    let result = catch_unwind(AssertUnwindSafe(|| {
        run_group(
            command,
            &args,
            &[],
            Instant::now() + Duration::from_secs(10),
            |_| Err(ErrorKind::PermissionDenied.into()),
        )
    }));
    let message = panic_text(&*result.expect_err("unreadable membership must fail cleanup"));
    assert!(
        message.contains("group membership unreadable (PermissionDenied)"),
        "{message}"
    );
    assert!(dir.join("ready").exists(), "helper never ignored TERM");
    let pid = fs::read_to_string(dir.join("leader"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert!(
        leader_exited(pid).unwrap(),
        "failed cleanup must leave the leader waitable"
    );
    fs::write(dir.join("after"), b"").unwrap();
    thread::sleep(Duration::from_millis(400));
    let late = dir.join("late").exists();
    // Restore real enumeration to clean up the fixture, even on the old runner.
    stop_and_reap(pid, other_members).unwrap();
    fs::remove_dir_all(&dir).unwrap();
    assert!(!late, "TERM-ignoring helper wrote after membership failure");
}

const FIXTURE: &str = "IMAGES_HARNESS_FIXTURE";

// Starts this test binary again, as a fixture leading its own group.
fn fixture(kind: &str, dir: &Path, deadline: Instant) -> Output {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command.env_clear().env(FIXTURE, kind).current_dir(dir);
    let args = [
        "harness_fixture",
        "--exact",
        "--test-threads=1",
        "--nocapture",
    ];
    run_command(command, &args, &[], deadline)
}

// A no-op in ordinary runs. The two process tests below select a fixture
// through FIXTURE and run it here, in a fresh process.
#[test]
fn harness_fixture() {
    match std::env::var(FIXTURE).as_deref() {
        Ok("fork-storm") => fork_storm(),
        Ok("automatic-reaping") => automatic_reaping_probe(),
        _ => {}
    }
}

// Leads its group. A single-threaded member forks without pause until
// stopped, so a group signal often arrives while a child is being created.
// (The test harness is multithreaded, and Darwin abandons a fork when another
// thread takes the signal.) A child that finds its parent gone waits for
// `after`, then writes `late` if it is still in the group.
fn fork_storm() -> ! {
    use std::ffi::c_char;
    #[cfg(target_os = "macos")]
    type Mode = u16;
    #[cfg(target_os = "linux")]
    type Mode = u32;
    unsafe extern "C" {
        fn fork() -> i32;
        fn getpid() -> i32;
        fn getppid() -> i32;
        fn getpgrp() -> i32;
        fn usleep(micros: u32) -> i32;
        fn access(path: *const c_char, mode: i32) -> i32;
        fn creat(path: *const c_char, mode: Mode) -> i32;
        fn close(fd: i32) -> i32;
        fn waitpid(pid: i32, status: *mut i32, options: i32) -> i32;
        fn _exit(code: i32) -> !;
    }
    // SAFETY: after fork in a multithreaded process each child makes only
    // async-signal-safe calls on static strings and ends with _exit.
    unsafe {
        let group = getpid();
        if getpgrp() != group {
            _exit(2);
        }
        let storm = fork();
        if storm == 0 {
            let parent = getpid();
            close(creat(c"storming".as_ptr(), 0o600));
            loop {
                let child = fork();
                if child < 0 {
                    _exit(3);
                }
                if child == 0 {
                    usleep(100);
                    if getppid() != parent {
                        let mut waited = 0;
                        while waited < 2000 && access(c"after".as_ptr(), 0) != 0 {
                            usleep(1000);
                            waited += 1;
                        }
                        if access(c"after".as_ptr(), 0) == 0 {
                            usleep(100_000);
                            if getpgrp() == group {
                                close(creat(c"late".as_ptr(), 0o600));
                            }
                        }
                    }
                    _exit(0);
                }
                // Reap without waiting, so this member is nearly always in fork.
                let mut status = 0;
                while waitpid(-1, &mut status, WNOHANG) > 0 {}
            }
        }
        let mut status = 0;
        waitpid(storm, &mut status, 0);
        _exit(3);
    }
}

// Regression: Darwin does not make fork atomic with a group signal, so a single
// signal can miss a child being created. Cleanup must repeat until the group
// is empty, with time of its own after the command deadline.
#[test]
fn timeout_during_helper_start_leaves_no_helper() {
    let mut late = Vec::new();
    for trial in 0..8 {
        let dir = scratch("fork-storm");
        let result = catch_unwind(|| {
            fixture(
                "fork-storm",
                &dir,
                Instant::now() + Duration::from_millis(700),
            )
        });
        let message = panic_text(&*result.expect_err("the storm must outlast its deadline"));
        assert!(message.contains("command deadline expired"), "{message}");
        assert!(dir.join("storming").exists(), "fixture never started");
        fs::write(dir.join("after"), b"").unwrap();
        thread::sleep(Duration::from_millis(400));
        if dir.join("late").exists() {
            late.push(trial);
        }
        fs::remove_dir_all(&dir).unwrap();
    }
    assert!(
        late.is_empty(),
        "a member forked during the stop wrote after return in trials {late:?}"
    );
}

// Runs in a fresh process, which first makes the kernel reap its children.
fn automatic_reaping_probe() {
    // SAFETY: plain integers, for which all zeroes are valid.
    let mut action: sys::SigAction = unsafe { std::mem::zeroed() };
    action.handler = SIG_IGN;
    action.flags = sys::SA_NOCLDWAIT;
    // SAFETY: a fully initialized action with an empty mask.
    assert_eq!(
        unsafe { sigaction(sys::SIGCHLD, &action, std::ptr::null_mut()) },
        0
    );
    let dir = std::env::current_dir().unwrap();
    let shell = || {
        let mut command = Command::new("/bin/sh");
        command.env_clear().current_dir(&dir);
        command
    };
    let script = ["-c", ": >launched; exit 7"];
    let deadline = Instant::now() + Duration::from_secs(5);
    // Refusal case: the runner refuses before launching anything.
    let refused = catch_unwind(AssertUnwindSafe(|| {
        run_command(shell(), &script, &[], deadline)
    }));
    let refused = panic_text(&*refused.expect_err("launch must be refused"));
    assert!(refused.contains("launch refused"), "{refused}");
    assert!(!dir.join("launched").exists());
    // Ownership lost after launch: the kernel reaps the leader at exit.
    let lost = catch_unwind(AssertUnwindSafe(|| {
        run_group(shell(), &script, &[], deadline, other_members)
    }));
    let lost = panic_text(&*lost.expect_err("lost ownership must fail"));
    assert!(
        lost.contains("leader reaped outside the harness")
            && lost.contains("no signal after lost ownership"),
        "{lost}"
    );
    assert!(dir.join("launched").exists());
    assert_eq!(
        SIGNALS_SENT.load(Ordering::SeqCst),
        0,
        "a group signal was attempted after the kernel reaped the leader"
    );
}

// Regression: Without ownership of the leader's wait, no signal target is safe.
#[test]
fn no_signal_after_automatic_reap() {
    let dir = scratch("automatic-reaping");
    let out = fixture(
        "automatic-reaping",
        &dir,
        Instant::now() + Duration::from_secs(30),
    );
    fs::remove_dir_all(&dir).unwrap();
    assert!(
        out.status.success() && String::from_utf8_lossy(&out.stdout).contains("1 passed"),
        "automatic-reaping fixture failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

// Found while looping the table: without the launch lock a command started
// by another thread inherited a fresh socket pair (10 of 1200 launches) and
// held an unrelated command's output open past its deadline.
#[test]
fn concurrent_launches_inherit_no_other_streams() {
    let stop = AtomicBool::new(false);
    let count = || {
        let out = offline_shell("ls /dev/fd", &[], Instant::now() + Duration::from_secs(10));
        String::from_utf8_lossy(&out.stdout)
            .split_whitespace()
            .count()
    };
    let baseline = count();
    let leaks = thread::scope(|scope| {
        for _ in 0..3 {
            scope.spawn(|| {
                while !stop.load(Ordering::SeqCst) {
                    offline_shell(":", &[], Instant::now() + Duration::from_secs(10));
                }
            });
        }
        let leaks = catch_unwind(AssertUnwindSafe(|| {
            (0..400).filter(|_| count() > baseline).count()
        }));
        stop.store(true, Ordering::SeqCst);
        leaks.unwrap_or_else(|panic| resume_unwind(panic))
    });
    assert_eq!(leaks, 0, "launches inherited another command's descriptors");
}

fn field(kind: &str, id: &str, template: &str) -> String {
    docker(&[kind, "inspect", "--format", template, id])
}

fn digest(value: &str) -> bool {
    value.strip_prefix("sha256:").is_some_and(|v| {
        v.len() == 64
            && v.bytes()
                .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
    })
}

fn expected(name: &str) -> String {
    let v = std::env::var(name).unwrap_or_else(|_| {
        panic!("Missing {name}. Supply the recorded image proof before testing.")
    });
    assert!(
        digest(&v),
        "Invalid {name}. Supply the recorded sha256 digest."
    );
    v
}

struct Creation {
    kind: &'static str,
    name: String,
    id: Option<String>,
}

fn cleanup_ids<'a>(
    creations: &[Creation],
    kind: &str,
    label: &str,
    seen: &'a [(String, String)],
) -> Vec<&'a str> {
    creations
        .iter()
        .filter(|c| c.kind == kind)
        .filter_map(|c| {
            let expected = format!("{} {ORDER_LABEL} {label}", c.name);
            let mut matches = seen.iter().filter(|(id, description)| {
                *description == expected && c.id.as_ref().is_none_or(|known| id == known)
            });
            let (id, _) = matches.next()?;
            matches.next().is_none().then_some(id.as_str())
        })
        .collect()
}

#[test]
fn cleanup_requires_creation_evidence_and_both_labels() {
    let mut created = [Creation {
        kind: "container",
        name: "test-1".into(),
        id: Some("owned".into()),
    }];
    let label = "conduit.run=unit";
    let expected = format!("test-1 {ORDER_LABEL} {label}");
    let mut seen = vec![
        ("owned".into(), expected.clone()),
        ("foreign".into(), format!("test-2 conduit.test= {label}")),
    ];
    assert_eq!(cleanup_ids(&created, "container", label, &seen), ["owned"]);
    seen[1].1 = format!("test-2 {ORDER_LABEL} {label}");
    assert_eq!(cleanup_ids(&created, "container", label, &seen), ["owned"]);
    seen[0].1 = format!("test-1 conduit.test= {label}");
    assert!(cleanup_ids(&created, "container", label, &seen).is_empty());
    seen[0].1 = expected.clone();
    seen[0].0 = "replacement".into();
    assert!(cleanup_ids(&created, "container", label, &seen).is_empty());
    created[0].id = None;
    assert_eq!(
        cleanup_ids(&created, "container", label, &seen),
        ["replacement"]
    );
    seen[1].1 = expected;
    assert!(cleanup_ids(&created, "container", label, &seen).is_empty());
}

struct Window {
    base: String,
    worker: String,
    envoy: String,
    run: String,
    label: String,
    creations: Mutex<Vec<Creation>>,
}

fn image(reference: &str) -> String {
    let id = field("image", reference, "{{.Id}}");
    assert!(
        digest(&id) && field("image", &id, "{{.Os}}/{{.Architecture}}") == "linux/arm64",
        "Window platform rule requires a local linux/arm64 image. Check the selected build."
    );
    id
}

fn window(test: impl FnOnce(&Window) + std::panic::UnwindSafe) {
    // Run by Docker's own inspected IDs after comparison. Never forward
    // operator-provided values as command arguments.
    let expected_base = expected("IMAGES_TEST_BASE_ID");
    let expected_worker = expected("IMAGES_TEST_WORKER_ID");
    let manifest = expected("IMAGES_TEST_WORKER_MANIFEST");
    let base = image(BASE_IMAGE);
    let worker = image(CODEX_WORKER_IMAGE);
    assert!(
        base == expected_base && worker == expected_worker,
        "Local image ID differs from the recorded build. Repeat the image checks."
    );
    assert!(
        digest(&format!("sha256:{CODEX_PAYLOAD_SHA256_ARM64}")),
        "Missing vendor executable hash. Verify bin/codex in the pinned archive before the window."
    );
    assert!(
        base != worker
            && manifest != worker
            && manifest != base
            && !RUST_IMAGE.ends_with(&manifest)
            && !ENVOY_IMAGE.ends_with(&manifest)
            && !manifest.ends_with(CODEX_PACKAGE_SHA256_ARM64)
            && !manifest.ends_with(CODEX_PAYLOAD_SHA256_ARM64),
        "The final platform manifest must be distinct from local IDs and input digests. Repeat the OCI comparison."
    );
    for (id, kind) in [(&base, "base"), (&worker, "codex-worker")] {
        assert!(
            field("image", id, r#"{{index .Config.Labels "conduit.image"}}"#) == kind,
            "Local {kind} differs from the recorded build. Repeat the image checks."
        );
    }
    let envoy = image(ENVOY_IMAGE);
    let index = ENVOY_IMAGE.split_once('@').unwrap().1;
    assert!(
        field(
            "image",
            &envoy,
            "{{range .RepoDigests}}{{println .}}{{end}}"
        )
        .lines()
        .any(|r| r.split_once('@').is_some_and(|(name, d)| d == index
            && matches!(name, "envoyproxy/envoy" | "docker.io/envoyproxy/envoy"))),
        "Envoy lacks the pinned repository digest. Pull the exact release before testing."
    );
    let run = format!(
        "images-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let label = format!("conduit.run={run}");
    let w = Window {
        base,
        worker,
        envoy,
        run,
        label,
        creations: Mutex::new(Vec::new()),
    };
    let kinds = ["container", "volume", "network"];
    for kind in kinds {
        assert!(
            w.tagged(kind).is_empty(),
            "Run label already in use. Stop and check existing objects."
        );
    }
    let result = catch_unwind(|| test(&w));
    // A run label discovers candidates only. Never delete an unrecorded
    // object, even when it has the same labels as this test.
    let mut clean = true;
    for kind in kinds {
        let removed = catch_unwind(|| {
            let seen = w.candidates(kind);
            let creations = w.creations.lock().unwrap();
            let ids = cleanup_ids(&creations, kind, &w.label, &seen);
            let expected = creations.iter().filter(|c| c.kind == kind).count();
            let mut success = ids.len() == seen.len() && ids.len() == expected;
            drop(creations);
            for id in ids {
                let mut args = vec![kind, "rm"];
                if kind == "container" {
                    args.push("--force");
                }
                args.push(id);
                success &= catch_unwind(|| docker(&args)).is_ok();
            }
            success && w.tagged(kind).is_empty()
        });
        clean &= removed.unwrap_or(false);
    }
    if !clean {
        eprintln!(
            "Cleanup incomplete for {}. Compare both labels with the starting inventory.",
            w.run
        );
    }
    if let Err(e) = result {
        resume_unwind(e)
    }
    assert!(
        clean,
        "Window cleanup rule failed. Remove only verified run-owned IDs."
    );
}

impl Window {
    // Register the planned unique name before invoking the CLI. On an
    // interrupted create, recovery requires exactly one match by kind,
    // name and both labels. Once the ID is known it must also match.
    fn begin(&self, kind: &'static str, name: &str) -> usize {
        let mut creations = self.creations.lock().unwrap();
        let index = creations.len();
        creations.push(Creation {
            kind,
            name: name.into(),
            id: None,
        });
        index
    }

    fn confirm(&self, index: usize, id: &str) {
        self.creations.lock().unwrap()[index].id = Some(id.into());
    }

    fn container_name(&self) -> String {
        format!(
            "{}-container-{}",
            self.run,
            self.creations.lock().unwrap().len()
        )
    }

    fn candidates(&self, kind: &str) -> Vec<(String, String)> {
        let labels = if kind == "container" {
            ".Config.Labels"
        } else {
            ".Labels"
        };
        let template = r#"{{.Name}} conduit.test={{index LABELS "conduit.test"}} conduit.run={{index LABELS "conduit.run"}}"#.replace("LABELS", labels);
        self.tagged(kind)
            .lines()
            .map(|id| {
                let fields = field(kind, id, &template);
                (id.into(), fields.trim_start_matches('/').into())
            })
            .collect()
    }

    fn tagged(&self, kind: &str) -> String {
        let mut args = vec![kind, "ls", "--quiet"];
        if kind != "volume" {
            args.push("--no-trunc");
        }
        if kind == "container" {
            args.push("--all");
        }
        let run = format!("label={}", self.label);
        args.extend(["--filter", &run]);
        docker(&args)
    }

    fn volume(&self, suffix: &str) -> String {
        let name = format!("{}-{suffix}", self.run);
        assert!(
            !docker(&["volume", "ls", "-q"]).lines().any(|n| n == name),
            "Volume name already exists. Use a fresh window."
        );
        let index = self.begin("volume", &name);
        let v = docker(&[
            "volume",
            "create",
            "--label",
            ORDER_LABEL,
            "--label",
            &self.label,
            &name,
        ]);
        self.confirm(index, &v);
        assert!(
            v == name && self.tagged("volume").lines().any(|id| id == v),
            "Expected a new volume owned by this test."
        );
        v
    }

    fn options<'a>(&'a self, action: &'a str, network: &'a str) -> Vec<&'a str> {
        vec![
            action,
            "--pull=never",
            "--label",
            ORDER_LABEL,
            "--label",
            &self.label,
            "--read-only",
            "--cap-drop",
            "ALL",
            "--security-opt",
            "no-new-privileges",
            "--tmpfs",
            "/tmp:rw,exec,nosuid,nodev,size=64m",
            "--network",
            network,
        ]
    }

    fn create(&self, image: &str, network: &str, options: &[&str], cmd: &[&str]) -> String {
        let mut args = self.options("create", network);
        let volume;
        if image == self.worker {
            let name = self.volume(&format!("state-{}", self.tagged("volume").lines().count()));
            volume = format!("type=volume,src={name},dst={STATE_DIRECTORY}");
            args.extend(["--mount", &volume]);
        }
        let hosts: Vec<_> = NAMES.map(|name| format!("{name}:{PROXY}")).into();
        if image == self.worker && network != "none" {
            for host in &hosts {
                args.extend(["--add-host", host]);
            }
        }
        let name = self.container_name();
        args.extend(["--name", &name]);
        args.extend_from_slice(options);
        args.push(image);
        args.extend_from_slice(cmd);
        let index = self.begin("container", &name);
        let id = docker(&args);
        self.confirm(index, &id);
        assert!(
            self.tagged("container").lines().any(|v| v == id)
                && field("container", &id, "{{.Image}}") == image
                && field("container", &id, "{{.HostConfig.ReadonlyRootfs}}") == "true",
            "Container ownership, image ID or read-only root differs from the window rules."
        );
        if image == self.worker {
            assert!(
                field(
                    "container",
                    &id,
                    "{{range .Mounts}}{{.Type}} {{.Destination}} {{.RW}}{{end}}"
                ) == format!("volume {STATE_DIRECTORY} true"),
                "Worker mounts must expose only fresh state. Check for shadowing mounts."
            );
        }
        id
    }

    fn shell(&self, image: &str, script: &str) -> String {
        let id = self.create(image, "none", &[], &["sh", "-ec", script]);
        let args = ["start", "-a", &id];
        let output = invoke(&args, &[], 30);
        assert!(
            output.status.success() && field("container", &id, "{{.State.ExitCode}}") == "0",
            "Image check failed under the read-only root. {}",
            failure(&args, output.status, &output.stderr)
        );
        String::from_utf8(output.stdout)
            .unwrap_or_else(|_| {
                panic!(
                    "{}",
                    failure(&args, "returned non-UTF-8 output", &output.stderr)
                )
            })
            .trim()
            .to_owned()
    }
}

// The two version records and these image directories are the entire
// public report. Reject unexpected output without printing it.
fn base_evidence(output: &str) -> Option<String> {
    let mut lines = output.lines();
    let mut report = Vec::new();
    for prefix in ["git version ", "Python "] {
        let version = lines.next()?.strip_prefix(prefix)?;
        let mut parts = version.split('.');
        for _ in 0..3 {
            let part = parts.next()?;
            if part.is_empty() || part.len() > 5 || !part.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
        }
        if parts.next().is_some() {
            return None;
        }
        report.push(format!("{prefix}{version}"));
    }
    for line in lines {
        let dir = [
            "/usr/local/cargo",
            "/usr/local/cargo/bin",
            "/usr/local/rustup",
            "/usr/local/rustup/update-hashes",
            "/usr/local/rustup/tmp",
            "/usr/local/rustup/downloads",
            "/usr/local/rustup/toolchains",
        ]
        .into_iter()
        .find(|&dir| dir == line)?;
        report.push(dir.to_owned());
    }
    Some(report.join("\n"))
}

#[test]
fn base_evidence_rejects_unexpected_stdout() {
    let public = "git version 2.39.5\nPython 3.11.2\n/usr/local/cargo/bin";
    assert_eq!(base_evidence(public).as_deref(), Some(public));
    for other in ["unexpected", "/usr/local/cargo/private", "/private/file"] {
        assert!(base_evidence(&format!("{public}\n{other}")).is_none());
        assert!(base_evidence(&public.replace("2.39.5", other)).is_none());
    }
}

#[test]
#[ignore = "needs Docker Desktop in a Docker window"]
fn the_base_runs_as_10001_under_init() {
    window(|w| {
        let observed = w.shell(
            &w.base,
            r#"
test "$(id -u):$(id -g)" = 10001:10001
test "$(readlink /proc/1/exe)" = /opt/conduit/bin/tini
test "$(stat -c %u:%g:%a /conduit)" = 0:0:755
for d in /conduit/state /conduit/state/home /conduit/login; do
    test "$(stat -c %u:%g:%a "$d")" = 10001:10001:700
done
test -z "$(ls -A /conduit/login)"
for d in / /usr /etc /opt; do test ! -w "$d"; done
test "$RUSTUP_HOME" = /usr/local/rustup
test "$(command -v rustc)" = /usr/local/cargo/bin/rustc
rustc --version | grep -q '^rustc 1\.97\.1 '
if command -v node >/dev/null; then exit 1; fi
git --version
python3 --version
find /usr/local/cargo /usr/local/rustup -maxdepth 1 -type d -perm -0002 -print
"#,
        );
        let report = base_evidence(&observed).expect(
            "Base evidence must contain only Git and Python versions and known writable tool directories.",
        );
        eprintln!("Base tool versions and world-writable tool directories\n{report}");
        let bytes = b"a\0b\n\xff\r";
        let mut args = w.options("run", "none");
        let name = w.container_name();
        args.extend([
            "--name",
            &name,
            "-i",
            &w.base,
            "sh",
            "-c",
            "cat; echo err >&2; exit 3",
        ]);
        let index = w.begin("container", &name);
        let out = invoke(&args, bytes, 15);
        w.confirm(index, &field("container", &name, "{{.Id}}"));
        assert!(
            out.stdout == bytes && out.stderr == b"err\n" && out.status.code() == Some(3),
            "Init must preserve binary stdin, separate streams and status 3. {}",
            failure(&args, out.status, &out.stderr)
        );
    });
}

fn ready(id: &str) {
    let start = Instant::now();
    let args = ["exec", id, "test", "-f", "/tmp/ready"];
    loop {
        let result = invoke_until(
            &args,
            &[],
            (start + Duration::from_secs(5)).min(Instant::now() + Duration::from_secs(3)),
            None,
        );
        if result.status.success() {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "Stop test timed out before the readiness marker. {}",
            failure(&args, result.status, &result.stderr)
        );
        thread::sleep(Duration::from_millis(50));
    }
}

#[test]
#[ignore = "needs Docker Desktop in a Docker window"]
fn the_init_forwards_a_stop_and_reaps() {
    window(|w| {
        for (script, code) in [
            ("touch /tmp/ready; exec sleep 1000", "143"),
            (
                r#"trap "echo got >/tmp/g" TERM
sleep 1000 & child=$!
touch /tmp/ready
wait "$child" || :
test -f /tmp/g || exit 2
wait "$child" 2>/dev/null || :
test ! -e "/proc/$child"
"#,
                "0",
            ),
        ] {
            let id = w.create(&w.base, "none", &[], &["sh", "-c", script]);
            docker(&["start", &id]);
            ready(&id);
            let now = Instant::now();
            docker(&["stop", "-t", "10", &id]);
            assert!(
                now.elapsed() < Duration::from_secs(3)
                    && field("container", &id, "{{.State.ExitCode}}") == code,
                "Init did not deliver TERM promptly to the expected process group. Check tini -g."
            );
        }
        w.shell(
            &w.base,
            r#"
(sleep 0.2 & echo $! >/tmp/orphan)
pid=$(cat /tmp/orphan)
test "$(awk '{print $4}' /proc/$pid/stat)" = 1
sleep 1
test ! -e "/proc/$pid"
for p in /proc/[0-9]*/stat; do
    if grep -q ') Z ' "$p" 2>/dev/null; then exit 1; fi
done
"#,
        );
    });
}

// Inspect the read-only installation in a separate container before any CLI
// invocation. Use the pinned image ID again for every subsequent fresh volume.
fn verify_worker(w: &Window) {
    let report = w.shell(
        &w.worker,
        r#"
test "$(id -u):$(id -g)" = 10001:10001 ||
    { echo "Worker must run as the unprivileged user and group." >&2; exit 1; }
test "$(readlink /proc/1/exe)" = /opt/conduit/bin/tini ||
    { echo "Worker requires tini as PID one." >&2; exit 1; }
test "$HOME" = /conduit/state/home && test "$CODEX_HOME" = /conduit/state/codex ||
    { echo "Worker homes do not match the state volume layout." >&2; exit 1; }
test "$(command -v codex)" = /opt/codex/bin/codex ||
    { echo "Worker path does not select the standalone CLI." >&2; exit 1; }
for d in /conduit/state /conduit/state/home /conduit/state/codex; do
    test "$(stat -c %u:%g:%a "$d")" = 10001:10001:700 && test -w "$d" && test -x "$d" ||
        { echo "Fresh volume needs a writable private directory at $d" >&2; exit 1; }
done
test "$(stat -c %u:%g:%a /etc/codex)" = 0:0:755 && test -x /etc/codex ||
    { echo "Worker cannot traverse the root-owned system directory /etc/codex" >&2; exit 1; }
for f in /etc/codex/config.toml /etc/codex/requirements.toml; do
    test -f "$f" && test ! -L "$f" && test -r "$f" && test "$(stat -c %u:%g:%a "$f")" = 0:0:644 ||
        { echo "Worker needs a readable root-owned regular file at $f" >&2; exit 1; }
done
cd /opt/codex
test -d codex-path || { echo "Worker tool directory missing." >&2; exit 1; }
unsafe=$(find . \( -type l -o ! -uid 0 -o ! -gid 0 -o -perm /022 \) -print -quit)
test -z "$unsafe" || { echo "Worker tree contains a link, wrong owner or unsafe write permission." >&2; exit 1; }
for program in bin/codex bin/codex-code-mode-host bin/codex-exec-server codex-path/rg \
               codex-resources/bwrap codex-resources/voice/bin/codex-voice-host; do
    test -f "$program" && test -x "$program" ||
        { echo "Worker release is missing a regular executable companion." >&2; exit 1; }
done
test "$(readlink -f bin/codex)" = /opt/codex/bin/codex ||
    { echo "Worker executable resolves outside the pinned path." >&2; exit 1; }
sha256sum /opt/codex/bin/codex
readelf -h -l -d -W bin/codex
"#,
    );
    let (hash, elf) = report.split_once('\n').unwrap();
    assert!(
        hash == format!("{CODEX_PAYLOAD_SHA256_ARM64}  {CLI}"),
        "codex.v1 client check: installed hash mismatch. Verify the vendor archive and rebuild."
    );
    let mut interpreter = false;
    let mut needed = false;
    for line in elf.lines().map(str::trim) {
        if line.starts_with("[Requesting program interpreter:") {
            assert!(
                !interpreter
                    && matches!(
                        line,
                        "[Requesting program interpreter: /lib/ld-linux-aarch64.so.1]"
                            | "[Requesting program interpreter: /lib/ld-musl-aarch64.so.1]"
                    ),
                "Unsupported interpreter. Install the standalone Linux release."
            );
            interpreter = true;
        }
        if line.contains("(NEEDED)") {
            assert!(!line.contains('/'), "Library search must use system names.");
            needed = true;
        }
    }
    let field = |name: &str| {
        elf.lines()
            .find_map(|line| line.trim().strip_prefix(name))
            .unwrap()
            .trim()
    };
    assert!(
        field("Class:") == "ELF64"
            && field("Data:").contains("little endian")
            && field("Machine:") == "AArch64"
            && matches!(
                field("Type:").split_whitespace().next(),
                Some("EXEC" | "DYN")
            )
            && elf.lines().any(|l| l.trim_start().starts_with("LOAD "))
            && elf
                .lines()
                .filter(|l| l.trim_start().starts_with("INTERP "))
                .count()
                == usize::from(interpreter)
            && (!needed || interpreter)
            && !elf.contains("(RPATH)")
            && !elf.contains("(RUNPATH)"),
        "codex.v1 client check: unexpected ELF layout. Verify the native arm64 release before probing."
    );
    for name in ["config.toml", "requirements.toml"] {
        let text = w.shell(&w.worker, &format!("cat /etc/codex/{name}"));
        let source = fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("codex")
                .join(name),
        )
        .unwrap();
        assert!(
            text == source.trim(),
            "Installed system file differs from the build context. Rebuild the worker."
        );
    }
}

#[test]
#[ignore = "needs Docker Desktop in a Docker window"]
fn the_worker_pins_codex_and_refuses_an_api_key() {
    window(|w| {
        verify_worker(w);
        let result = w.shell(
            &w.worker,
            r#"
exec 3</opt/codex/bin/codex
/opt/codex/bin/codex --version
/proc/self/fd/3 --version
test ! -e "$CODEX_HOME/auth.json" && test ! -L "$CODEX_HOME/auth.json" ||
    { echo "Fresh worker home already contains a login file." >&2; exit 1; }
status=0
printf '%s\n' not-a-key | /opt/codex/bin/codex login --with-api-key 2>&1 || status=$?
test "$status" = 1 || { echo "Dummy login method must be refused with status one." >&2; exit 1; }
test ! -e "$CODEX_HOME/auth.json" && test ! -L "$CODEX_HOME/auth.json" ||
    { echo "Refused method left a login file behind." >&2; exit 1; }
"#,
        );
        let mut lines = result.lines();
        let expected = format!("codex-cli {CODEX_VERSION}");
        assert!(
            lines.next() == Some(&expected) && lines.next() == Some(&expected),
            "codex.v1 client check: direct and held versions must match the release. Check the binary and procfs."
        );
        assert!(
            lines.any(|l| l == "API key login is disabled. Use ChatGPT login instead."),
            "Subscription-only rule did not refuse the dummy method. Check the installed requirements."
        );
    });
}

#[test]
#[ignore = "needs Docker Desktop in a Docker window"]
fn envoy_is_the_pinned_digest() {
    window(|w| {
        let id = w.create(&w.envoy, "none", &["--user", "65532:65532"], &["--version"]);
        let version = docker(&["start", "-a", &id]);
        assert!(
            version.contains(ENVOY_VERSION)
                && field("container", &id, "{{.State.ExitCode}}") == "0",
            "Envoy version differs from the pinned release. Verify the platform and digest."
        );
    });
}

fn overlaps(subnet: &str) -> bool {
    let (addr, width) = subnet
        .split_once('/')
        .expect("Cannot establish network range. Inspect the window inventory.");
    if addr.contains(':') {
        return false;
    }
    let addr = u32::from(addr.parse::<Ipv4Addr>().unwrap());
    let width = width.parse::<u32>().unwrap().min(28);
    let mask = u32::MAX.checked_shl(32 - width).unwrap_or(0);
    addr & mask == u32::from(PROXY.parse::<Ipv4Addr>().unwrap()) & mask
}

fn networks(w: &Window) -> (String, String) {
    let inside = format!("{}-inside", w.run);
    let outside = format!("{}-outside", w.run);
    for row in docker(&[
        "network",
        "ls",
        "--no-trunc",
        "--format",
        "{{.ID}} {{.Name}}",
    ])
    .lines()
    {
        let (id, name) = row.split_once(' ').unwrap();
        let subnets = field(
            "network",
            id,
            "{{range .IPAM.Config}}{{println .Subnet}}{{end}}",
        );
        assert!(
            name != inside && name != outside && !subnets.lines().any(overlaps),
            "Test network name or subnet already in use. Preserve existing networks and reschedule."
        );
    }
    let create = |name: &str, flags: &[&str]| {
        let mut args = vec![
            "network",
            "create",
            "--label",
            ORDER_LABEL,
            "--label",
            &w.label,
        ];
        args.extend_from_slice(flags);
        args.push(name);
        let index = w.begin("network", name);
        let id = docker(&args);
        w.confirm(index, &id);
        id
    };
    let a = create(&inside, &["--internal", "--subnet", SUBNET]);
    let b = create(&outside, &[]);
    assert!(
        field("network", &a, "{{.Internal}}") == "true"
            && field("network", &b, "{{.Internal}}") == "false",
        "Expected separate internal and outbound networks."
    );
    (a, b)
}

fn start_proxy(w: &Window, inside: &str, outside: &str) -> String {
    let vol = w.volume("proxy");
    let mount = format!("type=volume,src={vol},dst=/run/conduit/envoy");
    let helper = w.create(&w.base, "none", &["--mount", &mount], &["true"]);
    let scratch = std::env::temp_dir().join(&w.run);
    fs::create_dir(&scratch).unwrap();
    for (name, contents) in [("bootstrap", BOOTSTRAP), ("cds", CDS), ("lds", LDS)] {
        let filename = format!("{name}.yaml");
        let file = scratch.join(&filename);
        fs::write(&file, contents).unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
        // Keep the private temporary path out of the argument vector.
        docker_in(
            &[
                "cp",
                &filename,
                &format!("{helper}:/run/conduit/envoy/{filename}"),
            ],
            Some(&scratch),
        );
        fs::remove_file(file).unwrap();
    }
    fs::remove_dir(scratch).unwrap();
    let proxy = w.create(
        &w.envoy,
        inside,
        &[
            "--ip",
            PROXY,
            "--user",
            "65532:65532",
            "--memory",
            "128m",
            "--sysctl",
            "net.ipv4.ip_unprivileged_port_start=0",
            "--mount",
            &format!("{mount},readonly"),
        ],
        &["-c", "/run/conduit/envoy/bootstrap.yaml"],
    );
    docker(&["network", "connect", outside, &proxy]);
    docker(&["start", &proxy]);
    proxy
}

// The stream logger can deliver closed connections in batches. Allow for
// a ten-second batch even when a connection just missed the previous flush.
const CONTROL_WAIT: Duration = Duration::from_secs(20);
const DRAIN_WAIT: Duration = Duration::from_secs(12);

// Operational messages go to stderr. Keep only public fixture names from
// stdout, even on errors. Unknown and malformed records must fail the test.
fn access_names(log: &str) -> Vec<&'static str> {
    log.lines()
        .map(|line| {
            let Some(value) = line
                .strip_prefix("{\"sni\":\"")
                .and_then(|s| s.strip_suffix("\"}"))
            else {
                return "[invalid record]";
            };
            NAMES
                .into_iter()
                .find(|&name| name == value)
                .unwrap_or("[unknown SNI]")
        })
        .collect()
}

fn names(proxy: &str, deadline: Instant) -> Vec<&'static str> {
    assert!(
        docker_until(
            &[
                "container",
                "inspect",
                "--format",
                "{{.State.Running}}",
                proxy
            ],
            None,
            deadline
        ) == "true",
        "Proxy exited. Check the listener address and network connections."
    );
    access_names(&docker_until(&["logs", proxy], None, deadline))
}

fn controls(log: &[&str]) -> usize {
    log.iter().filter(|name| **name == CONTROL).count()
}

fn allowed_interval(interval: &[&str]) -> bool {
    interval
        .iter()
        .all(|name| matches!(*name, "chatgpt.com" | "api.github.com" | "auth.openai.com"))
}

fn control_report(log: &[&str], call: usize, waited: Duration) -> String {
    let sample = |matches: bool| {
        let mut lines: Vec<_> = log
            .iter()
            .enumerate()
            .rev()
            .filter(|(_, name)| (**name == CONTROL) == matches)
            .take(4)
            .map(|(i, name)| {
                let line = if NAMES.contains(name) {
                    format!(r#"{{"sni":"{name}"}}"#)
                } else {
                    "[unrecognized record withheld]".to_owned()
                };
                format!("{}: {line}", i + 1)
            })
            .collect();
        lines.reverse();
        lines.join(", ")
    };
    format!(
        "Control call {call} waited {} ms. Expected one new control.invalid SNI \
         (expected {call} total, observed {} in {} lines). Last matching [{}]. Last unmatched [{}].",
        waited.as_millis(),
        controls(log),
        log.len(),
        sample(true),
        sample(false)
    )
}

fn control_ready(log: &[&str], call: usize, waited: Duration) -> Result<bool, String> {
    let n = controls(log);
    let reason = if log.iter().any(|name| !NAMES.contains(name)) {
        "Unexpected SNI or invalid JSON access record."
    } else if n > call {
        "Duplicate control connection."
    } else if waited >= CONTROL_WAIT {
        "Control deadline expired. Check the listener and access log delivery."
    } else if n < call {
        return Ok(false);
    } else if log.first() != Some(&CONTROL) || log.last() != Some(&CONTROL) {
        "The controls must bracket the entire capture."
    } else {
        return Ok(true);
    };
    Err(format!("{reason} {}", control_report(log, call, waited)))
}

#[test]
fn control_waits_for_batched_logs_without_accepting_duplicates() {
    let secs = Duration::from_secs;
    assert_eq!(control_ready(&[], 1, secs(6)), Ok(false));
    assert_eq!(control_ready(&[CONTROL], 1, secs(11)), Ok(true));
    assert_eq!(
        control_ready(&[CONTROL, "chatgpt.com"], 2, secs(11)),
        Ok(false)
    );
    assert_eq!(
        control_ready(&[CONTROL, "chatgpt.com", CONTROL], 2, secs(12)),
        Ok(true)
    );
    assert!(control_ready(&[CONTROL, CONTROL], 1, secs(1)).is_err());
    assert!(control_ready(&[CONTROL; 3], 2, secs(1)).is_err());
    assert!(control_ready(&[], 1, secs(20)).is_err());
    assert!(control_ready(&[CONTROL], 2, secs(20)).is_err());
}

#[test]
fn control_failure_reports_the_call_count_time_and_samples() {
    let empty = control_ready(&[], 1, CONTROL_WAIT).unwrap_err();
    assert!(empty.contains("observed 0 in 0 lines") && empty.contains("Last matching []"));
    let report =
        control_ready(&[CONTROL, "api.github.com"], 2, Duration::from_secs(20)).unwrap_err();
    for observation in [
        "call 2",
        "expected 2",
        "observed 1",
        "20000 ms",
        "control.invalid",
        "api.github.com",
    ] {
        assert!(
            report.contains(observation),
            "missing {observation} in {report}"
        );
    }
}

#[test]
fn control_interval_rejects_even_refused_analytics_and_plugin_connections() {
    assert!(allowed_interval(&[]));
    assert!(allowed_interval(&[
        "chatgpt.com",
        "api.github.com",
        "auth.openai.com"
    ]));
    for name in ["ab.chatgpt.com", "github.com", CONTROL, "unlisted.example"] {
        let log = access_names(&format!(r#"{{"sni":"{name}"}}"#));
        assert!(!allowed_interval(&log));
    }
}

#[test]
fn control_samples_are_bounded_and_withhold_unrecognized_lines() {
    let text = concat!(
        "{\"sni\":\"control.invalid\"}\n",
        "{\"sni\":\"internal.example\"}\n",
        "private-value\n",
        "{\"sni\":\"auth.openai.com\"}\n",
        "{\"sni\":\"github.com\"}\n"
    );
    let log = access_names(text);
    let report = control_ready(&log, 2, Duration::from_millis(45)).unwrap_err();
    assert!(report.contains("withheld") && report.contains("45 ms"));
    assert!(!report.contains("internal") && !report.contains("private"));
    let mut flood = vec![CONTROL; 1000];
    flood.extend(["chatgpt.com"; 1000]);
    let report = control_ready(&flood, 1, Duration::ZERO).unwrap_err();
    assert!(report.contains("observed 1000 in 2000 lines"));
    assert!(report.contains("2000:") && report.len() < 600);
    assert_eq!(report.matches(r#"{"sni":"control.invalid"}"#).count(), 4);
    assert_eq!(report.matches(r#"{"sni":"chatgpt.com"}"#).count(), 4);
    assert!(control_ready(&["chatgpt.com", CONTROL], 1, Duration::ZERO).is_err());
    assert!(control_ready(&[CONTROL, CONTROL, "github.com"], 2, Duration::ZERO).is_err());
}

fn control(w: &Window, inside: &str, proxy: &str, call: usize) -> Vec<&'static str> {
    let id = w.create(
        &w.worker,
        inside,
        &[],
        &[
            "sh",
            "-ec",
            r#"
for attempt in 1 2 3 4 5; do
    status=0
    # One IPv4 target, no curl configuration, proxy, redirect or transfer retry.
    # Retry only a failure to connect, before there could be any TLS SNI.
    curl -q --ipv4 --noproxy '*' --retry 0 --max-time 5 https://control.invalid/ >/dev/null 2>&1 || status=$?
    case "$status" in
        7) sleep 1 ;;
        35|52|56) exit 0 ;;
        *) echo "Control failed without the required TLS refusal." >&2; exit 1 ;;
    esac
done
echo "Control could not reach the listener after five attempts." >&2
exit 1
"#,
        ],
    );
    docker(&["start", "-a", &id]);
    assert!(
        field("container", &id, "{{.State.ExitCode}}") == "0",
        "Control connection did not reach the refusing listener."
    );
    let start = Instant::now();
    loop {
        let log = names(proxy, start + CONTROL_WAIT);
        let waited = start.elapsed();
        if control_ready(&log, call, waited).unwrap_or_else(|failure| panic!("{failure}")) {
            eprintln!("{}", control_report(&log, call, waited));
            return log;
        }
        thread::sleep(Duration::from_millis(250).min(CONTROL_WAIT - waited));
    }
}

#[test]
#[ignore = "needs Docker Desktop in a Docker window"]
fn the_worker_asks_for_no_plugin_or_telemetry_host() {
    window(|w| {
        let (inside, outside) = networks(w);
        verify_worker(w);
        let proxy = start_proxy(w, &inside, &outside);
        let first = control(w, &inside, &proxy, 1);
        for script in [
            "exec /opt/codex/bin/codex login status </dev/null",
            r#"cd /tmp && exec /opt/codex/bin/codex exec --skip-git-repo-check --sandbox danger-full-access -c approval_policy='"never"' 'say hi' </dev/null"#,
        ] {
            let id = w.create(&w.worker, &inside, &[], &["sh", "-ec", script]);
            let args = ["start", "-a", &id];
            let result = invoke(&args, &[], 60);
            let text = String::from_utf8_lossy(&result.stdout).into_owned()
                + &String::from_utf8_lossy(&result.stderr);
            assert!(
                result.status.code() == Some(1)
                    && field("container", &id, "{{.State.ExitCode}}") == "1"
                    && text.contains("Not logged in")
                    && !text.contains("No prompt provided"),
                "Expected a no-login refusal with a nonempty prompt. Check the fresh home and command. {}",
                failure(&args, result.status, &result.stderr)
            );
        }
        // A delayed duplicate of the opening control must not be mistaken
        // for the closing control. Check again before sending it and after
        // one more drain, including the proxy liveness check on each read.
        let before = Instant::now();
        thread::sleep(DRAIN_WAIT);
        let pending = names(&proxy, Instant::now() + CONTROL_WAIT);
        assert!(
            pending.starts_with(&first) && controls(&pending) == 1,
            "Capture changed before the closing control. {}",
            control_report(&pending, 1, before.elapsed())
        );
        let last = control(w, &inside, &proxy, 2);
        let after = Instant::now();
        thread::sleep(DRAIN_WAIT);
        let drained = names(&proxy, Instant::now() + CONTROL_WAIT);
        assert!(
            last.starts_with(&pending) && last == drained,
            "Unstable capture after the closing control. {}",
            control_report(&drained, 2, after.elapsed())
        );
        let interval = &last[first.len()..last.len() - 1];
        let count = |host: &str| interval.iter().filter(|name| **name == host).count();
        eprintln!(
            "Between controls: model {}, refused update {}, refused auth {}, analytics {}, plugin {}",
            count("chatgpt.com"),
            count("api.github.com"),
            count("auth.openai.com"),
            count("ab.chatgpt.com"),
            count("github.com")
        );
        assert!(
            allowed_interval(interval),
            "Unexpected SNI between controls. Check plugin and telemetry settings. Names outside ExtraHosts are unobserved."
        );
    });
}

const BOOTSTRAP: &str = r#"node: {id: images-test, cluster: test}
dynamic_resources:
  lds_config: {resource_api_version: V3, path_config_source: {path: /run/conduit/envoy/lds.yaml}}
  cds_config: {resource_api_version: V3, path_config_source: {path: /run/conduit/envoy/cds.yaml}}
overload_manager:
  resource_monitors:
  - name: envoy.resource_monitors.global_downstream_max_connections
    typed_config:
      "@type": type.googleapis.com/envoy.extensions.resource_monitors.downstream_connections.v3.DownstreamConnectionsConfig
      max_active_downstream_connections: 1024
"#;

const CDS: &str = r#"resources:
- {"@type": type.googleapis.com/envoy.config.cluster.v3.Cluster, name: chatgpt.com, type: LOGICAL_DNS,
   connect_timeout: 5s, dns_lookup_family: V4_ONLY,
   load_assignment: {cluster_name: chatgpt.com, endpoints: [{lb_endpoints: [{endpoint: {address: {socket_address: {address: chatgpt.com, port_value: 443}}}}]}]}}
- {"@type": type.googleapis.com/envoy.config.cluster.v3.Cluster, name: refused, type: STATIC,
   connect_timeout: 1s,
   load_assignment: {cluster_name: refused, endpoints: []}}
"#;

const LDS: &str = r#"resources:
- "@type": type.googleapis.com/envoy.config.listener.v3.Listener
  name: tls-passthrough
  address: {socket_address: {address: 10.231.21.2, port_value: 443}}
  listener_filters:
  - name: envoy.filters.listener.tls_inspector
    typed_config: {"@type": type.googleapis.com/envoy.extensions.filters.listener.tls_inspector.v3.TlsInspector}
  filter_chains:
  - name: "model"
    filter_chain_match: {server_names: [chatgpt.com]}
    filters:
    - name: envoy.filters.network.sni_cluster
      typed_config: {"@type": type.googleapis.com/envoy.extensions.filters.network.sni_cluster.v3.SniCluster}
    - name: envoy.filters.network.tcp_proxy
      typed_config:
        "@type": type.googleapis.com/envoy.extensions.filters.network.tcp_proxy.v3.TcpProxy
        stat_prefix: model
        cluster: refused
        access_log: [{name: envoy.access_loggers.stdout, typed_config: {"@type": type.googleapis.com/envoy.extensions.access_loggers.stream.v3.StdoutAccessLog, log_format: {json_format: {sni: "%REQUESTED_SERVER_NAME%"}}}}]
  default_filter_chain:
    name: "refused"
    filters:
    - name: envoy.filters.network.tcp_proxy
      typed_config:
        "@type": type.googleapis.com/envoy.extensions.filters.network.tcp_proxy.v3.TcpProxy
        stat_prefix: refused
        cluster: refused
        access_log: [{name: envoy.access_loggers.stdout, typed_config: {"@type": type.googleapis.com/envoy.extensions.access_loggers.stream.v3.StdoutAccessLog, log_format: {json_format: {sni: "%REQUESTED_SERVER_NAME%"}}}}]
"#;
