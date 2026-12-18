//! One suspended, independently verified image per exchange (D-73).
use super::*;
use security_framework::os::macos::code_signing::{
    Flags, GuestAttributes, SecCode, SecRequirement,
};
use std::{
    ffi::CString,
    fs::File,
    io::{self, Read, Write},
    os::{
        fd::{AsFd, AsRawFd},
        unix::ffi::OsStrExt,
    },
    ptr, thread,
};

// Reviewed signer-mac 0.2.0 darwin/arm64. The archive is checked at acceptance.
pub const ARCHIVE: &str = "dcc0088666a1189a47379c6e59db688df6884d3f0801572c5e252d8f75cf02ce";
pub(super) const EXECUTABLE: &str =
    "79a568c58692d1f2cd33fee913b3358d9723106226ecf4d655c3a5e86dc315eb";
pub(super) const CDHASH: &str = "c7465a8d8c34084c0c2ef9b11fd2a85eafa99021";

pub(super) struct Image<'a> {
    pub sha: &'a str,
    pub cdhash: &'a str,
    #[cfg(test)]
    pub args: &'a [&'a str],
    #[cfg(test)]
    pub after_hash: Option<&'a dyn Fn()>,
}
impl Image<'_> {
    pub fn release() -> Self {
        Self {
            sha: EXECUTABLE,
            cdhash: CDHASH,
            #[cfg(test)]
            args: &[],
            #[cfg(test)]
            after_hash: None,
        }
    }
}

pub(super) fn check_platform() -> Result<()> {
    let mut version = [0u8; 64];
    let mut len = version.len();
    // SAFETY: the name is a constant C string. The OS receives a writable
    // buffer with its length and no new value (read only).
    let status = unsafe {
        libc::sysctlbyname(
            c"kern.osproductversion".as_ptr(),
            version.as_mut_ptr().cast(),
            &mut len,
            ptr::null_mut(),
            0,
        )
    };
    if status != 0 || len == 0 || len > version.len() || version[len - 1] != 0 {
        return Err(Error::Platform);
    }
    require_macos(&version[..len - 1])
}

fn os<T, E>(r: std::result::Result<T, E>) -> Result<T> {
    r.map_err(|_| Error::Child)
}
fn ok(code: i32) -> Result<()> {
    if code == 0 { Ok(()) } else { Err(Error::Child) }
}

struct Child {
    pid: libc::pid_t,
    running: bool,
}
impl Child {
    fn spawn(
        path: &Path,
        dir: &File,
        input: &impl AsFd,
        output: &impl AsFd,
        args: &[&str],
    ) -> Result<Self> {
        let path = os(CString::new(path.as_os_str().as_bytes()))?;
        let strings = os(args
            .iter()
            .map(|s| CString::new(*s))
            .collect::<std::result::Result<Vec<_>, _>>())?;
        let mut argv = vec![path.as_ptr().cast_mut()];
        argv.extend(strings.iter().map(|s| s.as_ptr().cast_mut()));
        argv.push(ptr::null_mut());
        let envp = [ptr::null_mut()];
        let null = os(File::options().write(true).open("/dev/null"))?;
        // Keep sources above stderr even if the parent started with closed descriptors.
        let fds = [input.as_fd(), output.as_fd(), null.as_fd()]
            .map(|fd| rustix::io::fcntl_dupfd_cloexec(fd, 3));
        let mut pid = 0;
        let mut actions = ptr::null_mut();
        let mut attr = ptr::null_mut();
        // SAFETY: Darwin initializes these opaque handles on success. Both are
        // destroyed on all subsequent paths. All descriptors, C strings and
        // null-terminated vectors live through spawn. No parent fd is consumed.
        unsafe {
            ok(libc::posix_spawn_file_actions_init(&mut actions))?;
            if let Err(e) = ok(libc::posix_spawnattr_init(&mut attr)) {
                libc::posix_spawn_file_actions_destroy(&mut actions);
                return Err(e);
            }
            let result = (|| {
                let (mut mask, mut defaults) = (0, 0);
                ok(libc::sigemptyset(&mut mask))?;
                ok(libc::sigemptyset(&mut defaults))?;
                ok(libc::sigaddset(&mut defaults, libc::SIGTERM))?;
                ok(libc::sigaddset(&mut defaults, libc::SIGPIPE))?;
                ok(libc::posix_spawnattr_setsigmask(&mut attr, &mask))?;
                ok(libc::posix_spawnattr_setsigdefault(&mut attr, &defaults))?;
                ok(libc::posix_spawnattr_setflags(
                    &mut attr,
                    (libc::POSIX_SPAWN_START_SUSPENDED
                        | libc::POSIX_SPAWN_CLOEXEC_DEFAULT
                        | libc::POSIX_SPAWN_SETSIGMASK
                        | libc::POSIX_SPAWN_SETSIGDEF) as i16,
                ))?;
                // Bind cwd to the checked directory even if its name changes.
                ok(libc::posix_spawn_file_actions_addfchdir_np(
                    &mut actions,
                    dir.as_raw_fd(),
                ))?;
                for (i, fd) in fds.iter().enumerate() {
                    ok(libc::posix_spawn_file_actions_adddup2(
                        &mut actions,
                        os(fd.as_ref())?.as_raw_fd(),
                        i as i32,
                    ))?;
                }
                ok(libc::posix_spawn(
                    &mut pid,
                    path.as_ptr(),
                    &actions,
                    &attr,
                    argv.as_ptr(),
                    envp.as_ptr(),
                ))
            })();
            libc::posix_spawnattr_destroy(&mut attr);
            libc::posix_spawn_file_actions_destroy(&mut actions);
            result?;
        }
        Ok(Self {
            pid,
            running: false,
        })
    }

