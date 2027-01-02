// Joining a query's log: a new one, the one that is there, or again after a session is over (0164, When a log ends).

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use tablepro_keys::encoding::{LiveSessionId, Version};
use tablepro_keys::live::Sender;
use uuid::Uuid;

use super::run::{Run, code_of, me};
use super::state::{Came, Next, State};
use super::{Parts, dice};
use crate::api::error::SyncError;
use crate::api::key_flows::VaultKeyAt;
use crate::api::transport::TransportError;
use crate::live::calls::{JoinLive, LogState, NotTaken};
use crate::live::{LiveError, LiveSession, Millis, Over, QueryPlace, Refused};

const STARTING_AGAIN: Duration = Duration::from_millis(1_500);
// The server gives up on whoever starts one after 30 seconds.
const STARTING_TRIES: u32 = 25;
const AGAIN: Millis = 2_000;
// Sealed. An honest log has far less after its snapshot, and its end is only the server's word.
const MOST_TO_READ: usize = 64 << 20;

// A session that has read its log to the end, with what it read.
struct Fresh {
    next: Next,
    // Who has the query open, each with their cursor message.
    shown: Vec<crate::live::Shown>,
}

pub(super) enum NotJoined {
    Refused { why: Refused, code: &'static str },
    Failed(LiveError),
}

impl From<NotTaken> for NotJoined {
    fn from(not: NotTaken) -> Self {
        Self::Refused {
            why: not.why,
            code: code_of(&not.error),
        }
    }
}

impl From<LiveError> for NotJoined {
    fn from(error: LiveError) -> Self {
        Self::Failed(error)
    }
}

impl From<SyncError> for NotJoined {
    fn from(error: SyncError) -> Self {
        Self::Failed(error.into())
    }
}

struct Opening<'a> {
    parts: &'a Parts,
    place: &'a QueryPlace,
}

impl Opening<'_> {
    // `text` is what a new log starts from, and `saving` the saved texts it has in it. Every batch read has its key here,
    // so what it returns can be taken at once.
    async fn join(&self, text: &str, saving: &[[u8; 32]], replaces: Option<LiveSessionId>) -> Result<Fresh, NotJoined> {
        let (place, transport) = (self.place, &self.parts.transport);
        let me = Sender {
            account: self.parts.account,
            session: LiveSessionId(Uuid::new_v4()),
        };
        let join = JoinLive {
            session: me.session,
            format: live_text::limits::FORMAT,
            replaces,
        };
        let mut tries = 0;
        let joined = loop {
            let proof = self.proof().await?;
            let joined = transport.join_live(place, join, &proof).await;
            tries += 1;
            // Of two who come at once, one may hear it as an error.
            let starting = match &joined {
                Ok(joined) => joined.state == LogState::Starting,
                Err(not) => not.is_starting(),
            };
            if !starting || tries == STARTING_TRIES {
                break joined?;
            }
            tokio::time::sleep(STARTING_AGAIN).await;
        };
        let newest = self.parts.keys()?.vault_sealing_key(place.vault).await?.version();
        let origin = &self.parts.origin;
        let made = |session, batches, end, started| Next {
            session,
            batches,
            end,
            number: joined.number,
            had_ended: joined.had_ended,
            started,
        };
        if joined.state == LogState::New {
            let session = LiveSession::start(origin, place, joined.name, me, text, saving, newest, dice)?;
            return Ok(Fresh {
                next: made(session, VecDeque::new(), (0, newest), true),
                shown: Vec::new(),
            });
        }
        if joined.state == LogState::Starting {
            return Err(NotJoined::Refused {
                why: Refused::Later(None),
                code: "sync.live.starting",
            });
        }
        let log = joined.name.log;
        let proof = self.proof().await?;
        let mut page = transport.read_live(place, log, None, &proof).await?;
        // `read_live` has one when it was asked from no number.
        let (head, sealed) = page.snapshot.take().ok_or(LiveError::Snapshot)?;
        let key = self.held(sealed.kv).await?;
        let VaultKeyAt::Held(held) = key.as_ref() else {
            return Err(waits_for_key());
        };
        let newest = newest.max(held.version());
        let session = LiveSession::join(origin, place, joined.name, me, &head, &sealed, held, newest, dice)?;
        let mut batches = VecDeque::new();
        let mut last = session.text().position();
        let mut bytes = 0;
        loop {
            if page.epoch != joined.name.epoch {
                return Err(gone());
            }
            for batch in page.batches {
                if batch.number != last + 1 {
                    return Err(SyncError::Malformed { what: "live log" }.into());
                }
                last = batch.number;
                bytes += size_of::<Came>() + batch.sealed.ct.len();
                // As with a snapshot that doesn't open, an Owner or Admin can start over.
                if bytes > MOST_TO_READ {
                    return Err(LiveError::Snapshot.into());
                }
                let key = self.held(batch.sealed.kv).await?;
                batches.push_back(Came { batch, key });
            }
            if !page.more {
                break;
            }
            let proof = self.proof().await?;
            page = transport.read_live(place, log, Some(last), &proof).await?;
        }
        Ok(Fresh {
            next: made(session, batches, (page.number, newest), false),
            shown: page.shown,
        })
    }

    async fn proof(&self) -> Result<crate::api::transport::DpopKey, NotJoined> {
        match self.parts.keys()?.dpop_key().await? {
            Some(proof) => Ok(proof),
            None => Err(NotTaken::from(TransportError::DeviceNotApproved).into()),
        }
    }

    async fn held(&self, version: Version) -> Result<Arc<VaultKeyAt>, NotJoined> {
        let key = self.parts.keys()?.vault_key_at(self.place.vault, version).await?;
        match key {
            VaultKeyAt::Held(_) => Ok(Arc::new(key)),
            VaultKeyAt::NotYet | VaultKeyAt::NeedsUpdate => Err(waits_for_key()),
        }
    }
}

