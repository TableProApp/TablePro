// Runs the live sessions of one sign-in (0164): one task for each query someone edits together, over the calls, the
// drafts and the event stream. Nothing here runs before the first `open`.

mod join;
mod people;
mod query;
mod run;
mod state;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};

use live_text::{Change, UndoStep, with_plain_line_ends};
use tablepro_keys::encoding::{AccountId, Origin};
use tokio::time::Instant;
use uuid::Uuid;

use self::query::Inner;
pub use self::query::{LiveListener, LiveQuery};
use self::run::Run;
use self::state::State;
pub use self::state::{LivePerson, LivePhase, LiveState, LiveTaken};
use super::calls::LiveTransport;
use super::feed::LiveFeed;
use super::session::{LiveError, LiveSession, Millis};
use super::store::{HeldDraft, LiveDrafts, QueryPlace, Stored};
use crate::api::error::{StateError, SyncError};
use crate::api::key_flows::KeyFlows;
use crate::engine::{Clock, Journal};

const CLOSED: &str = "sync.live.closed";

pub struct LiveParts {
    pub origin: Origin,
    pub account: AccountId,
    pub transport: Arc<dyn LiveTransport>,
    pub keys: Arc<dyn KeyFlows>,
    pub drafts: LiveDrafts,
    pub feed: LiveFeed,
    // Asks for a pass when a live message needs a key the next pull may bring.
    pub journal: Journal,
    pub clock: Arc<dyn Clock>,
}

struct Parts {
    origin: Origin,
    account: AccountId,
    transport: Arc<dyn LiveTransport>,
    keys: Arc<dyn KeyFlows>,
    drafts: LiveDrafts,
    feed: LiveFeed,
    journal: Journal,
    clock: Arc<dyn Clock>,
    began: Instant,
}

impl Parts {
    fn now(&self) -> Millis {
        u64::try_from(self.began.elapsed().as_millis()).unwrap_or(u64::MAX)
    }
}

pub struct LiveEditing {
    parts: Arc<Parts>,
    open: Mutex<Vec<Weak<Inner>>>,
    closed: AtomicBool,
}

impl LiveEditing {
    pub fn new(parts: LiveParts) -> Self {
        let LiveParts {
            origin,
            account,
            transport,
            keys,
            drafts,
            feed,
            journal,
            clock,
        } = parts;
        Self {
            parts: Arc::new(Parts {
                origin,
                account,
                transport,
                keys,
                drafts,
                feed,
                journal,
                clock,
                began: Instant::now(),
            }),
            open: Mutex::default(),
            closed: AtomicBool::new(false),
        }
    }

    // On the runtime. `saved` is the query's saved text and `text` what the person has in the tab. A new log starts from
    // the saved one, and the rest goes in as the person's first edit. With a log or a draft there already,
    // `LiveQuery::attach` has another text than `text`, and the app keeps what the person typed in a tab of its own.
    pub async fn open(
        &self,
        place: QueryPlace,
        saved: &str,
        text: &str,
        listener: Arc<dyn LiveListener>,
    ) -> Result<LiveQuery, LiveError> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(SyncError::Cancelled.into());
        }
        let parts = &self.parts;
        parts.drafts.hold().await?;
        let draft = match parts.drafts.load(&place).await? {
            Stored::Nothing => None,
            Stored::Draft(draft) => Some(draft),
            Stored::Newer => return Err(SyncError::from(StateError::NewerFormat).into()),
        };
        let restored = match draft {
            Some(draft) => {
                let newest = parts.keys.vault_sealing_key(place.vault).await?.version();
                let restored = LiveSession::restore(&parts.origin, &place, parts.account, &draft, newest, dice);
                restored
                    .inspect_err(|error| tracing::warn!(code = error.code(), "a live draft does not go on"))
                    .ok()
            }
            None => None,
        };
        let state = match restored {
            Some(session) => State::new(place.vault, session, false),
            None => {
                let mut state = join::first(parts, &place, &with_plain_line_ends(saved)).await?;
                if state.started {
                    type_the_rest(&mut state.session, parts.now(), &with_plain_line_ends(text))?;
                }
                state
            }
        };
        let inner = Arc::new(Inner::new(Arc::clone(parts), place, state));
        {
            let mut open = self.open.lock().unwrap_or_else(PoisonError::into_inner);
            open.retain(|inner| inner.strong_count() > 0);
            open.push(Arc::downgrade(&inner));
        }
        let (following, heard) = parts.feed.follow(&inner.place);
        let run = Run::new(Arc::clone(&inner)).run(listener, following, heard);
        let task = tokio::spawn(run).abort_handle();
        Ok(LiveQuery { inner, task })
    }

    // What Sign Out and the loss of a vault ask about: the drafts with typing that never went out.
    pub async fn unsent(&self) -> Result<Vec<HeldDraft>, SyncError> {
        let held = self.parts.drafts.held().await?;
        Ok(held.into_iter().filter(|draft| draft.unsent).collect())
    }

    // The app is done with the sign-in, or opens sync again. What was typed is in the draft file.
    pub async fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        let open: Vec<Arc<Inner>> = {
            let mut open = self.open.lock().unwrap_or_else(PoisonError::into_inner);
            open.drain(..).filter_map(|inner| inner.upgrade()).collect()
        };
        for inner in open {
            if *inner.done.borrow() {
                continue;
            }
            let run = Run::new(Arc::clone(&inner));
            run.store().await;
            inner.lock().stopped = Some((CLOSED, false));
            inner.tell();
        }
        self.parts.drafts.close().await;
    }

    // At Sign Out, after the person was asked about what `unsent` says.
    pub async fn erase(&self) -> Result<(), SyncError> {
        self.parts.drafts.erase().await
    }
}

fn type_the_rest(session: &mut LiveSession, now: Millis, text: &str) -> Result<(), LiveError> {
    let typed = Change::between(&session.text().text(), text).map_err(LiveError::Text)?;
    session
        .typed(now, &typed.edits(), &[], UndoStep::New)
        .map(|_| ())
        .map_err(LiveError::Edit)
}

fn dice(below: Millis) -> Millis {
    Uuid::new_v4().as_u64_pair().0 % below.max(1)
}

#[cfg(test)]
mod tests;
