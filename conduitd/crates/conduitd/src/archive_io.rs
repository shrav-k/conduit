//! The writer is held only to decide and settle an install. A release has
//! its own FIFO so the next decision sees the preceding durable result.
use super::*;
use conduit_controller::source::{Delivery, Exchange, Route};
use http_body_util::{BodyExt, Empty};
use hyper::{Request, body::Bytes};
use url::Url;

type Release = (String, String);
#[derive(Default)]
pub(super) struct Installs {
    // The map protects only queue membership. Each release has its own
    // chain of turns, and a waiter sleeps on its predecessor alone.
    tails: Mutex<BTreeMap<Release, Arc<Settlement>>>,
    #[cfg(feature = "store-checks")]
    install_waits: std::sync::atomic::AtomicUsize,
    #[cfg(feature = "store-checks")]
    purge_waits: std::sync::atomic::AtomicUsize,
    #[cfg(feature = "store-checks")]
    reads: std::sync::atomic::AtomicUsize,
    #[cfg(test)]
    pub(super) roots: Mutex<Option<rustls::RootCertStore>>,
}
#[derive(Default)]
struct Settlement {
    done: Mutex<bool>,
    changed: Condvar,
}

impl Settlement {
    fn wait(&self) {
        drop(
            self.changed
                .wait_while(self.done.lock().unwrap(), |done| !*done)
                .unwrap(),
        );
    }
}

pub(super) struct Turn<'a> {
    installs: &'a Installs,
    release: Release,
    settlement: Arc<Settlement>,
}

impl Installs {
    fn pending(&self) -> Vec<Arc<Settlement>> {
        self.tails.lock().unwrap().values().cloned().collect()
    }

    pub(super) fn wait_for_pending(&self) {
        // Each tail follows all earlier turns for its release. Take one
        // snapshot so later arrivals cannot extend a purge indefinitely.
        for pending in self.pending() {
            #[cfg(feature = "store-checks")]
            self.purge_waits
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            pending.wait();
        }
    }

    pub(super) fn enter(&self, args: &Value) -> Turn<'_> {
        let version = args["version"]
            .as_str()
            .unwrap_or_default()
            .split('+')
            .next()
            .unwrap();
        let release = (
            args["address"].as_str().unwrap_or_default().to_owned(),
            version.to_owned(),
        );
        let settlement = Arc::new(Settlement::default());
        let previous = self
            .tails
            .lock()
            .unwrap()
            .insert(release.clone(), settlement.clone());
        if let Some(previous) = previous {
            #[cfg(feature = "store-checks")]
            self.install_waits
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            previous.wait();
        }
        Turn {
            installs: self,
            release,
            settlement,
        }
    }
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        let mut tails = self.installs.tails.lock().unwrap();
        let tail = tails.get(&self.release);
        let missing = tail.is_none();
        if tail.is_some_and(|tail| Arc::ptr_eq(tail, &self.settlement)) {
            tails.remove(&self.release);
        }
        drop(tails);
        *self.settlement.done.lock().unwrap() = true;
        // Both the next equivalent install and a purge can be waiting.
        self.settlement.changed.notify_all();
        debug_assert!(
            !missing || std::thread::panicking(),
            "missing install queue"
        );
    }
}

#[test]
fn package_source_purge_tracks_the_last_equivalent_turn() {
    let installs = Installs::default();
    let first = installs.enter(&json!({"address":"example.org/p","version":"1.0.0"}));
    std::thread::scope(|threads| {
        let next = threads
            .spawn(|| installs.enter(&json!({"address":"example.org/p","version":"1.0.0+build"})));
        crate::wait_support::until(
            "successor queued for the same release",
            crate::wait_support::HANG,
            Duration::from_millis(10),
            || {
                next.is_finished()
                    || installs
                        .pending()
                        .first()
                        .is_some_and(|tail| !Arc::ptr_eq(tail, &first.settlement))
            },
        );
        let early = next.is_finished();
        drop(first);
        let second = next.join().unwrap();
        assert!(!early, "equivalent releases must serialize");
        assert!(
            installs
                .pending()
                .first()
                .is_some_and(|tail| Arc::ptr_eq(tail, &second.settlement))
        );
    });
    assert!(installs.pending().is_empty());
}

#[test]
fn package_source_missing_tail_still_releases_waiters() {
    let installs = Installs::default();
    let turn = installs.enter(&json!({"address":"example.org/p","version":"1.0.0"}));
    let settlement = turn.settlement.clone();
    installs.tails.lock().unwrap().clear();
    let result = std::panic::catch_unwind(|| drop(turn));
    assert!(*settlement.done.lock().unwrap());
    assert_eq!(result.is_err(), cfg!(debug_assertions));
}