fn waits_for_key() -> NotJoined {
    NotJoined::Refused {
        why: Refused::Later(None),
        code: "sync.live.needs_key",
    }
}

fn gone() -> NotJoined {
    NotJoined::Refused {
        why: Refused::Over(Over::Log),
        code: "sync.live.gone",
    }
}

pub(super) async fn start_over(parts: &Parts, place: &QueryPlace) -> Result<(), LiveError> {
    let refused = |not: NotTaken| LiveError::NotJoined {
        code: code_of(&not.error),
        wait: None,
    };
    let opening = Opening { parts, place };
    let proof = opening.proof().await.map_err(into_error)?;
    let join = JoinLive {
        session: LiveSessionId(Uuid::new_v4()),
        format: live_text::limits::FORMAT,
        replaces: None,
    };
    let joined = parts.transport.join_live(place, join, &proof).await.map_err(refused)?;
    let proof = opening.proof().await.map_err(into_error)?;
    let ended = parts.transport.end_live(place, joined.name.log, &proof).await;
    ended.map_err(refused)
}

fn into_error(not: NotJoined) -> LiveError {
    match not {
        NotJoined::Failed(error) => error,
        NotJoined::Refused { why, code } => LiveError::NotJoined {
            code,
            wait: match why {
                Refused::Later(wait) => wait,
                _ => None,
            },
        },
    }
}

// The first time, with no session from before.
pub(super) async fn first(parts: &Parts, place: &QueryPlace, saved: &str) -> Result<State, LiveError> {
    let opening = Opening { parts, place };
    let fresh = opening.join(saved, &[], None).await.map_err(into_error)?;
    let now = parts.now();
    let Next {
        session,
        batches,
        end,
        started,
        ..
    } = fresh.next;
    let mut state = State::new(place.vault, session, started);
    state.queue(batches);
    state.end = Some(end);
    state.receive(now, None);
    for shown in fresh.shown {
        // Its key may be newer than any the log needed, and then the next message shows the person.
        if let Ok(key) = opening.held(shown.sealed.kv).await
            && let Ok(crate::live::Here::Yes) = state.session.cursor(now, shown.from, &shown.sealed, &key)
        {
            state.saw(shown.from, now);
        }
    }
    Ok(state)
}

