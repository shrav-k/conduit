//! Smart HTTP over the authenticated proxy connection. Match the unnormalized target.
use super::{Audit, Error, RouteBinding, receiver, registry::Route};
use axum::body::{Body, Bytes};
use futures_util::{FutureExt, StreamExt, stream};
use hyper::{Request, Response, body::Body as _, client::conn::http1, header::*};
use hyper_util::rt::TokioIo;
use rustls::{
    ClientConfig, RootCertStore,
    pki_types::{CertificateDer, pem::PemObject},
};
use std::{
    io,
    net::{IpAddr, SocketAddr},
    pin::Pin,
    sync::{Arc, OnceLock},
    task::{Context, Poll},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    net::TcpStream,
    sync::{mpsc, oneshot},
    time::timeout,
};
use tokio_util::sync::CancellationToken;

pub(super) const GET: &str = "/info/refs?service=git-upload-pack";
pub(super) const POST: &str = "/git-upload-pack";
const PUSH_GET: &str = "/info/refs?service=git-receive-pack";
const PUSH_POST: &str = "/git-receive-pack";

fn one(headers: &HeaderMap, key: HeaderName, value: &str) -> bool {
    let mut fields = headers.get_all(key).iter();
    fields.next().is_some_and(|v| v == value) && fields.next().is_none()
}

pub(super) fn classify<T>(
    request: &Request<T>,
    route: &RouteBinding,
) -> (&'static str, Result<(), Error>) {
    let uri = request.uri();
    let path = uri.path_and_query().map_or("", |s| s.as_str());
    let h = request.headers();
    let suffix = path.strip_prefix(route.repository.path());
    let op = match suffix {
        Some(GET | POST) => "fetch",
        Some(PUSH_GET | PUSH_POST) => "push",
        _ if path.ends_with(GET) || path.ends_with(POST) => "fetch",
        _ if path.ends_with(PUSH_GET) || path.ends_with(PUSH_POST) => "push",
        _ => "unknown",
    };
    if path.is_empty()
        || path.contains('%')
        || path.contains("//")
        || uri.path().split('/').any(|s| matches!(s, "." | ".."))
        || uri
            .query()
            .is_some_and(|q| q.contains('&') || q.contains('?'))
    {
        return (op, Err(Error::Unreadable));
    }
    if !one(h, HOST, "git.conduit.internal")
        || uri.authority().is_some_and(|a| a != "git.conduit.internal")
        || uri.scheme_str().is_some_and(|s| s != "http")
    {
        return (op, Err(Error::Denied));
    }
    let valid = match suffix {
        Some(GET | PUSH_GET) => request.method() == "GET",
        Some(POST) => {
            request.method() == "POST"
                && one(h, CONTENT_TYPE, "application/x-git-upload-pack-request")
        }
        Some(PUSH_POST) => request.method() == "POST",
        _ => return (op, Err(Error::Denied)),
    };
    if !valid || uri.authority().is_some() || h.contains_key(UPGRADE) {
        return (op, Err(Error::Invalid));
    }
    if h.contains_key(CONTENT_ENCODING)
        && !(suffix == Some(POST) && one(h, CONTENT_ENCODING, "gzip"))
    {
        return (op, Err(Error::Encoding));
    }
    (op, Ok(()))
}

pub(super) const LIMIT: usize = 16 * 1024 * 1024;
const ADVERTISEMENT: &str = "application/x-git-upload-pack-advertisement";
const RESULT: &str = "application/x-git-upload-pack-result";

fn failure(error: Error, name: &str) -> Response<Body> {
    let (reason, rule, cause) = error.diagnostic();
    let status = match error {
        Error::Transport | Error::Reply => 502,
        _ if reason == "refused" => 403,
        _ if reason == "invalid" => 400,
        _ => 503,
    };
    let subject = if status == 403 {
        format!(" Conduit {name}.")
    } else {
        String::new()
    };
    Response::builder()
        .status(status)
        .header(CONTENT_TYPE, "text/plain")
        .body(Body::from(format!("{reason} ({rule}). {cause}{subject}\n")))
        .unwrap()
}