    fn verify(&self, cdhash: &str) -> Result<()> {
        let mut guest = GuestAttributes::new();
        guest.set_pid(self.pid);
        let requirement: SecRequirement = format!("cdhash H\"{cdhash}\"")
            .parse()
            .map_err(|_| Error::Image)?;
        SecCode::copy_guest_with_attribues(None, &guest, Flags::NONE)
            .and_then(|code| code.check_validity(Flags::NO_NETWORK_ACCESS, &requirement))
            .map_err(|_| Error::Image)
    }
    fn signal(&self, sig: i32) -> Result<()> {
        // SAFETY: we exclusively own this positive unreaped child pid.
        ok(unsafe { libc::kill(self.pid, sig) })
    }
    fn wait(&mut self, block: bool) -> Result<bool> {
        let mut status = 0;
        loop {
            // SAFETY: status is writable and only this guard reaps the child.
            let got = unsafe {
                libc::waitpid(self.pid, &mut status, if block { 0 } else { libc::WNOHANG })
            };
            if got == 0 {
                return Ok(false);
            }
            if got < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                continue;
            }
            self.pid = 0;
            if got < 0 || status != 0 {
                return Err(Error::Child);
            }
            return Ok(true);
        }
    }
}
impl Drop for Child {
    fn drop(&mut self) {
        if self.pid == 0 {
            return;
        }
        if self.running {
            let _ = self.signal(libc::SIGTERM);
            for _ in 0..20 {
                if !matches!(self.wait(false), Ok(false)) {
                    return;
                }
                thread::sleep(Duration::from_millis(10));
            }
        }
        let _ = self.signal(libc::SIGKILL);
        let _ = self.wait(true);
    }
}

pub(super) fn run(
    store: &Store,
    frame: &[u8],
    guard: &Guard<'_>,
    image: Image<'_>,
) -> Result<Zeroizing<Vec<u8>>> {
    let mut binary = Vec::new();
    let (path, file) = store.executable()?;
    file.take(16 * 1024 * 1024 + 1)
        .read_to_end(&mut binary)
        .map_err(|e| {
            custody::unsafe_file(&path, format!("Cannot read signer ({e}). Check access."))
        })?;
    if challenge::hash(&binary) != image.sha {
        return Err(Error::SignerPin(path));
    }
    #[cfg(test)]
    if let Some(swap) = image.after_hash {
        swap()
    }
    #[cfg(test)]
    let args = image.args;
    #[cfg(not(test))]
    let args = &[];
    guard.check()?;
    let (input, writer) = os(io::pipe())?;
    let (reader, output) = os(io::pipe())?;
    let mut child = Child::spawn(&path, &store.slots, &input, &output, args)?;
    drop((input, output));
    // Declared after Child, so unwind and all errors close both ends first.
    let (mut reader, mut writer) = (reader, writer);
    child.verify(image.cdhash)?;
    for fd in [reader.as_fd(), writer.as_fd()] {
        os(rustix::fs::fcntl_setfl(fd, rustix::fs::OFlags::NONBLOCK))?;
    }
    guard.before_send(store)?;
    child.signal(libc::SIGCONT)?;
    child.running = true;
    let mut left = frame;
    while !left.is_empty() {
        guard.check()?;
        match writer.write(left) {
            Ok(0) => return Err(Error::Child),
            Ok(n) => left = &left[n..],
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(5))
            }
            Err(_) => return Err(Error::Child),
        }
    }
    guard.check()?;
    drop(writer);
    let mut bytes = Zeroizing::new(Vec::with_capacity(signer::LIMIT));
    let mut buf = Zeroizing::new([0; 4096]);
    loop {
        guard.check()?;
        match reader.read(&mut *buf) {
            Ok(0) => break,
            Ok(n) if bytes.len() + n <= signer::LIMIT => bytes.extend_from_slice(&buf[..n]),
            Ok(_) => return Err(Error::Reply),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(5))
            }
            Err(_) => return Err(Error::Child),
        }
    }
    drop(reader);
    while !child.wait(false)? {
        guard.check()?;
        thread::sleep(Duration::from_millis(5))
    }
    guard.check()?;
    Ok(bytes)
}
