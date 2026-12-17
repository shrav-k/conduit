//! IFC-061. The exclusive store lease serializes binding and stale socket
//! reclamation. The enclosing directory is private even during bind.
use super::http::Release;
use super::*;
use crate::Shell;
use axum::{
    extract::connect_info::Connected,
    serve::{IncomingStream, Listener},
};
use std::{
    fs, io,
    os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt},
    path::{Component, Path, PathBuf},
    sync::Mutex,
};
use std::{
    pin::Pin,
    sync::Weak,
    task::{Context as TaskContext, Poll},
};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{UnixListener, UnixStream};

const UNSAFE: &str =
    "IFC-061: use an owner-only store directory and a private, unlinked client socket";
const BUSY: &str = "IFC-061: the socket is in use or cannot be proved stale";

fn directory(path: &Path, owner: u32) -> Result<()> {
    if !path.is_absolute() || path.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(UNSAFE.into());
    }
    // A Linux store-checks fixture lives under a temporary test directory,
    // which may be group-writable under the test runner's umask. The store
    // itself and the socket still require private modes and the peer UID.
    for dir in path.ancestors() {
        #[cfg(all(target_os = "linux", feature = "store-checks"))]
        if dir != path {
            break;
        }
        let m = fs::symlink_metadata(dir).map_err(|_| UNSAFE)?;
        if !m.is_dir()
            || (m.uid() != owner && m.uid() != 0)
            || m.mode() & 0o022 != 0
            || (dir == path && (m.uid() != owner || m.mode() & 0o7777 != 0o700))
        {
            return Err(UNSAFE.into());
        }
    }
    Ok(())
}

struct Bound {
    path: PathBuf,
    device: u64,
    inode: u64,
}

impl Bound {
    fn of(path: PathBuf, m: &fs::Metadata, owner: u32) -> Result<Self> {
        if !m.file_type().is_socket() || m.nlink() != 1 || m.uid() != owner {
            return Err(UNSAFE.into());
        }
        Ok(Self {
            path,
            device: m.dev(),
            inode: m.ino(),
        })
    }
    fn same(&self) -> bool {
        fs::symlink_metadata(&self.path).is_ok_and(|m| {
            m.file_type().is_socket()
                && m.dev() == self.device
                && m.ino() == self.inode
                && m.nlink() == 1
        })
    }
    fn remove(&self) -> Result<()> {
        if !self.same() {
            return Err(UNSAFE.into());
        }
        fs::remove_file(&self.path).map_err(|_| UNSAFE.into())
    }
}

pub struct ClientSocket {
    listener: UnixListener,
    bound: Bound,
    owner: u32,
}