// Check the entire answer before dialing. Reject special use, local, mapped and
// translation ranges even when mixed into an otherwise public DNS answer.
pub(super) fn public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => !matches!(
            ip.octets(),
            [0 | 10 | 127 | 224..=255, ..]
                | [100, 64..=127, ..]
                | [169, 254, ..]
                | [172, 16..=31, ..]
                | [192, 0, 0 | 2, _]
                | [192, 88, 99, _]
                | [192, 168, ..]
                | [198, 18 | 19, ..]
                | [198, 51, 100, _]
                | [203, 0, 113, _]
        ),
        IpAddr::V6(ip) => {
            matches!(ip.segments()[0], 0x2000..=0x3fff)
                && !matches!(
                    ip.segments(),
                    [0x2001, 0..=0x1ff | 0xdb8, ..] | [0x2002, ..] | [0x3fff, 0..=0xfff, ..]
                )
        }
    }
}

pub(super) fn trust() -> Result<Arc<ClientConfig>, Error> {
    static CONFIG: std::sync::OnceLock<Arc<ClientConfig>> = std::sync::OnceLock::new();
    if let Some(config) = CONFIG.get() {
        return Ok(config.clone());
    }
    let file = if cfg!(target_os = "macos") {
        "/etc/ssl/cert.pem"
    } else {
        "/etc/ssl/certs/ca-certificates.crt"
    };
    let mut roots = RootCertStore::empty();
    for cert in CertificateDer::pem_file_iter(file).map_err(|_| Error::Transport)? {
        roots
            .add(cert.map_err(|_| Error::Transport)?)
            .map_err(|_| Error::Transport)?;
    }
    if roots.is_empty() {
        return Err(Error::Transport);
    }
    let config =
        ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .map_err(|_| Error::Transport)?
            .with_root_certificates(roots)
            .with_no_client_auth();
    Ok(CONFIG.get_or_init(|| Arc::new(config)).clone())
}

#[cfg(not(test))]
async fn connect(host: &str) -> Result<tokio_rustls::client::TlsStream<TcpStream>, Error> {
    let addresses: Vec<_> = tokio::net::lookup_host((host, 443))
        .await
        .map_err(|_| Error::Transport)?
        .collect();
    if addresses.iter().any(|a| !public(a.ip())) {
        return Err(Error::Transport);
    }
    verify(host, dial(&addresses).await?).await
}

pub(super) async fn dial(addresses: &[SocketAddr]) -> Result<TcpStream, Error> {
    // A stalled address must leave time for another family. No HTTP request
    // or credential exists on any connection tried here.
    for address in addresses {
        if let Ok(Ok(socket)) = timeout(Duration::from_secs(5), TcpStream::connect(address)).await {
            return Ok(socket);
        }
    }
    Err(Error::Transport)
}

pub(super) async fn verify(
    host: &str,
    socket: TcpStream,
) -> Result<tokio_rustls::client::TlsStream<TcpStream>, Error> {
    let name =
        rustls::pki_types::ServerName::try_from(host.to_owned()).map_err(|_| Error::Transport)?;
    tokio_rustls::TlsConnector::from(trust()?)
        .connect(name, socket)
        .await
        .map_err(|_| Error::Transport)
}

// Observe acceptance by the actual stream, not enqueueing on Hyper's channel.
struct Observed<'a, T, F> {
    stream: &'a mut T,
    valid: &'a OnceLock<F>,
    first: &'a OnceLock<Result<(), Error>>,
}
impl<T: AsyncRead + Unpin, F> AsyncRead for Observed<'_, T, F> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut *self.stream).poll_read(cx, buf)
    }
}
impl<T: AsyncWrite + Unpin, F: Fn() -> bool> AsyncWrite for Observed<'_, T, F> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        if !buf.is_empty() {
            let allowed = match self.first.get() {
                Some(result) => result.is_ok(),
                None => self.valid.get().is_some_and(|sample| sample()),
            };
            if !allowed {
                let _ = self.first.set(Err(Error::Expired));
                return Poll::Ready(Err(io::ErrorKind::PermissionDenied.into()));
            }
        }
        let result = Pin::new(&mut *self.stream).poll_write(cx, buf);
        if matches!(result, Poll::Ready(Ok(n)) if n > 0) {
            let _ = self.first.set(Ok(()));
        }
        result
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut *self.stream).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut *self.stream).poll_shutdown(cx)
    }
}

