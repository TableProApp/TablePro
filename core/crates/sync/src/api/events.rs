// `GET /v2/sync/events` (0159): a stream that says which scope moved, never what changed in it. Only the
// queries it follows come with their batches.

use async_trait::async_trait;

use super::ids::ScopeName;
use super::transport::TransportError;
use crate::live::LiveEvent;

// The capability a server lists to a sign-in that may open the stream.
pub const EVENTS: &str = "events";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerEvent {
    // The server is still there. One opens the stream and one comes every 15 seconds.
    Comment,
    Changed(ScopeName),
    // Of a query the stream follows (0164).
    Live(Box<LiveEvent>),
    Closed(CloseReason),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseReason {
    Shutdown,
    TokenExpired,
    AccessChanged,
    // The same sign-in opened another stream.
    Replaced,
    Unavailable,
    // A reason this build does not know.
    Other,
}

const REASONS: [(CloseReason, &str); 5] = [
    (CloseReason::Shutdown, "shutdown"),
    (CloseReason::TokenExpired, "token_expired"),
    (CloseReason::AccessChanged, "access_changed"),
    (CloseReason::Replaced, "replaced"),
    (CloseReason::Unavailable, "unavailable"),
];

impl CloseReason {
    pub fn as_str(self) -> &'static str {
        REASONS
            .iter()
            .find(|(reason, _)| *reason == self)
            .map_or("other", |(_, name)| name)
    }

    pub fn parse(text: &str) -> Self {
        REASONS
            .iter()
            .find(|(_, name)| *name == text)
            .map_or(Self::Other, |(reason, _)| *reason)
    }
}

// Why no stream opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoStream {
    // Nothing came within the time given, as behind a proxy that keeps an answer until it ends.
    HeldBack,
    Refused(TransportError),
}

// An open stream. Dropping it ends the request.
#[async_trait]
pub trait EventStream: Send {
    // None once the stream ended, whatever ended it.
    async fn next(&mut self) -> Option<ServerEvent>;
}