impl Writer<'_> {
    /// Call under the same lease used for requests, before publishing readiness.
    pub fn bind_clients(&self) -> Result<ClientSocket> {
        let state = self.store.snapshot()?;
        state.trust.active()?;
        if state.stop.is_some() {
            return Err("OPS-037: controller is stopping".into());
        }
        validate(&state)?;
        platform(&self.store.directory)?;
        ClientSocket::bind(&self.store.directory)
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn platform(directory: &Path) -> Result<()> {
    // Darwin reserves one byte of sun_path for its terminating NUL.
    if directory.join("client.sock").as_os_str().len() > 103 {
        return Err("IFC-061: client.sock exceeds the macOS limit of 103 bytes. Choose a shorter storeDirectory. Nothing changed.".into());
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn platform(_dir: &Path) -> Result<()> {
    #[cfg(all(target_os = "linux", feature = "store-checks"))]
    if cfg!(test) || _dir.join("fixture.json").is_file() {
        return Ok(());
    }
    Err("IFC-061: no verified local client program on this platform".into())
}

impl ClientSocket {
    fn bind(root: &Path) -> Result<Self> {
        let owner = rustix::process::geteuid().as_raw();
        directory(root, owner)?;
        let path = root.join("client.sock");
        match fs::symlink_metadata(&path) {
            Ok(m) => {
                let stale = Bound::of(path.clone(), &m, owner)?;
                if m.mode() & 0o7777 != 0o600 {
                    return Err(UNSAFE.into());
                }
                match std::os::unix::net::UnixStream::connect(&path) {
                    Err(e) if e.kind() == io::ErrorKind::ConnectionRefused => stale.remove()?,
                    _ => return Err(BUSY.into()),
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            _ => return Err(UNSAFE.into()),
        }
        let listener = UnixListener::bind(&path).map_err(|_| BUSY)?;
        let m = fs::symlink_metadata(&path).map_err(|_| UNSAFE)?;
        let bound = Bound::of(path, &m, owner)?;
        let socket = Self {
            listener,
            bound,
            owner,
        };
        fs::set_permissions(socket.path(), fs::Permissions::from_mode(0o600))
            .map_err(|_| UNSAFE)?;
        if !socket.bound.same()
            || fs::symlink_metadata(socket.path())
                .map_err(|_| UNSAFE)?
                .mode()
                & 0o7777
                != 0o600
        {
            return Err(UNSAFE.into());
        }
        Ok(socket)
    }

    pub fn path(&self) -> &Path {
        &self.bound.path
    }
}
impl Drop for ClientSocket {
    fn drop(&mut self) {
        let _ = self.bound.remove();
    }
}

#[derive(Clone)]
pub struct Session {
    peer: Peer,
    connection: Arc<Mutex<Option<Connection>>>,
    gate: Gate,
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("local client")
    }
}

impl Listener for ClientSocket {
    type Io = PrivateStream;
    type Addr = Session;
    async fn accept(&mut self) -> (PrivateStream, Session) {
        loop {
            let (io, _) = Listener::accept(&mut self.listener).await;
            #[cfg(all(target_os = "linux", feature = "store-checks"))]
            let peer = {
                if !io.peer_cred().is_ok_and(|c| c.uid() == self.owner) {
                    continue;
                }
                fixture::synthetic_peer()
            };
            #[cfg(not(all(target_os = "linux", feature = "store-checks")))]
            let Ok(peer) = Peer::read(&io, self.owner) else {
                continue;
            };
            let gate = Gate::default();
            return (
                PrivateStream {
                    io,
                    gate: gate.clone(),
                    retry: None,
                },
                Session {
                    peer,
                    gate,
                    connection: Arc::default(),
                },
            );
        }
    }
    fn local_addr(&self) -> io::Result<Session> {
        Err(io::ErrorKind::Unsupported.into())
    }
}

impl Connected<IncomingStream<'_, ClientSocket>> for Session {
    fn connect_info(stream: IncomingStream<'_, ClientSocket>) -> Self {
        stream.remote_addr().clone()
    }
}

impl Session {
    pub(super) fn protect(&self, shell: &Arc<Shell>, read: Release) -> Result<()> {
        let mut gate = self.gate.lock().map_err(|_| UNSAFE)?;
        if !matches!(*gate, Delivery::Public) {
            *gate = Delivery::Closed;
            return Err(UNSAFE.into());
        }
        *gate = Delivery::Private(Box::new((Arc::downgrade(shell), read)), false);
        Ok(())
    }

    pub(super) fn close(&self) {
        if let Ok(mut g) = self.gate.lock() {
            *g = Delivery::Closed;
        }
    }
    pub(super) fn next_nonce(&self, state: &State, now: Time) -> Result<String> {
        self.connection
            .lock()
            .map_err(|_| UNSAFE)?
            .as_mut()
            .ok_or(UNSAFE)?
            .challenge(state, now)
    }
    /// Only the one-use first-contact exchange accepts an unbound program.
    pub(super) fn request(
        &self,
        writer: &mut Writer<'_>,
        ctx: &conduit_controller::Context,
        parts: &axum::http::request::Parts,
        body: &[u8],
        now: Time,
        receiver: Option<&mut Vec<Intent>>,
    ) -> Result<axum::response::Response> {
        let mut connection = self
            .connection
            .lock()
            .map_err(|_| "ACC-037: unreadable connection")?;
        let state = writer.store.snapshot()?;
        if connection.is_none() {
            *connection = Some(if parts.uri.path() == "/client/join" {
                Connection::first_contact(self.peer, &state)?
            } else {
                Connection::admitted(self.peer, &state)?
            });
        }
        drop(state);
        writer.http_with(
            ctx,
            connection.as_mut().ok_or(UNSAFE)?,
            parts,
            body,
            now,
            receiver,
        )
    }
}

type Gate = Arc<Mutex<Delivery>>;

#[derive(Default)]
enum Delivery {
    #[default]
    Public,
    Private(Box<(Weak<Shell>, Release)>, bool),
    Closed,
}

/// Every nonblocking socket write and its last permission check share
/// the writer lock. A blocked socket rechecks even without write readiness.
pub struct PrivateStream {
    io: UnixStream,
    gate: Gate,
    retry: Option<Pin<Box<tokio::time::Sleep>>>,
}

impl AsyncRead for PrivateStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut TaskContext<'_>,
        b: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_read(cx, b)
    }
}
impl PrivateStream {
    fn later(&mut self, cx: &mut TaskContext<'_>) -> Poll<io::Result<usize>> {
        let timer = self.retry.get_or_insert_with(|| {
            Box::pin(tokio::time::sleep(std::time::Duration::from_millis(20)))
        });
        if timer.as_mut().poll(cx).is_ready() {
            self.retry = None;
            cx.waker().wake_by_ref();
        }
        Poll::Pending
    }
}

impl AsyncWrite for PrivateStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut TaskContext<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        let cut = || io::Error::from(io::ErrorKind::PermissionDenied);
        let permit = match &*self.gate.lock().map_err(|_| cut())? {
            Delivery::Closed => return Poll::Ready(Err(cut())),
            Delivery::Public => None,
            Delivery::Private(permit, _) => Some(*permit.clone()),
        };
        let Some((owner, read)) = permit else {
            return Pin::new(&mut self.io).poll_write(cx, bytes);
        };
        let shell = owner.upgrade().ok_or_else(cut)?;
        let writer = match shell.writer.try_lock() {
            Ok(w) => w,
            Err(std::sync::TryLockError::WouldBlock) => return self.later(cx),
            Err(_) => return Poll::Ready(Err(cut())),
        };
        let state = writer.store.snapshot().map_err(|_| cut())?;
        read.check(&state, &writer.store.turns, &shell.context, Utc::now())
            .map_err(|_| cut())?;
        let result = Pin::new(&mut self.io).poll_write(cx, bytes);
        drop(writer);
        if matches!(result,Poll::Ready(Ok(n)) if n>0)
            && let Delivery::Private(_, written) = &mut *self.gate.lock().map_err(|_| cut())?
        {
            *written = true;
        }
        if result.is_pending() {
            self.later(cx)
        } else {
            self.retry = None;
            result
        }
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<io::Result<()>> {
        // The service returns a bounded, single-frame HTTP/1.1 body. Release
        // its check only once the writer has flushed the last buffered bytes.
        let ready = Pin::new(&mut self.io).poll_flush(cx);
        if matches!(ready, Poll::Ready(Ok(()))) {
            let mut gate = self
                .gate
                .lock()
                .map_err(|_| io::ErrorKind::PermissionDenied)?;
            if matches!(*gate, Delivery::Private(_, true)) {
                *gate = Delivery::Public;
            }
        }
        ready
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_shutdown(cx)
    }
}

#[cfg(target_os = "macos")]
#[test]
fn client_socket_limit_checks_bytes_at_init_and_run() {
    let parent = Path::new("/");
    let n = 103 - parent.join("x/client.sock").as_os_str().len();
    let at_limit = parent.join("x".repeat(n + 1));
    let too_long = parent.join(format!("{}é", "x".repeat(n)));
    assert!(platform(&at_limit).is_ok());
    assert!(crate::daemon::new_store(&at_limit).is_ok());
    for result in [platform(&too_long), crate::daemon::new_store(&too_long)] {
        let error = result.unwrap_err();
        assert!(error.contains("IFC-061") && error.contains("103 bytes"));
    }
    assert!(!too_long.exists());
}
