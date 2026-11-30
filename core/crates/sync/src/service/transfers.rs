// How much one pull page and one push carry on this link. A call the network cut off halves its size for the calls
// after it, and a pass with no such cut doubles it back toward the server's limits, so a slow link still syncs. A body
// a proxy refused as too large keeps the pushes under half its size for the engine's life (0105).

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use crate::api::error::SyncError;
use crate::api::scopes::ServerLimits;
use crate::api::transport::TransportError;

const LEAST_PAGE_RECORDS: u32 = 16;
const LEAST_PUSH_BYTES: u64 = 64 << 10;
// No cap set: the server's own limits.
const FULL: u64 = u64::MAX;

#[derive(Debug)]
pub(super) struct Transfers {
    page_records: AtomicU64,
    push_bytes: AtomicU64,
    proxy_bytes: AtomicU64,
    // Calls cut off in the pass that runs now.
    cut: AtomicU32,
}

impl Default for Transfers {
    fn default() -> Self {
        Self {
            page_records: AtomicU64::new(FULL),
            push_bytes: AtomicU64::new(FULL),
            proxy_bytes: AtomicU64::new(FULL),
            cut: AtomicU32::new(0),
        }
    }
}

// The network failed during the call, as a timeout or a dropped connection; a refusal or an unreachable server before
// the pass reached its transfers fails elsewhere.
pub(super) fn cut_off(error: &SyncError) -> bool {
    matches!(error, SyncError::Transport(TransportError::Network { .. }))
}

impl Transfers {
    // None while the server's own page size holds.
    pub(super) fn page_limit(&self) -> Option<u32> {
        match self.page_records.load(Ordering::SeqCst) {
            FULL => None,
            records => Some(u32::try_from(records).unwrap_or(u32::MAX)),
        }
    }

    pub(super) fn push_limits(&self, limits: &ServerLimits) -> ServerLimits {
        ServerLimits {
            body_bytes: limits
                .body_bytes
                .min(self.push_bytes.load(Ordering::SeqCst))
                .min(self.proxy_bytes.load(Ordering::SeqCst)),
            ..*limits
        }
    }

    pub(super) fn pull_cut(&self, limits: &ServerLimits) {
        let records = self.page_limit().unwrap_or(limits.page_records);
        let halved = (u64::from(records) / 2).max(u64::from(LEAST_PAGE_RECORDS));
        self.page_records.store(halved, Ordering::SeqCst);
        self.cut.fetch_add(1, Ordering::SeqCst);
    }

    // `sent` is the body the cut-off push carried. One the server took before the cut meets its own changes as
    // conflicts in the smaller pushes, which the pull after them settles.
    pub(super) fn push_cut(&self, sent: u64) {
        let halved = (sent / 2).max(LEAST_PUSH_BYTES);
        self.push_bytes.fetch_min(halved, Ordering::SeqCst);
        self.cut.fetch_add(1, Ordering::SeqCst);
    }

    // A proxy refused a body this large, so none as large goes again.
    pub(super) fn push_refused(&self, sent: u64) {
        self.proxy_bytes.fetch_min((sent / 2).max(1), Ordering::SeqCst);
    }

    pub(super) fn pass_ended(&self, limits: &ServerLimits) {
        if self.cut.swap(0, Ordering::SeqCst) > 0 {
            return;
        }
        let page = self.page_records.load(Ordering::SeqCst);
        if page != FULL {
            let doubled = page.saturating_mul(2);
            let next = if doubled >= u64::from(limits.page_records) {
                FULL
            } else {
                doubled
            };
            self.page_records.store(next, Ordering::SeqCst);
        }
        let push = self.push_bytes.load(Ordering::SeqCst);
        if push != FULL {
            let doubled = push.saturating_mul(2);
            let next = if doubled >= limits.body_bytes { FULL } else { doubled };
            self.push_bytes.store(next, Ordering::SeqCst);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cut_off_call_halves_its_size_and_a_clean_pass_doubles_it_back() {
        let limits = ServerLimits::ADR_0051;
        let transfers = Transfers::default();

        transfers.pull_cut(&limits);
        transfers.push_cut(4 << 20);
        let cut = (transfers.page_limit(), transfers.push_limits(&limits).body_bytes);
        transfers.pass_ended(&limits);
        let after_cut_pass = (transfers.page_limit(), transfers.push_limits(&limits).body_bytes);
        transfers.pass_ended(&limits);
        let after_clean_pass = (transfers.page_limit(), transfers.push_limits(&limits).body_bytes);

        assert_eq!(cut, (Some(250), 2 << 20));
        assert_eq!(after_cut_pass, cut);
        assert_eq!(after_clean_pass, (None, 4 << 20));
    }

    #[test]
    fn a_body_a_proxy_refused_keeps_the_pushes_under_half_its_size() {
        let limits = ServerLimits::ADR_0051;
        let transfers = Transfers::default();

        transfers.push_refused(1 << 20);
        transfers.pass_ended(&limits);
        transfers.pass_ended(&limits);

        assert_eq!(transfers.push_limits(&limits).body_bytes, 512 << 10);
    }

    #[test]
    fn halving_stops_at_a_floor() {
        let limits = ServerLimits::ADR_0051;
        let transfers = Transfers::default();

        for _ in 0..40 {
            transfers.pull_cut(&limits);
            transfers.push_cut(transfers.push_limits(&limits).body_bytes);
        }

        assert_eq!(transfers.page_limit(), Some(LEAST_PAGE_RECORDS));
        assert_eq!(transfers.push_limits(&limits).body_bytes, LEAST_PUSH_BYTES);
    }
}
