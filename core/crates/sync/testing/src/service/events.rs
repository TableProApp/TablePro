// `GET /v2/sync/events` (0159): the streams this server holds, and the ways a server or the network breaks one.

use std::sync::{MutexGuard, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use tablepro_keys::encoding::AccountId;
use tablepro_sync::api::events::{CloseReason, EventStream, NoStream, ServerEvent};
use tablepro_sync::api::ids::{DeviceRowId, ScopeName};
use tablepro_sync::api::transport::TransportError;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::time::Instant;

use super::{FakeClient, FakeServer, ScopeOwner};

const COMMENT_EVERY: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Streams {
    // The scopes body lists no `events`, as on a server from before them.
    #[default]
    Off,
    On,
    // A proxy keeps the answer until it ends, so not even the first comment comes.
    HeldBack,
    // The connection died after the first comment and nobody said so.
    HalfOpen,
    // Each stream ends right after its first comment, with this `closed` or none.
    EndAtOnce(Option<CloseReason>),
    Refused(TransportError),
}

#[derive(Debug, Default)]
pub(crate) struct Events {
    streams: Streams,
    asked_at: Vec<Instant>,
    held: Vec<Held>,
    // Changes no stream hears of.
    lost: bool,
    // What the scopes answer advertises, when not the usual minute.
    poll_secs: Option<u64>,
}

#[derive(Debug)]
struct Held {
    account: AccountId,
    row: DeviceRowId,
    to: UnboundedSender<ServerEvent>,
}

impl FakeServer {
    fn events(&self) -> MutexGuard<'_, Events> {
        self.events.lock().unwrap_or_else(PoisonError::into_inner)
    }

    // The streams already open stay as they are.
    pub fn set_streams(&self, streams: Streams) {
        self.events().streams = streams;
    }

    pub(crate) fn lists_events(&self) -> bool {
        self.events().streams != Streams::Off
    }

    pub fn set_poll_secs(&self, secs: u64) {
        self.events().poll_secs = Some(secs);
    }

    pub(crate) fn poll_secs(&self) -> u64 {
        self.events().poll_secs.unwrap_or(60)
    }

    pub fn lose_events(&self, lost: bool) {
        self.events().lost = lost;
    }

    // When each stream was asked for, whatever the answer.
    pub fn streams_asked_at(&self) -> Vec<Instant> {
        self.events().asked_at.clone()
    }

    pub fn open_streams(&self) -> usize {
        let mut events = self.events();
        events.held.retain(|held| !held.to.is_closed());
        events.held.len()
    }

    // `changed` to every stream whose sign-in reaches the scope.
    pub fn tell(&self, owner: ScopeOwner) {
        let members: Vec<AccountId> = match owner {
            ScopeOwner::Personal(account) | ScopeOwner::History(account) => vec![account],
            ScopeOwner::Team(team) => self
                .lock()
                .teams
                .get(&team)
                .map(|data| data.members.keys().copied().collect())
                .unwrap_or_default(),
        };
        let events = self.events();
        if events.lost {
            return;
        }
        for held in events.held.iter().filter(|held| members.contains(&held.account)) {
            // A stream dropped meanwhile hears nothing.
            let _ = held.to.send(ServerEvent::Changed(owner.scope()));
        }
    }

    // Every stream ends, with `closed` first when a reason is given.
    pub fn end_streams(&self, reason: Option<CloseReason>) {
        for held in self.events().held.drain(..) {
            if let Some(reason) = reason {
                let _ = held.to.send(ServerEvent::Closed(reason));
            }
        }
    }
}

impl FakeClient {
    pub(crate) async fn open_events(&self, first_comment_within: Duration) -> Result<Box<dyn EventStream>, NoStream> {
        if self.server.lock().removed_rows.contains(&self.device_row) {
            self.server.events().asked_at.push(Instant::now());
            return Err(NoStream::Refused(TransportError::DeviceRemoved));
        }
        let streams = {
            let mut events = self.server.events();
            events.asked_at.push(Instant::now());
            events.streams.clone()
        };
        let (to, from) = unbounded_channel();
        match streams {
            Streams::Off => return Err(NoStream::Refused(TransportError::NotFound)),
            Streams::Refused(error) => return Err(NoStream::Refused(error)),
            Streams::HeldBack => {
                tokio::time::sleep(first_comment_within).await;
                return Err(NoStream::HeldBack);
            }
            Streams::EndAtOnce(reason) => {
                if let Some(reason) = reason {
                    let _ = to.send(ServerEvent::Closed(reason));
                }
            }
            Streams::On | Streams::HalfOpen => {
                let mut events = self.server.events();
                let (same, others) = std::mem::take(&mut events.held)
                    .into_iter()
                    .partition(|held: &Held| held.row == self.device_row);
                events.held = others;
                let same: Vec<Held> = same;
                for held in same {
                    let _ = held.to.send(ServerEvent::Closed(CloseReason::Replaced));
                }
                events.held.push(Held {
                    account: self.account,
                    row: self.device_row.clone(),
                    to,
                });
            }
        }
        Ok(Box::new(FakeStream {
            from,
            half_open: streams == Streams::HalfOpen,
        }))
    }

    // A push of the client's own is told too.
    pub(crate) fn tell_if_moved(&self, scope: ScopeName, was: u64) {
        let owner = ScopeOwner::of(scope, self.account);
        if self.server.horizon(owner) != was {
            self.server.tell(owner);
        }
    }
}

struct FakeStream {
    from: UnboundedReceiver<ServerEvent>,
    half_open: bool,
}

#[async_trait]
impl EventStream for FakeStream {
    async fn next(&mut self) -> Option<ServerEvent> {
        if self.half_open {
            return std::future::pending().await;
        }
        tokio::time::timeout(COMMENT_EVERY, self.from.recv())
            .await
            .unwrap_or(Some(ServerEvent::Comment))
    }
}
