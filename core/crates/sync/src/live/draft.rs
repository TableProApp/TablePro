// What a device needs to go on with a session after a restart, as one row of the draft file.

use std::fmt;

use serde::{Deserialize, Serialize};
use tablepro_keys::b64;
use tablepro_keys::encoding::{AccountId, LiveLogId, LiveSessionId, Version};
use tablepro_keys::envelope::Sealed;
use tablepro_keys::live::{Adoption, BatchHead, Sender};
use uuid::Uuid;

use crate::api::error::SyncError;
use crate::api::ids::EpochId;

// Raised with every change to `Wire`, which then stays beside the new one: `read` still has to open the older rows. A
// build keeps a row of a later one as it is.
pub(super) const FORMAT: u32 = 1;

// All of it is written at once: each part is useless at another place in the log than the others.
#[derive(Clone, PartialEq, Eq)]
pub struct Draft {
    // A log ends with its epoch, whatever else the server says.
    pub epoch: EpochId,
    pub log: LiveLogId,
    pub format: u32,
    pub session: LiveSessionId,
    // `live_text::State::write`.
    pub state: Vec<u8>,
    // `LiveChain::to_bytes`.
    pub chain: Vec<u8>,
    // The hashes of the last saved texts, the newest last, for the next snapshot.
    pub saving: Vec<[u8; 32]>,
    // The hash of a saved text the log doesn't have yet.
    pub save: Option<[u8; 32]>,
    // Goes out again byte for byte: it can't be sealed a second time.
    pub sending: Option<SentBatch>,
    // Whether the text has typing in it that has no number yet.
    pub unsent: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SentBatch {
    pub count: u64,
    pub after: u64,
    pub mark: bool,
    // The saved version's change tag, and the last batch that adopted it.
    pub adopts: Option<(String, u64)>,
    pub sealed: Sealed,
}

impl SentBatch {
    pub fn head(&self, account: AccountId, session: LiveSessionId) -> BatchHead {
        BatchHead {
            from: Sender { account, session },
            count: self.count,
            after: self.after,
            mark: self.mark,
            adopts: self
                .adopts
                .as_ref()
                .map(|(change_tag, before)| Adoption::new(change_tag, *before)),
        }
    }
}

// The state has the query's text in it.
impl fmt::Debug for Draft {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Draft")
            .field("log", &self.log)
            .field("session", &self.session)
            .field("state_len", &self.state.len())
            .field("sending", &self.sending.as_ref().map(|batch| batch.count))
            .field("unsent", &self.unsent)
            .finish_non_exhaustive()
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Wire {
    epoch: Uuid,
    log: Uuid,
    format: u32,
    session: Uuid,
    state: String,
    chain: String,
    saving: Vec<String>,
    save: Option<String>,
    sending: Option<WireBatch>,
    unsent: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WireBatch {
    count: u64,
    after: u64,
    mark: bool,
    adopts: Option<(String, u64)>,
    kv: u32,
    nonce: String,
    ct: String,
}

impl Draft {
    // What the editor had, typing that never went out included. None when it doesn't read.
    pub(super) fn text(&self) -> Option<String> {
        let state = live_text::State::read(&self.state).ok()?;
        // Nothing is hashed for it.
        Some(live_text::Session::restore(state, |_| [0; 32]).ok()?.text())
    }

    pub(super) fn write(&self) -> Result<Vec<u8>, SyncError> {
        let wire = Wire {
            epoch: self.epoch.0,
            log: self.log.0,
            format: self.format,
            session: self.session.0,
            state: b64::encode(&self.state),
            chain: b64::encode(&self.chain),
            saving: self.saving.iter().map(|hash| b64::encode(hash)).collect(),
            save: self.save.as_ref().map(|hash| b64::encode(hash)),
            sending: self.sending.as_ref().map(|batch| WireBatch {
                count: batch.count,
                after: batch.after,
                mark: batch.mark,
                adopts: batch.adopts.clone(),
                kv: batch.sealed.kv.get(),
                nonce: b64::encode(&batch.sealed.nonce),
                ct: b64::encode(&batch.sealed.ct),
            }),
            unsent: self.unsent,
        };
        serde_json::to_vec(&wire).map_err(|_| malformed())
    }

    // `format` is the row's own, not this build's.
    pub(super) fn read(format: u32, bytes: &[u8]) -> Result<Self, SyncError> {
        match format {
            1 => Self::from_wire(serde_json::from_slice(bytes).map_err(|_| malformed())?),
            _ => Err(malformed()),
        }
    }

    fn from_wire(wire: Wire) -> Result<Self, SyncError> {
        let sending = match wire.sending {
            Some(batch) => Some(SentBatch {
                count: batch.count,
                after: batch.after,
                mark: batch.mark,
                adopts: batch.adopts,
                sealed: Sealed {
                    kv: Version::new(batch.kv)?,
                    nonce: b64::decode_exact(&batch.nonce)?,
                    ct: b64::decode(&batch.ct)?,
                },
            }),
            None => None,
        };
        Ok(Self {
            epoch: EpochId(wire.epoch),
            log: LiveLogId(wire.log),
            format: wire.format,
            session: LiveSessionId(wire.session),
            state: b64::decode(&wire.state)?,
            chain: b64::decode(&wire.chain)?,
            saving: wire
                .saving
                .iter()
                .map(|hash| b64::decode_exact(hash))
                .collect::<Result<_, _>>()?,
            save: wire.save.as_deref().map(b64::decode_exact).transpose()?,
            sending,
            unsent: wire.unsent,
        })
    }
}

fn malformed() -> SyncError {
    SyncError::Malformed { what: "live draft" }
}