impl Shell {
    #[cfg(feature = "store-checks")]
    pub fn install_waits(&self) -> usize {
        self.installs
            .install_waits
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    #[cfg(feature = "store-checks")]
    pub fn purge_waits(&self) -> usize {
        self.installs
            .purge_waits
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    #[cfg(feature = "store-checks")]
    pub fn direct_archive_reads(&self) -> usize {
        self.installs
            .reads
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    pub(super) fn install(&self, input: Value, executor: &dyn Executor) -> Result<Committed> {
        let args = &input["request"]["arguments"];
        let _turn = self.installs.enter(args);
        let mut decision = Exchange::Decide(None);
        let first = self.commit_source(input.clone(), true, &mut decision)?;
        let Exchange::Decide(Some(plan)) = decision else {
            return Ok(first);
        };
        if first.fault_endings.is_some() {
            return Ok(first);
        }
        let mut reply = self.fetch_archive(plan, args, executor)?;
        self.commit_source(input, true, &mut reply)
    }

    pub(super) fn fetch_archive(
        &self,
        plan: Box<Plan>,
        args: &Value,
        executor: &dyn Executor,
    ) -> Result<Exchange> {
        let directory = Url::from_directory_path(
            self.directory.join("archive-catalog").join(
                args["digest"]
                    .as_str()
                    .unwrap()
                    .trim_start_matches("sha256:"),
            ),
        )
        .map_err(|_| "invalid archive directory")?
        .to_string();
        let delivery = if !plan.current_at(
            self.state()?.as_ref(),
            &self.context,
            &Utc::now().to_rfc3339(),
        ) {
            Delivery::NotSent
        } else {
            match plan.route() {
                Route::Provider {
                    launch: Some(_), ..
                } => executor.fetch_package(&plan),
                Route::Provider { launch: None, .. } => Delivery::NotSent,
                Route::Direct(url) => self
                    .installs
                    .direct(url, self.config.call_timeout)
                    .map_or(Delivery::NotSent, Delivery::Bytes),
            }
        };
        Ok(Exchange::Resume(plan, delivery, Some(directory)))
    }
}

impl Installs {
    fn direct(&self, url: &Url, timeout: Duration) -> Option<Vec<u8>> {
        #[cfg(feature = "store-checks")]
        self.reads
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if url.scheme() == "file" {
            use std::io::Read;
            use std::os::unix::fs::OpenOptionsExt;
            let mut file = std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(url.to_file_path().ok()?)
                .ok()?;
            if !file.metadata().ok()?.is_file() {
                return None;
            }
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes).ok()?;
            return Some(bytes);
        }
        let roots =
            rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        #[cfg(test)]
        let roots = self.roots.lock().unwrap().clone().unwrap_or(roots);
        std::thread::scope(|threads| {
            threads
                .spawn(move || {
                    let runtime = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                        .ok()?;
                    let result = runtime.block_on(async {
                        tokio::time::timeout(timeout, https(url, roots))
                            .await
                            .ok()
                            .flatten()
                    });
                    runtime.shutdown_background();
                    result
                })
                .join()
                .ok()
                .flatten()
        })
    }
}

// One fresh connection, no proxy, redirects, cookies, decoding or client identity.
async fn https(url: &Url, roots: rustls::RootCertStore) -> Option<Vec<u8>> {
    use url::Position::*;
    let server = rustls::pki_types::ServerName::try_from(
        url.host()?.to_string().trim_matches(['[', ']']).to_owned(),
    )
    .ok()?;
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .ok()?
    .with_root_certificates(roots)
    .with_no_client_auth();
    let tcp = tokio::net::TcpStream::connect((
        url.host_str()?.trim_matches(['[', ']']),
        url.port_or_known_default()?,
    ))
    .await
    .ok()?;
    let stream = tokio_rustls::TlsConnector::from(Arc::new(config))
        .connect(server, tcp)
        .await
        .ok()?;
    let (mut sender, connection) =
        hyper::client::conn::http1::handshake(hyper_util::rt::TokioIo::new(stream))
            .await
            .ok()?;
    tokio::spawn(connection);
    let request = Request::get(&url[BeforePath..AfterQuery])
        .header("host", &url[BeforeHost..AfterPort])
        .body(Empty::<Bytes>::new())
        .ok()?;
    let response = sender.send_request(request).await.ok()?;
    if !response.status().is_success() || response.status() == 206 {
        return None;
    }
    Some(
        response
            .into_body()
            .collect()
            .await
            .ok()?
            .to_bytes()
            .to_vec(),
    )
}
