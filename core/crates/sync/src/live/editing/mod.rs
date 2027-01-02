// Runs the live sessions of one sign-in (0164): one task for each query someone edits together, over the calls, the
// drafts and the event stream. Nothing here runs before the first `open`.

mod join;
mod people;
mod query;
mod run;
mod state;

use std::collections::HashSet;
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use live_text::{Change, UndoStep, with_plain_line_ends};
use tablepro_keys::encoding::{AccountId, Origin, TeamId};
use tokio::time::Instant;
use uuid::Uuid;

use self::query::Inner;
pub use self::query::{LiveListener, LiveQuery};
use self::run::Run;
pub use self::state::{LivePerson, LivePhase, LiveState, LiveTaken};
use self::state::{Mine, State};
use super::calls::LiveTransport;
use super::draft::Draft;
use super::feed::LiveFeed;
use super::session::{LiveError, LiveSession, Millis};
use super::store::{LiveDrafts, QueryPlace, Stored};
use crate::api::error::{StateError, SyncError};
use crate::api::key_flows::KeyFlows;
use crate::engine::{Clock, Journal};

const CLOSED: &str = "sync.live.closed";

pub struct LiveParts {
    pub origin: Origin,
    pub account: AccountId,
    pub transport: Arc<dyn LiveTransport>,
    // Not held: a query the app still has keeps no state file open once the sign-in's service is gone.
    pub keys: Weak<dyn KeyFlows>,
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
    keys: Weak<dyn KeyFlows>,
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

    fn keys(&self) -> Result<Arc<dyn KeyFlows>, SyncError> {
        self.keys.upgrade().ok_or(SyncError::Cancelled)
    }
}

#[derive(Clone, Copy)]
pub struct OpenTexts<'a> {
    // The query as the server has it, and its change tag.
    pub saved: &'a str,
    pub change_tag: &'a str,
    // As it was saved on this device, when that has not gone up yet.
    pub waiting: Option<&'a str>,
    pub tab: &'a str,
}

#[derive(Clone, PartialEq, Eq)]
pub struct UnsentText {
    pub place: QueryPlace,
    // The whole text of the tab. None for a draft of a later version of the app.
    pub text: Option<String>,
}

impl fmt::Debug for UnsentText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UnsentText")
            .field("place", &self.place)
            .finish_non_exhaustive()
    }
}

pub struct LiveEditing {
    parts: Arc<Parts>,
    open: Mutex<OpenQueries>,
    // Read and set under `open`, so that no query opens past `close`.
    closed: AtomicBool,
}

#[derive(Default)]
struct OpenQueries {
    opening: HashSet<QueryPlace>,
    here: Vec<Weak<Inner>>,
}

// While a query opens, nobody else here opens it.
struct Alone<'a> {
    editing: &'a LiveEditing,
    place: QueryPlace,
}