// The producer stays inside the route's cancellation and deadline checks.
// The first nonempty frame releases the headers. Only a durable success
// releases clean EOF. Any earlier drop interrupts the HTTP body.
pub(super) struct Reply {
    pub sent: bool,
    head: Option<oneshot::Sender<Response<Body>>>,
    chunks: Option<mpsc::Sender<Option<Bytes>>>,
}

impl Reply {
    pub fn new(head: oneshot::Sender<Response<Body>>) -> Self {
        Self {
            sent: false,
            head: Some(head),
            chunks: None,
        }
    }

    pub fn finish(self, result: Result<(), Error>, name: &str) {
        match result {
            Err(e) => {
                if let Some(head) = self.head {
                    let _ = head.send(failure(e, name));
                }
            }
            Ok(()) => {
                // forward released its last permit only after the consumer
                // took the final frame, so this send has capacity.
                if let Some(chunks) = self.chunks {
                    let _ = chunks.try_send(None);
                }
            }
        }
    }

    fn start(
        &mut self,
        media: &'static str,
        rx: mpsc::Receiver<Option<Bytes>>,
        cut: CancellationToken,
        unknown: CancellationToken,
    ) -> Result<(), Error> {
        let frames = stream::try_unfold(rx, move |mut rx| {
            let cut = cut.clone();
            let unknown = unknown.clone();
            async move {
                match rx.recv().await {
                    Some(None) => Ok(None),
                    Some(Some(bytes)) if !cut.is_cancelled() && !unknown.is_cancelled() => {
                        Ok(Some((bytes, rx)))
                    }
                    _ => Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "The git reply was interrupted before completion (PROTO-002).",
                    )),
                }
            }
        });
        let response = Response::builder()
            .header(CONTENT_TYPE, media)
            .body(Body::from_stream(frames))
            .unwrap();
        self.head
            .take()
            .ok_or(Error::Transport)?
            .send(response)
            .map_err(|_| Error::Transport)
    }

    async fn forward(
        &mut self,
        upstream: hyper::body::Incoming,
        media: &'static str,
        route: &Route,
        owner: &crate::runner::Inner,
        audit: &Audit<'_>,
        op: &str,
    ) -> Result<(), Error> {
        let limits = route.limits;
        let mut remaining = limits.max_bytes;
        if upstream.size_hint().lower() > remaining as u64 {
            return Err(Error::Transport);
        }
        let mut data = Body::new(upstream).into_data_stream();
        let (chunks, rx) = mpsc::channel(1);
        self.chunks = Some(chunks.clone());
        let mut first = Some(rx);
        loop {
            // Wait for capacity outside all locks. Backpressure reaches the
            // upstream connection after a single outstanding frame.
            let slot = timeout(limits.idle, chunks.reserve())
                .await
                .map_err(|_| Error::Transport)?
                .map_err(|_| Error::Transport)?;
            let next = tokio::select! {
                _ = chunks.closed() => return Err(Error::Transport),
                frame = timeout(limits.idle, data.next()) => frame.map_err(|_| Error::Transport)?,
            };
            let Some(frame) = next else {
                return if first.is_some() {
                    Err(Error::Reply)
                } else {
                    Ok(())
                };
            };
            let bytes = frame.map_err(|_| Error::Transport)?;
            if bytes.is_empty() {
                continue;
            }
            remaining = remaining.checked_sub(bytes.len()).ok_or(Error::Transport)?;
            route.checked(owner, op, Ok(()), |_, _| {
                if let Some(rx) = first.take() {
                    self.start(
                        media,
                        rx,
                        route.cut.clone(),
                        audit.shell.outcome_unknown.clone(),
                    )?;
                }
                slot.send(Some(bytes));
                Ok(())
            })?;
        }
    }
}

