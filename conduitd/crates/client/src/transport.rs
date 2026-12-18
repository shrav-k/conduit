//! IFC-061 and IFC-066. A connection carries one empty probe and at most one proved call.
use crate::{
    Error,
    confirmer_key::Store,
    request_key::{self, Credential, Local, RequestKey, Unavailable},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use chrono::{DateTime, Utc};
use http_body_util::{BodyExt, Full};
use hyper::{HeaderMap, Request, body::Bytes, client::conn::http1, header::HeaderValue};
use hyper_util::rt::TokioIo;
use rustix::fs::{AtFlags, FileType, statat};
use std::{
    collections::BTreeMap,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::{net::UnixStream, time::timeout};
use zeroize::{Zeroize, Zeroizing};

pub(crate) const LIMIT: usize = 1024 * 1024;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(PartialEq, Eq)]
struct Socket(u64, u64, u64, u64);

// Only unit-test fixtures can supply an isolated directory in a user namespace.
pub(crate) fn private_directory(path: &Path) -> crate::confirmer_key::Result<std::fs::File> {
    #[cfg(test)]
    if let Some(base) = tests::fixture_base(path) {
        return Store::fixture_directory(base, path);
    }
    Store::private_directory(path)
}

impl Socket {
    fn check(&self, path: &Path) -> Result<(), Error> {
        if socket(path)? != *self {
            return Err(Error::Replaced {
                check: "Pinned socket or parent directory was replaced.",
            });
        }
        Ok(())
    }
}

fn socket(path: &Path) -> Result<Socket, Error> {
    let parent = private_directory(path.parent().ok_or(Error::Unavailable {
        check: "Socket path has no parent.",
    })?)
    .map_err(|_| Error::Unavailable {
        check: "Parent directory failed the private directory check.",
    })?;
    let dir = parent.metadata().map_err(|_| Error::Unavailable {
        check: "Cannot read parent directory metadata.",
    })?;
    let stat = statat(
        &parent,
        path.file_name().ok_or(Error::Unavailable {
            check: "Socket path has no file name.",
        })?,
        AtFlags::SYMLINK_NOFOLLOW,
    )
    .map_err(|_| Error::Unavailable {
        check: "Socket is missing or inaccessible.",
    })?;
    if FileType::from_raw_mode(stat.st_mode) != FileType::Socket
        || stat.st_uid != dir.uid()
        || stat.st_nlink != 1
    {
        return Err(Error::Unavailable {
            check: "Expected a single-link socket owned by the directory owner.",
        });
    }
    Ok(Socket(
        dir.dev(),
        dir.ino(),
        stat.st_dev as u64,
        stat.st_ino,
    ))
}

#[cfg(test)]
type Authenticate = fn(
    &Credential,
    &dyn Fn() -> bool,
    request_key::Request<'_>,
) -> Result<request_key::Authorization, Unavailable>;

#[derive(Clone)]
pub struct Client {
    path: Arc<Path>,
    socket: Arc<Socket>,
    credential: Arc<Credential>,
    #[cfg(test)]
    authenticate: Authenticate,
}

pub(crate) struct Wire {
    pub path: String,
    pub headers: BTreeMap<String, String>,
    pub body: Bytes,
    pub correlation: Option<String>,
    pub read_only: bool,
}

pub(crate) struct Response {
    pub status: u16,
    pub headers: HeaderMap,
    pub body: Zeroizing<Vec<u8>>,
}

struct Nonce {
    value: String,
    expires: String,
    deadline: i64,
}
pub(crate) fn nonce_chars(s: &str) -> bool {
    (16..=512).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}
impl Response {
    fn nonce(&self, controller: &str) -> Result<Nonce, Error> {
        let malformed = || Error::Challenge {
            check: "Malformed connection challenge.",
        };
        let h = self
            .headers
            .get("www-authenticate")
            .ok_or(Error::Challenge {
                check: "Missing connection nonce.",
            })?
            .to_str()
            .map_err(|_| malformed())?;
        let (id, rest) = h
            .strip_prefix("Conduit controller=\"")
            .and_then(|h| h.split_once("\", nonce=\""))
            .ok_or_else(malformed)?;
        if id != controller {
            return Err(Error::Challenge {
                check: "Nonce belongs to another installation.",
            });
        }
        let (nonce, expires) = rest
            .strip_suffix('"')
            .and_then(|s| s.split_once("\", expires=\""))
            .ok_or_else(malformed)?;
        if !nonce_chars(nonce) || expires.len() > 40 {
            return Err(malformed());
        }
        let end = DateTime::parse_from_rfc3339(expires).map_err(|_| malformed())?;
        if end.timestamp_subsec_nanos() >= 1_000_000_000 || end <= Utc::now() {
            return Err(Error::Challenge {
                check: "Expired or invalid nonce deadline.",
            });
        }
        Ok(Nonce {
            value: nonce.into(),
            expires: expires.into(),
            deadline: end.timestamp_millis(),
        })
    }
}

async fn probe_nonce(tx: &mut Sender, wire: &Wire, controller: &str) -> Result<Nonce, Error> {
    let reply = timeout(CONNECT_TIMEOUT, exchange(tx, wire.request(None)?))
        .await
        .map_err(|_| Error::Challenge {
            check: "Connection challenge timed out.",
        })?
        .ok_or(Error::Challenge {
            check: "Missing or unreadable probe reply.",
        })?;
    if reply.status != 401
        || !reply
            .headers
            .get("conduit-reason")
            .is_some_and(|v| v == "refused")
        || reply
            .headers
            .keys()
            .any(|h| h.as_str().starts_with("conduit-") && h != "conduit-reason")
    {
        return Err(Error::Challenge {
            check: "Expected an unauthenticated refusal to the empty probe.",
        });
    }
    reply.nonce(controller)
}

enum Sender {
    One(http1::SendRequest<Full<Bytes>>),
    #[cfg(feature = "feed-http2")]
    Two(hyper::client::conn::http2::SendRequest<Full<Bytes>>),
}
impl Sender {
    fn is_closed(&self) -> bool {
        match self {
            Self::One(tx) => tx.is_closed(),
            #[cfg(feature = "feed-http2")]
            Self::Two(tx) => tx.is_closed(),
        }
    }
    async fn send(
        &mut self,
        request: Request<Full<Bytes>>,
    ) -> Option<hyper::Response<hyper::body::Incoming>> {
        match self {
            Self::One(tx) => tx.send_request(request).await.ok(),
            #[cfg(feature = "feed-http2")]
            Self::Two(tx) => {
                let mut request = request;
                *request.uri_mut() = format!("http://localhost{}", request.uri().path())
                    .parse()
                    .ok()?;
                *request.version_mut() = hyper::Version::HTTP_2;
                tx.send_request(request).await.ok()
            }
        }
    }
}
async fn exchange(tx: &mut Sender, request: Request<Full<Bytes>>) -> Option<Response> {
    receive(tx, request, false).await.map(|(r, _)| r)
}
async fn receive(
    tx: &mut Sender,
    request: Request<Full<Bytes>>,
    stream: bool,
) -> Option<(Response, Option<hyper::body::Incoming>)> {
    let (parts, mut body) = tx.send(request).await?.into_parts();
    let headers = parts.headers;
    if headers
        .keys()
        .any(|k| headers.get_all(k).iter().count() != 1)
        || headers.contains_key("content-encoding")
        || headers
            .get("transfer-encoding")
            .is_some_and(|v| v != "chunked" || headers.contains_key("content-length"))
    {
        return None;
    }
    if stream && parts.status == 200 {
        if parts.version != hyper::Version::HTTP_2
            || !headers
                .get("content-type")
                .is_some_and(|v| v == "text/event-stream")
            || !headers
                .get("cache-control")
                .is_some_and(|v| v == "no-store")
            || !headers
                .get("conduit-outcome")
                .is_some_and(|v| v == "succeeded")
            || headers.keys().any(|k| {
                k.as_str().starts_with("conduit-")
                    && !matches!(k.as_str(), "conduit-interface" | "conduit-outcome")
            })
        {
            return None;
        }
        return Some((
            Response {
                status: 200,
                headers,
                body: Zeroizing::new(vec![]),
            },
            Some(body),
        ));
    }
    // Reserve once so a growing body cannot leave private fragments in
    // allocations released before the zeroizing owner drops.
    let capacity = headers
        .get("content-length")
        .and_then(|v| v.to_str().ok()?.parse::<usize>().ok())
        .unwrap_or(LIMIT);
    if capacity > LIMIT {
        return None;
    }
    let mut data = Zeroizing::new(Vec::with_capacity(capacity));
    while let Some(frame) = body.frame().await {
        let chunk = frame.ok()?.into_data().ok()?;
        if chunk.len() > capacity - data.len() {
            return None;
        }
        data.extend_from_slice(&chunk);
    }
    Some((
        Response {
            status: parts.status.as_u16(),
            headers,
            body: data,
        },
        None,
    ))
}

impl Drop for Wire {
    fn drop(&mut self) {
        for v in self.headers.values_mut() {
            v.zeroize();
        }
    }
}

impl Wire {
    pub(crate) fn route(&self) -> Result<String, Error> {
        let raw = B64
            .decode(self.headers.get("conduit-route").ok_or(Error::input(
                "IFC-065 missing route. Select a local Conduit.",
            ))?)
            .map_err(|_| Error::input("IFC-065 invalid route encoding. Prepare the call again."))?;
        serde_json::from_slice(&raw)
            .map_err(|_| Error::input("IFC-065 malformed route JSON. Prepare the call again."))
    }
    pub(crate) fn private(exchange: &str, body: Zeroizing<Vec<u8>>) -> Self {
        Self {
            path: format!("/client/{exchange}"),
            read_only: matches!(
                exchange,
                "inbox" | "evidence" | "export" | "lookup" | "challenge" | "history" | "stream"
            ),
            headers: BTreeMap::new(),
            body: Bytes::from_owner(body),
            correlation: None,
        }
    }

    fn request(
        &self,
        proof: Option<request_key::Authorization>,
    ) -> Result<Request<Full<Bytes>>, Error> {
        let mut request = Request::post(&self.path)
            .header("host", "localhost")
            .header("content-type", "application/json");
        if self.path.starts_with("/client/") {
            request = request.header("cache-control", "no-store");
        }
        let mut body = Bytes::new();
        if let Some(proof) = proof {
            let (value, _) = proof.into_header();
            let mut auth =
                HeaderValue::from_maybe_shared(Bytes::from_owner(value)).map_err(|_| {
                    Error::input("IFC-066 malformed proof header. Check the request provider.")
                })?;
            auth.set_sensitive(true);
            request = request.header("authorization", auth);
            for (name, value) in &self.headers {
                let mut header = HeaderValue::from_maybe_shared(Bytes::from_owner(Zeroizing::new(
                    value.clone(),
                )))
                .map_err(|_| {
                    Error::input("IFC-065 invalid metadata header. Check the request metadata.")
                })?;
                header.set_sensitive(true);
                request = request.header(name, header);
            }
            body = self.body.clone();
        }
        request.body(Full::new(body)).map_err(|_| {
            Error::input("IFC-064 invalid HTTP request. Check the export and metadata.")
        })
    }
    pub fn reply_error(&self, check: &'static str) -> Error {
        if self.read_only {
            return Error::Unread { check };
        }
        Error::Uncertain {
            check,
            repair: match self.path.as_str() {
                "/client/join" => {
                    "Preserve local enrollment state. Check the original join before requesting another invitation."
                }
                "/client/answer" => "Request a fresh challenge before continuing.",
                "/client/task" => "Read the task state under IFC-072 before continuing.",
                "/client/secret-read" | "/client/secret-write" => {
                    "Check the original action before requesting a fresh challenge."
                }
                _ => "Look up the original request under IFC-080 before acting.",
            },
            correlation: self.correlation.clone(),
        }
    }
}

async fn connect(path: &Path, pinned: &Socket, owner: u32) -> Result<Sender, Error> {
    connection(path, pinned, owner, false).await
}
async fn connection(
    path: &Path,
    pinned: &Socket,
    owner: u32,
    http2: bool,
) -> Result<Sender, Error> {
    let io = UnixStream::connect(path)
        .await
        .map_err(|_| Error::Unavailable {
            check: "Socket connection failed.",
        })?;
    if io
        .peer_cred()
        .map_err(|_| Error::Unavailable {
            check: "Peer user could not be verified.",
        })?
        .uid()
        != owner
    {
        return Err(Error::Unavailable {
            check: "Peer user differs from the socket owner.",
        });
    }
    pinned.check(path)?;
    if http2 {
        #[cfg(feature = "feed-http2")]
        {
            let (tx, conn) =
                hyper::client::conn::http2::Builder::new(hyper_util::rt::TokioExecutor::new())
                    .max_header_list_size(32768)
                    .handshake(TokioIo::new(io))
                    .await
                    .map_err(|_| Error::Unavailable {
                        check: "IFC-075 HTTP/2 handshake failed.",
                    })?;
            tokio::spawn(conn);
            return Ok(Sender::Two(tx));
        }
        #[cfg(not(feature = "feed-http2"))]
        return Err(Error::input(
            "IFC-075 enable feed-http2 or use long polling.",
        ));
    }
    let (sender, conn) = http1::Builder::new()
        .max_headers(64)
        .max_buf_size(32768)
        .handshake(TokioIo::new(io))
        .await
        .map_err(|_| Error::Unavailable {
            check: "HTTP handshake failed.",
        })?;
    tokio::spawn(conn);
    Ok(Sender::One(sender))
}

pub(crate) type Live = Arc<dyn Fn() -> bool + Send + Sync>;

impl Client {
    /// Pin the socket and public binding. Use a new Client after replacement.
    pub fn new(path: &Path, credential: Credential) -> Result<Self, Error> {
        if !cfg!(any(target_os = "macos", test)) {
            return Err(Error::Proof(Unavailable::Platform));
        }
        credential.validate().map_err(Error::Proof)?;
        Ok(Self {
            path: path.into(),
            socket: Arc::new(socket(path)?),
            credential: Arc::new(credential),
            #[cfg(test)]
            authenticate: |cred, current, req| Local::new(cred, current).authenticate(req),
        })
    }

    pub fn controller(&self) -> &str {
        &self.selection().controller
    }

    pub fn client_id(&self) -> &str {
        &self.selection().client
    }

    pub fn interface(&self) -> &str {
        &self.credential.selection().interface
    }

    pub(crate) fn selection(&self) -> &request_key::Selection {
        self.credential.selection()
    }

    async fn connect(&self, owner: u32) -> Result<Sender, Error> {
        connect(&self.path, &self.socket, owner).await
    }

    pub(crate) async fn send_once(&self, wire: Wire) -> Result<(Wire, Response), Error> {
        self.send_checked(wire, Arc::new(|| true)).await
    }

    pub(crate) async fn send_checked(
        &self,
        wire: Wire,
        valid: Live,
    ) -> Result<(Wire, Response), Error> {
        self.send_body(wire, valid, None)
            .await
            .map(|(w, r, _)| (w, r))
    }
    pub(crate) async fn send_body(
        &self,
        mut wire: Wire,
        valid: Live,
        last: Option<&str>,
    ) -> Result<(Wire, Response, Option<hyper::body::Incoming>), Error> {
        if !valid() {
            return Err(Error::Stale);
        }
        if wire.body.len() > LIMIT {
            return Err(Error::input(
                "IFC-064 request body exceeds 1 MiB. Reduce the arguments.",
            ));
        }
        if let Some(id) = &wire.correlation {
            wire.headers
                .insert("conduit-correlation".into(), encode(id)?);
        }
        let s = self.credential.selection();
        for (name, id) in [
            ("conduit-client", &s.client),
            ("conduit-interface", &s.interface),
        ] {
            wire.headers.insert(name.into(), encode(id)?);
        }
        // Leave room for the request line, ordinary HTTP fields and proof.
        if wire
            .headers
            .iter()
            .map(|(k, v)| k.len() + v.len() + 4)
            .sum::<usize>()
            > 24 * 1024
        {
            return Err(Error::input(
                "IFC-065 metadata exceeds 24 KiB. Shorten the request headers.",
            ));
        }
        self.socket.check(&self.path)?;
        let mut tx = timeout(CONNECT_TIMEOUT, async {
            let owner = rustix::process::geteuid().as_raw();
            if last.is_some() {
                connection(&self.path, &self.socket, owner, true).await
            } else {
                self.connect(owner).await
            }
        })
        .await
        .map_err(|_| Error::Unavailable {
            check: "Socket connection timed out.",
        })??;
        let wire = Arc::new(wire);
        let active = Arc::new(());
        // Only an expired proof can cause another empty probe. Never repeat the call.
        for _ in 0..2 {
            let challenge = probe_nonce(&mut tx, &wire, &s.controller).await?;
            let deadline = challenge.deadline;
            let previous = challenge.value.clone();
            let (path, stamp, credential, call) = (
                self.path.clone(),
                self.socket.clone(),
                self.credential.clone(),
                wire.clone(),
            );
            #[cfg(test)]
            let authenticate = self.authenticate;
            // A blocking provider may outlive cancellation. Recheck the call's
            // lifetime alongside the pinned socket before releasing any proof.
            let live = Arc::downgrade(&active);
            let check = valid.clone();
            let signing = tokio::task::spawn_blocking(move || {
                let current = || {
                    check() && live.upgrade().is_some() && socket(&path).is_ok_and(|x| x == *stamp)
                };
                let sel = credential.selection();
                let request = request_key::Request {
                    controller: &sel.controller,
                    client: &sel.client,
                    interface: &sel.interface,
                    nonce: &challenge.value,
                    expires: &challenge.expires,
                    method: "POST",
                    path: &call.path,
                    headers: &call.headers,
                    body: &call.body,
                };
                #[cfg(test)]
                return authenticate(&credential, &current, request);
                #[cfg(not(test))]
                Local::new(&credential, &current).authenticate(request)
            });
            let proof = timeout(Duration::from_secs(120), signing)
                .await
                .map_err(|_| Error::Unavailable {
                    check: "Request proof provider timed out.",
                })?
                .map_err(|_| Error::Unavailable {
                    check: "Request proof provider stopped before producing a proof.",
                })?;
            self.socket.check(&self.path)?;
            if !valid() {
                return Err(Error::Stale);
            }
            let proof = match proof {
                Err(Unavailable::Expired) => continue,
                result => result.map_err(Error::Proof)?,
            };
            if tx.is_closed() {
                return Err(Error::Unavailable {
                    check: "Connection closed before proof could be sent.",
                });
            }
            let mut request = wire.request(Some(proof))?;
            if let Some(cursor) = last {
                let mut value = HeaderValue::from_str(cursor)
                    .map_err(|_| Error::input("IFC-076 send the cursor exactly as issued."))?;
                value.set_sensitive(true);
                request.headers_mut().insert("last-event-id", value);
            }
            if Utc::now().timestamp_millis() >= deadline {
                continue;
            }
            // IFC-072 waits end on a controller response or when the caller
            // drops this future. The controller also sets the operation limit.
            let (reply, body) = receive(&mut tx, request, last.is_some()).await.ok_or_else(
                || match wire.path.as_str() {
                    "/client/history" | "/client/stream" => Error::Unavailable {
                        check: "IFC-075: no complete feed reply. Resume from committed progress.",
                    },
                    _ => wire.reply_error("IFC-067"),
                },
            )?;
            if reply
                .nonce(&s.controller)
                .ok()
                .is_none_or(|next| next.value == previous)
            {
                return Err(wire.reply_error("IFC-066"));
            }
            // IFC-032 and ACC-037 can end a request before there is an actor.
            // Never fill a missing echo from the caller's own selection.
            match reply.headers.get("conduit-interface") {
                None if matches!(reply.status, 400 | 401 | 503) => {}
                Some(id) if reply.status != 401 && id == &wire.headers["conduit-interface"] => {}
                _ => return Err(wire.reply_error("IFC-062")),
            }
            return Ok((
                Arc::try_unwrap(wire).map_err(|w| w.reply_error("IFC-067"))?,
                reply,
                body,
            ));
        }
        Err(Error::Challenge {
            check: "Nonce expired before proof could be sent.",
        })
    }
}

pub(crate) fn encode(value: &str) -> Result<String, Error> {
    if value.is_empty() || value.len() > 24 * 1024 {
        return Err(Error::input(
            "IFC-065 empty or oversized header. Supply a nonempty value within 24 KiB.",
        ));
    }
    let bytes =
        Zeroizing::new(serde_json_canonicalizer::to_vec(&value).map_err(|_| {
            Error::input("IFC-065 metadata encoding failed. Check the header value.")
        })?);
    Ok(B64.encode(bytes))
}

#[cfg(test)]
#[path = "../tests/fixtures/socket.rs"]
mod tests;

/// Only first contact can send an unproved body. Pin the same endpoint
/// across both steps and verify the installation before releasing anything.
pub(crate) struct Contact {
    path: PathBuf,
    pinned: Socket,
    controller: String,
}
impl Contact {
    pub(crate) fn new(path: &Path, controller: &str) -> Result<Self, Error> {
        if !cfg!(any(target_os = "macos", test)) {
            return Err(Error::Proof(Unavailable::Platform));
        }
        Ok(Self {
            path: path.to_owned(),
            pinned: socket(path)?,
            controller: controller.into(),
        })
    }
    pub(crate) fn current(&self) -> bool {
        socket(&self.path).is_ok_and(|s| s == self.pinned)
    }
    pub(crate) async fn post(
        &self,
        body: Zeroizing<Vec<u8>>,
        reservation_deadline: Option<i64>,
    ) -> Result<(Wire, Response), Error> {
        if body.len() > LIMIT {
            return Err(Error::input(
                "CLT-010 join body exceeds 1 MiB. Check the supplied enrollment data.",
            ));
        }
        let wire = Wire::private("join", body);
        let mut tx = timeout(
            CONNECT_TIMEOUT,
            connect(
                &self.path,
                &self.pinned,
                rustix::process::geteuid().as_raw(),
            ),
        )
        .await
        .map_err(|_| Error::Unavailable {
            check: "Socket connection timed out.",
        })??;
        let first = probe_nonce(&mut tx, &wire, &self.controller).await?;
        let mut request = wire.request(None)?;
        *request.body_mut() = Full::new(wire.body.clone());
        self.pinned.check(&self.path)?;
        if tx.is_closed() {
            return Err(Error::Unavailable {
                check: "Connection closed before join.",
            });
        }
        if Utc::now().timestamp_millis()
            >= reservation_deadline
                .unwrap_or(first.deadline)
                .min(first.deadline)
        {
            return Err(Error::Stale);
        }
        let lost = || {
            if reservation_deadline.is_some() {
                wire.reply_error("CLT-010")
            } else {
                Error::JoinUncertain
            }
        };
        let reply = exchange(&mut tx, request).await.ok_or_else(lost)?;
        if reply
            .nonce(&self.controller)
            .ok()
            .is_none_or(|n| n.value == first.value)
            || reply.headers.contains_key("conduit-interface")
        {
            return Err(lost());
        }
        Ok((wire, reply))
    }
}