impl Drop for Alone<'_> {
    fn drop(&mut self) {
        self.editing.queries().opening.remove(&self.place);
    }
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

    // On the runtime. A new log starts from the saved text, and the rest goes in as the person's first edit. With a log
    // or a draft there already, `LiveQuery::attach` has another text than the tab, and the app keeps what the person
    // typed in a tab of its own. It waits for a session of the query that is leaving, and refuses while one runs.
    pub async fn open(
        &self,
        place: QueryPlace,
        texts: OpenTexts<'_>,
        listener: Arc<dyn LiveListener>,
    ) -> Result<LiveQuery, LiveError> {
        let _alone = self.alone(&place).await?;
        let parts = &self.parts;
        parts.drafts.hold().await?;
        let draft = match parts.drafts.load(&place).await? {
            Stored::Nothing => None,
            Stored::Draft(draft) => Some(draft),
            Stored::Newer => return Err(SyncError::from(StateError::NewerFormat).into()),
        };
        let saved = with_plain_line_ends(texts.saved);
        let mut left = None;
        let restored = match draft {
            Some(draft) => {
                let newest = parts.keys()?.vault_sealing_key(place.vault).await?.version();
                match LiveSession::restore(&parts.origin, &place, parts.account, &draft, newest, dice) {
                    Ok(session) => Some(session),
                    Err(LiveError::Draft(live_text::StateError::UnknownFormat)) => {
                        return Err(SyncError::from(StateError::NewerFormat).into());
                    }
                    Err(error) => {
                        tracing::warn!(code = error.code(), "a live draft does not go on");
                        left = typing_in(*draft);
                        None
                    }
                }
            }
            None => None,
        };
        let mut state = match restored {
            Some(session) => State::new(place.vault, session, false),
            None => {
                let mut state = join::first(parts, &place, &saved).await?;
                if state.started {
                    let (session, now) = (&mut state.session, parts.now());
                    if let Some(waiting) = texts.waiting.map(with_plain_line_ends) {
                        type_the_rest(session, now, &waiting)?;
                        session.saves(now, &waiting);
                    }
                    type_the_rest(session, now, &with_plain_line_ends(texts.tab))?;
                }
                state
            }
        };
        state
            .session
            .saved_copy(parts.now(), texts.change_tag.to_owned(), &saved);
        state.seen = with_plain_line_ends(texts.tab) == state.session.text().text();
        if let Some((text, draft)) = left.filter(|(text, _)| *text != state.session.text().text()) {
            state.keeps(text, Some(Mine { draft, store_at: None }));
        }
        let inner = Arc::new(Inner::new(Arc::clone(parts), place, state));
        {
            let mut open = self.queries();
            // Sign Out came while it opened, and nothing stops this one any more.
            if self.closed.load(Ordering::SeqCst) {
                return Err(SyncError::Cancelled.into());
            }
            open.here.retain(|inner| inner.strong_count() > 0);
            open.here.push(Arc::downgrade(&inner));
        }
        let (following, heard) = parts.feed.follow(&inner.place);
        inner.lock().following = Some(following);
        let run = Run::new(Arc::clone(&inner)).run(listener, heard);
        let task = tokio::spawn(run).abort_handle();
        Ok(LiveQuery { inner, task })
    }

    async fn alone(&self, place: &QueryPlace) -> Result<Alone<'_>, LiveError> {
        loop {
            let mut leaves = {
                let mut open = self.queries();
                if self.closed.load(Ordering::SeqCst) {
                    return Err(SyncError::Cancelled.into());
                }
                let mut here = open.here.iter().filter_map(Weak::upgrade);
                let here = here.find(|inner| inner.place == *place && !*inner.done.borrow());
                match here {
                    Some(inner) if inner.lock().leaving => inner.done.subscribe(),
                    Some(_) => return Err(LiveError::OpenHere),
                    None if !open.opening.insert(place.clone()) => return Err(LiveError::OpenHere),
                    None => {
                        return Ok(Alone {
                            editing: self,
                            place: place.clone(),
                        });
                    }
                }
            };
            // An error says that it is gone.
            let _ = leaves.wait_for(|done| *done).await;
        }
    }

    // What Sign Out and the loss of a vault ask about: the typing that never went out.
    pub async fn unsent(&self) -> Result<Vec<UnsentText>, SyncError> {
        for inner in self.running() {
            let stored = {
                let state = inner.lock();
                state.is_stored() || state.is_closed()
            };
            if !stored {
                Run::new(inner).store().await;
            }
        }
        let drafts = &self.parts.drafts;
        let mut unsent = Vec::new();
        for held in drafts.held().await?.into_iter().filter(|held| held.unsent) {
            let text = match drafts.load(&held.place).await? {
                Stored::Draft(draft) => draft.text(),
                Stored::Nothing | Stored::Newer => None,
            };
            unsent.push(UnsentText {
                place: held.place,
                text,
            });
        }
        Ok(unsent)
    }

    // The drafts of these vaults with nothing in them that the server doesn't have.
    pub async fn forget_sent(&self, lost: impl Fn(TeamId) -> bool) -> Result<(), SyncError> {
        let drafts = &self.parts.drafts;
        for held in drafts.held().await? {
            if !held.unsent && lost(held.place.vault) {
                drafts.discard(&held.place).await?;
            }
        }
        Ok(())
    }

    // The person was offered the text, or has it in a tab.
    pub async fn discard(&self, place: &QueryPlace) -> Result<(), SyncError> {
        self.parts.drafts.discard(place).await
    }

    // For the vault's Owner and Admins, when the log's snapshot opens for nobody new. Whoever has the query open goes on
    // in the next log from their own text. If nobody has, the next `open` starts one from the saved text.
    pub async fn start_over(&self, place: &QueryPlace) -> Result<(), LiveError> {
        join::start_over(&self.parts, place).await
    }

    // The app is done with the sign-in, or opens sync again. What was typed is in the draft file.
    pub async fn close(&self) {
        {
            let _open = self.queries();
            self.closed.store(true, Ordering::SeqCst);
        }
        for inner in self.running() {
            inner.lock().stop(CLOSED, false);
            Run::new(Arc::clone(&inner)).store().await;
            inner.tell();
            inner.kick.notify_one();
        }
        self.parts.drafts.close().await;
    }

    // A Sign Out that failed leaves the person signed in.
    pub async fn open_again(&self) {
        self.parts.drafts.open_again().await;
        self.closed.store(false, Ordering::SeqCst);
    }

    fn queries(&self) -> MutexGuard<'_, OpenQueries> {
        self.open.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn running(&self) -> Vec<Arc<Inner>> {
        let open = self.queries();
        let held = open.here.iter().filter_map(Weak::upgrade);
        held.filter(|inner| !*inner.done.borrow()).collect()
    }

    // At Sign Out, after the person was asked about what `unsent` says.
    pub async fn erase(&self) -> Result<(), SyncError> {
        self.parts.drafts.erase().await
    }
}

// Of a draft no session goes on from.
fn typing_in(draft: Draft) -> Option<(String, Draft)> {
    let text = draft.text().filter(|_| draft.unsent)?;
    Some((text, draft))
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