impl Run {
    // A new session that names the old one, which the server ends first. The app switches to it with its next `take`.
    pub(super) async fn rejoin(&self) {
        let (old, text, saving, name) = {
            let mut state = self.inner.lock();
            state.asked_again = false;
            let session = &state.session;
            let saving = session.saving().to_vec();
            (me(session), session.text().state().text, saving, session.name())
        };
        let opening = Opening {
            parts: &self.inner.parts,
            place: &self.inner.place,
        };
        let joined = tokio::select! {
            joined = opening.join(&text, &saving, Some(old.session)) => joined,
            () = self.leaves() => return,
        };
        let now = self.inner.now();
        let fresh = match joined {
            Ok(fresh) => fresh,
            Err(not) => return self.not_joined(not).await,
        };
        let other_log = fresh.next.session.name() != name;
        let reads_to = {
            let mut state = self.inner.lock();
            if state.is_closed() {
                return;
            }
            state.away = false;
            // The person may have asked while this one was on its way.
            state.asked_again = false;
            state.rejoined.push(now);
            if other_log {
                state.session.log_ended();
            }
            let reads_on = state.old_reads_on(fresh.next.had_ended);
            if !reads_on {
                state.inbox.clear();
                state.needs_key = None;
            }
            reads_on.then_some((state.queued_to, fresh.next.number))
        };
        if let Some((from, to)) = reads_to {
            self.old_reads(name.log, from, to).await;
        }
        {
            let mut state = self.inner.lock();
            state.next = Some(fresh.next);
            if !state.attached && state.can_switch() {
                state.switch(now);
            }
        }
        for shown in fresh.shown {
            // The switch may not have happened yet. Then the next cursor message shows the person.
            self.look_at(shown).await;
        }
        self.inner.tell();
    }

    // Up to where the server ended the old session. A batch of its own that got its number just before counts then, and
    // is no typing any more.
    async fn old_reads(&self, log: tablepro_keys::encoding::LiveLogId, mut from: u64, to: u64) {
        while from < to {
            let Ok(page) = self.page(log, Some(from)).await else {
                break;
            };
            let more = page.more;
            let batches: Vec<_> = page.batches.into_iter().filter(|batch| batch.number <= to).collect();
            let came = self.with_keys(batches).await;
            let mut state = self.inner.lock();
            let fits = state.queue(came);
            from = state.queued_to;
            if !fits || !more {
                break;
            }
        }
        let mut state = self.inner.lock();
        // It can't know then whether its batch counted, so both texts are shown.
        if state.queued_to < to {
            state.session.ends(Over::Log);
        }
    }

    async fn not_joined(&self, not: NotJoined) {
        let (why, code) = match not {
            NotJoined::Refused { why, code } => (why, code),
            NotJoined::Failed(error) => (Refused::Batch, error.code()),
        };
        let again_in = match why {
            Refused::Later(wait) => wait.unwrap_or(AGAIN).max(AGAIN),
            // The log was gone by the time it was read.
            Refused::Over(Over::Log) => AGAIN,
            _ => {
                self.inner.lock().stop(code, true);
                self.inner.tell();
                return;
            }
        };
        {
            let mut state = self.inner.lock();
            state.asked_again = true;
            state.away = code == "sync.network";
            state.refused = Some(code);
            if code == "sync.live.needs_key" {
                self.ask_for_a_pass();
            }
        }
        self.inner.tell();
        tokio::select! {
            () = tokio::time::sleep(Duration::from_millis(again_in)) => {}
            () = self.leaves() => {}
        }
    }

    // Once the person leaves.
    pub(super) async fn leaves(&self) {
        let mut left = self.inner.left.subscribe();
        if left.wait_for(|left| *left).await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}
