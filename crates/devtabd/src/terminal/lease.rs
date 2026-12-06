//! The lease of a connection's attachments (`terminal.lease`): where the extension cannot tell a closed page by its
//! stream — the stream is open, the page behind it is gone — its background part names, once a minute, the
//! attachments of this connection that open pages still hold. A view is alive while its stream is open; the lease
//! only takes away what the background part no longer holds: an attachment older than [`LEASE_INTERVAL_MS`] that a
//! lease leaves out, and every attachment of a connection that leased once and then sent none for
//! [`LEASE_GRACE_MS`]. A connection that never leases (an extension without it) keeps the rule of the stream alone.
//! Its times are the awake clock's (`Clock::awake_ms`), which stands still while the machine sleeps, so that a lease
//! has time to come after a wake.
//!
//! The book here is a connection's (`api::conn::Conn::leases`); taking an attachment away is the caller's: the
//! attachment's call is cancelled (its stream ends with `cancelled`) and the registry detaches it.

pub use super::lost::{LEASE_GRACE_MS, LEASE_INTERVAL_MS};

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

/// The attachments of one connection, and when it last leased.
#[derive(Default)]
pub struct Leases {
    /// When the last lease came (the awake clock); `None` until the first.
    leased_awake_ms: Option<u64>,
    held: HashMap<String, Held>,
}

struct Held {
    since_awake_ms: u64,
    /// The flag of the attachment's call (`terminal.attach`).
    cancel: Arc<AtomicBool>,
}

/// An attachment to take away: its id and the flag of its call.
pub type Dropped = (String, Arc<AtomicBool>);

impl Leases {
    /// An attachment of this connection's, from `now_awake_ms`.
    pub fn hold(&mut self, attachment: String, now_awake_ms: u64, cancel: Arc<AtomicBool>) {
        self.held.insert(
            attachment,
            Held {
                since_awake_ms: now_awake_ms,
                cancel,
            },
        );
    }

    /// Its stream ended.
    pub fn release(&mut self, attachment: &str) {
        self.held.remove(attachment);
    }

    /// A lease came with `listed`: the attachments it leaves out that are older than `LEASE_INTERVAL_MS` leave the
    /// book and are returned, by id. Ids not in the book (unknown, another connection's) are passed over.
    pub fn lease(&mut self, listed: &[String], now_awake_ms: u64) -> Vec<Dropped> {
        self.leased_awake_ms = Some(now_awake_ms);
        let gone: Vec<String> = self
            .held
            .iter()
            .filter(|(id, h)| {
                !listed.contains(id)
                    && now_awake_ms.saturating_sub(h.since_awake_ms) > LEASE_INTERVAL_MS
            })
            .map(|(id, _)| id.clone())
            .collect();
        self.take(gone)
    }

    /// The minute's look: once a lease came and none since for `LEASE_GRACE_MS`, every attachment leaves the book
    /// and is returned.
    pub fn lapsed(&mut self, now_awake_ms: u64) -> Vec<Dropped> {
        let lapsed = self
            .leased_awake_ms
            .is_some_and(|at| now_awake_ms.saturating_sub(at) >= LEASE_GRACE_MS);
        if !lapsed {
            return Vec::new();
        }
        let all: Vec<String> = self.held.keys().cloned().collect();
        self.take(all)
    }

    fn take(&mut self, mut ids: Vec<String>) -> Vec<Dropped> {
        ids.sort();
        ids.into_iter()
            .filter_map(|id| self.held.remove(&id).map(|h| (id, h.cancel)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flag() -> Arc<AtomicBool> {
        Arc::new(AtomicBool::new(false))
    }

    fn ids(dropped: &[Dropped]) -> Vec<&str> {
        dropped.iter().map(|(id, _)| id.as_str()).collect()
    }

    #[test]
    fn a_lease_drops_the_old_attachments_it_leaves_out_and_passes_over_unknown_ids() {
        let mut leases = Leases::default();
        leases.hold("a_first".into(), 0, flag());
        leases.hold("a_second".into(), 0, flag());
        leases.hold("a_young".into(), 110_000, flag());
        let dropped = leases.lease(&["a_first".into(), "a_other".into()], 120_000);
        // The young one (10 s) stays though the lease leaves it out.
        assert_eq!(ids(&dropped), ["a_second"]);
        assert!(leases.lease(&["a_first".into()], 120_000).is_empty());
    }

    #[test]
    fn a_connection_that_never_leased_keeps_its_attachments() {
        let mut leases = Leases::default();
        leases.hold("a_first".into(), 0, flag());
        assert!(leases.lapsed(10 * LEASE_GRACE_MS).is_empty());
    }

    #[test]
    fn three_minutes_without_a_lease_drop_every_attachment() {
        let mut leases = Leases::default();
        leases.hold("a_first".into(), 0, flag());
        assert!(leases.lease(&["a_first".into()], 1_000).is_empty());
        leases.hold("a_second".into(), 2_000, flag());
        assert!(leases.lapsed(1_000 + LEASE_GRACE_MS - 1).is_empty());
        assert_eq!(
            ids(&leases.lapsed(1_000 + LEASE_GRACE_MS)),
            ["a_first", "a_second"]
        );
    }

    #[test]
    fn a_released_attachment_is_not_dropped() {
        let mut leases = Leases::default();
        leases.hold("a_first".into(), 0, flag());
        leases.release("a_first");
        assert!(leases.lease(&[], 10 * LEASE_INTERVAL_MS).is_empty());
    }
}