pub(super) async fn exchange(
    route: &Route,
    owner: &crate::runner::Inner,
    audit: &Audit<'_>,
    op: &str,
    request: Request<Bytes>,
    downstream: &mut Reply,
) -> Result<(), Error> {
    let b = &route.binding;
    let host = b.repository.domain().ok_or(Error::Denied)?;
    let post = request.method() == "POST";
    let media = if post { RESULT } else { ADVERTISEMENT };
    let suffix = if post { POST } else { GET };
    let mut builder = Request::builder()
        .method(request.method())
        .uri(format!("{}{suffix}", b.repository.path()))
        .header(HOST, host)
        .header(ACCEPT, media)
        .header(CONNECTION, "close");
    if post {
        builder = builder.header(CONTENT_TYPE, "application/x-git-upload-pack-request");
        // Classification permits only Git's single gzip field. The request
        // limit counts the encoded bytes, which pass through unchanged.
        if one(request.headers(), CONTENT_ENCODING, "gzip") {
            builder = builder.header(CONTENT_ENCODING, "gzip");
        }
    }
    if one(
        request.headers(),
        HeaderName::from_static("git-protocol"),
        "version=2",
    ) {
        builder = builder.header("git-protocol", "version=2")
    }
    let mut upstream = builder
        .body(Body::from(request.into_body()))
        .map_err(|_| Error::Invalid)?;
    #[cfg(test)]
    let connect = route.peer.connect(host);
    #[cfg(not(test))]
    let connect = connect(host);
    let mut stream = timeout(route.limits.idle, connect)
        .await
        .map_err(|_| Error::Transport)??;
    let first = OnceLock::new();
    let valid = OnceLock::new();
    let io = TokioIo::new(Observed {
        stream: &mut stream,
        valid: &valid,
        first: &first,
    });
    let (mut sender, mut conn) = http1::handshake(io).await.map_err(|_| Error::Transport)?;
    tokio::select! {
        _=&mut conn=>return Err(Error::Transport),
        ready=sender.ready()=>ready.map_err(|_|Error::Transport)?,
    }
    // No credential on the transport before peer verification and durable
    // permission. A dispatch record alone never authorizes a write.
    audit.keep(super::Event::Dispatch)?;
    #[cfg(test)]
    route.peer.pause("dispatch");
    // Move the connection into the locked operation. An unsuccessful first
    // poll drops Hyper's prepared bytes before the role can renew or clean up.
    let (response, mut conn) = route.checked(owner, op, Ok(()), |receiver, role| {
        valid.set(role.validity()).map_err(|_| Error::Transport)?;
        if let Some(receiver) = receiver {
            receiver::apply(receiver, b, upstream.headers_mut()).map_err(|_| Error::Apply)?;
        }
        #[cfg(test)]
        route.peer.pause("application");
        let response = sender.send_request(upstream);
        // A fresh connection must accept its first bytes in this poll. On
        // backpressure discard it unsent, never retry a prepared request.
        let done = (&mut conn).now_or_never();
        first.get().ok_or(Error::Transport)?.clone()?;
        downstream.sent = true;
        if done.is_some_and(|r| r.is_err()) {
            return Err(Error::Transport);
        }
        #[cfg(test)]
        route.peer.pause("write");
        Ok((response, conn))
    })?;
    let read = async {
        let reply = timeout(route.limits.idle, response)
            .await
            .map_err(|_| Error::Transport)?
            .map_err(|_| Error::Transport)?;
        if reply.status() != 200
            || !one(reply.headers(), CONTENT_TYPE, media)
            || reply.headers().contains_key(CONTENT_ENCODING)
        {
            return Err(Error::Reply);
        }
        downstream
            .forward(reply.into_body(), media, route, owner, audit, op)
            .await
    };
    tokio::pin!(read);
    tokio::select! {
        r=&mut read=>r,
        _=&mut conn=>read.await,
    }
}
