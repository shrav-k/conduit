//! A release remains protected until Hyper has consumed the complete body
//! buffer AND the socket has flushed since then. Either alone can happen
//! while a fragment is still buffered. A page lives for the whole response.
use super::*;
use axum::body::Bytes;
use std::collections::VecDeque;
use tokio::sync::Notify;

const WINDOW: usize = 4;

pub(super) struct Released {
    pub row: usize,
    pub record: Option<usize>,
    pub position: u64,
    pub hash: String,
}

struct Batch {
    items: Vec<Released>,
    body: Option<Weak<()>>,
}

struct Tracked {
    bytes: Bytes,
    _live: Arc<()>,
}
impl AsRef<[u8]> for Tracked {
    fn as_ref(&self) -> &[u8] {
        &self.bytes
    }
}

#[derive(Clone, Default)]
pub(in crate::client_api) struct Fence {
    scope: String,
    pending: Arc<Mutex<VecDeque<Batch>>>,
    space: Arc<Notify>,
    #[cfg(test)]
    work: Arc<std::sync::atomic::AtomicUsize>,
}

impl Fence {
    pub(super) fn new(scope: &str, _store: &Store) -> Self {
        Self {
            scope: scope.into(),
            #[cfg(test)]
            work: _store.feed_rechecks.clone(),
            ..Self::default()
        }
    }

    // One producer per response. Back pressure also bounds the MCP hint queue.
    pub(super) async fn wait(&self) -> Result<()> {
        self.capacity(false).await.map(|_| ())
    }

    // A stream buffer can hold several complete frames. Each one counts
    // against the window until the last byte has flushed.
    pub(super) async fn capacity(&self, stream: bool) -> Result<usize> {
        loop {
            let used = {
                let pending = self.pending.lock().map_err(|_| UNAVAILABLE)?;
                if stream {
                    pending.iter().map(|batch| batch.items.len()).sum()
                } else {
                    pending.len()
                }
            };
            if used < WINDOW {
                return Ok(WINDOW - used);
            }
            self.space.notified().await;
        }
    }

    pub(super) fn include(&self, items: Vec<Released>) -> Result<()> {
        if !items.is_empty() {
            self.pending
                .lock()
                .map_err(|_| UNAVAILABLE)?
                .push_back(Batch { items, body: None });
        }
        Ok(())
    }

    // Attach the marker to the bytes actually handed to Hyper, in order.
    // In particular, rmcp can queue a hint before its HTTP body is polled.
    pub(super) fn track(&self, bytes: Bytes) -> Result<Bytes> {
        let mut pending = self.pending.lock().map_err(|_| UNAVAILABLE)?;
        let batch = pending
            .iter_mut()
            .find(|b| b.body.is_none())
            .ok_or(UNAVAILABLE)?;
        let live = Arc::new(());
        batch.body = Some(Arc::downgrade(&live));
        Ok(Bytes::from_owner(Tracked { bytes, _live: live }))
    }

    pub(in crate::client_api) fn flushed(&self) {
        if let Ok(mut pending) = self.pending.lock() {
            while pending
                .front()
                .is_some_and(|b| b.body.as_ref().is_some_and(|w| w.strong_count() == 0))
            {
                pending.pop_front();
                self.space.notify_one();
            }
        }
    }

    pub(in crate::client_api) fn check(
        &self,
        s: &State,
        ctx: &Context,
        who: &Principal,
        now: Time,
    ) -> Result<()> {
        let id = dispatch::identity(s, who)?;
        let at = timestamp(now);
        let view = View::new(s, ctx, &id, &at, &self.scope, None)?;
        self.check_items(s, &view)
    }

    pub(super) fn check_items(&self, s: &State, view: &View<'_>) -> Result<()> {
        let pending = self.pending.lock().map_err(|_| UNAVAILABLE)?;
        for item in pending.iter().flat_map(|b| &b.items) {
            #[cfg(test)]
            self.work.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let matches = |e: &&conduit_controller::feed::Entry| {
                e.position == item.position && e.scope == self.scope
            };
            // Ordinary appends preserve offsets. Only a trim can move a row.
            let entry = s
                .journal
                .get(item.row)
                .filter(matches)
                .or_else(|| s.journal.iter().find(matches))
                .ok_or(GAP)?;
            let event = view.project(entry, item.record).ok_or(UNAVAILABLE)?;
            if item.hash != digest(canonical(&event)?) {
                return Err(UNAVAILABLE.into());
            }
        }
        Ok(())
    }
}

#[tokio::test]
async fn feed_release_waits_for_the_last_fragment_and_flush() {
    use futures_util::FutureExt;
    let fence = Fence::default();
    for row in 0..4 {
        fence
            .include(vec![Released {
                row,
                position: row as u64 + 1,
                record: None,
                hash: String::new(),
            }])
            .unwrap();
    }
    // A header flush precedes the first body poll. A later DATA flush
    // still leaves part of the same body buffer in the transport.
    fence.flushed();
    assert!(fence.wait().now_or_never().is_none());
    let mut bytes = fence.track(Bytes::from_static(b"abcdef")).unwrap();
    let second = bytes.split_off(3);
    drop(bytes);
    fence.flushed();
    assert!(fence.wait().now_or_never().is_none());
    drop(second);
    assert!(fence.wait().now_or_never().is_none());
    fence.flushed();
    assert!(matches!(fence.wait().now_or_never(), Some(Ok(()))));
    assert_eq!(fence.pending.lock().unwrap().len(), 3);
    assert_eq!(fence.capacity(true).await.unwrap(), 1);
    let grouped = Fence::default();
    grouped
        .include(
            (0..4)
                .map(|row| Released {
                    row,
                    position: row as u64 + 1,
                    record: None,
                    hash: String::new(),
                })
                .collect(),
        )
        .unwrap();
    assert!(grouped.capacity(true).now_or_never().is_none());
}
