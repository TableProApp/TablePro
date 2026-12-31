use tablepro_core::{DriverError, LossPhase, StopReason, StopRequest, TimeoutPhase, TransportStream};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::errors::{io_error, protocol_error, server_error};
use crate::protocol::{Command, ProtocolError, Reply, ReplyReader};

/// How many lines a reply keeps when the command does not bound it. A
/// listing passes its own limit instead.
pub(crate) const UNBOUNDED_LINES: usize = usize::MAX;

/// One connection to the server, speaking the text protocol one request
/// at a time.
///
/// The protocol has no request ids, so replies match requests by order
/// alone and nothing else may be sent until a reply is whole. A command
/// whose reply is only part read, because the socket broke or a caller
/// stopped waiting, poisons the link: it is then dropped rather than
/// returned to the pool, since its next read would meet the old reply. A
/// server error reply is whole, so it leaves the link in step.
pub(crate) struct Link {
    stream: Box<dyn TransportStream>,
    poisoned: bool,
    closed: bool,
}

impl Link {
    pub(crate) fn new(stream: Box<dyn TransportStream>) -> Self {
        Self {
            stream,
            poisoned: false,
            closed: false,
        }
    }

    /// Whether the link may serve another call: it has no owed reply and
    /// its socket is open.
    pub(crate) fn is_reusable(&self) -> bool {
        !self.poisoned && !self.closed
    }

    /// Mark the link unusable, for a caller that gave up on a reply still
    /// on its way.
    pub(crate) fn poison(&mut self) {
        self.poisoned = true;
    }

    /// Send one command and read its reply whole. `line_limit` bounds a
    /// listing's lines; a value or status reply ignores it. A socket or
    /// framing failure poisons the link; a server error reply does not.
    pub(crate) async fn exchange(&mut self, command: &Command, line_limit: usize) -> Result<Reply, DriverError> {
        let bytes = command.wire_bytes();
        if let Err(error) = self.stream.write_all(&bytes).await {
            return Err(self.broken(io_error(&error, LossPhase::Statement)));
        }
        if let Err(error) = self.stream.flush().await {
            return Err(self.broken(io_error(&error, LossPhase::Statement)));
        }
        let mut reader = ReplyReader::new(command.reply_shape(), line_limit);
        let mut chunk = [0u8; 16 * 1024];
        loop {
            match reader.reply() {
                Ok(Some(reply)) => return Ok(reply),
                Ok(None) => {}
                // A server error reply is whole, so the link stays in step.
                Err(ProtocolError::Server(error)) => return Err(server_error(&error)),
                Err(other) => {
                    self.poisoned = true;
                    return Err(protocol_error(other));
                }
            }
            match self.stream.read(&mut chunk).await {
                Ok(0) => {
                    return Err(self.broken(DriverError::ConnectionLost {
                        during: LossPhase::Statement,
                    }));
                }
                Ok(read) => reader.append(&chunk[..read]),
                Err(error) => return Err(self.broken(io_error(&error, LossPhase::Statement))),
            }
        }
    }

    fn broken(&mut self, error: DriverError) -> DriverError {
        self.poisoned = true;
        self.closed = true;
        error
    }
}

/// Send one command, or the stop as its error once one is asked for. A
/// stop with a request already written poisons the link, since its reply
/// is left on the wire.
pub(crate) async fn send_stoppable(
    link: &mut Link,
    command: &Command,
    line_limit: usize,
    stop: &StopRequest,
) -> Result<Reply, DriverError> {
    let outcome = tokio::select! {
        biased;
        () = stop.requested() => None,
        reply = link.exchange(command, line_limit) => Some(reply),
    };
    match outcome {
        Some(reply) => reply,
        None => {
            link.poison();
            Err(stopped(stop))
        }
    }
}

/// What a call stopped before its reply reports. Nothing the server can
/// take back was left behind: the link is poisoned, so a deadline is a
/// timeout the server did not cancel.
pub(crate) fn stopped(stop: &StopRequest) -> DriverError {
    match stop.reason() {
        Some(StopReason::DeadlineElapsed) => DriverError::Timeout {
            phase: TimeoutPhase::Statement,
            server_cancelled: false,
        },
        Some(StopReason::Cancelled | StopReason::Shutdown) | None => DriverError::Cancelled,
    }
}
