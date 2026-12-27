use std::pin::Pin;
use std::sync::{Mutex, PoisonError};

use async_trait::async_trait;
use tablepro_core::{DriverError, LossPhase, ServerDiagnostics};
use tokio_util::sync::CancellationToken;

use super::channel::{ChannelError, DebugChannel, Pieces, Row};

type Answer = Pin<Box<dyn Future<Output = Result<Pieces, ChannelError>> + Send>>;

// Past it, what is tested loops. A session that steps to an entry it never reaches gives up after 10,000.
const MOST_STATEMENTS: usize = 12_000;

// A session that answers each statement through `respond` and keeps what it was asked. Statements take turns, as on a
// real one, so a call that never returns holds up every later one.
pub(super) struct ScriptedChannel {
    turn: tokio::sync::Mutex<()>,
    asked: Mutex<Vec<String>>,
    respond: Box<dyn Fn(&str) -> Answer + Send + Sync>,
    closed: CancellationToken,
}

impl ScriptedChannel {
    pub(super) fn new(respond: impl Fn(&str) -> Answer + Send + Sync + 'static) -> Self {
        Self {
            turn: tokio::sync::Mutex::new(()),
            asked: Mutex::default(),
            respond: Box::new(respond),
            closed: CancellationToken::new(),
        }
    }

    pub(super) fn silent() -> Self {
        Self::new(|_| answer(Ok(Vec::new())))
    }

    pub(super) fn sent(&self) -> Vec<String> {
        self.asked.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    pub(super) fn was_sent(&self, part: &str) -> bool {
        self.sent().iter().any(|sql| sql.contains(part))
    }

    pub(super) fn is_closed(&self) -> bool {
        self.closed.is_cancelled()
    }

    fn ask(&self, sql: &str) {
        let mut asked = self.asked.lock().unwrap_or_else(PoisonError::into_inner);
        assert!(asked.len() < MOST_STATEMENTS, "the session asks without an end");
        asked.push(sql.to_owned());
    }
}

pub(super) fn answer(answer: Result<Pieces, ChannelError>) -> Answer {
    Box::pin(async move { answer })
}

pub(super) fn server_error(number: u32, message: &str) -> ChannelError {
    ChannelError {
        number: Some(number),
        message: message.to_owned(),
        error: Box::new(DriverError::reported(ServerDiagnostics::new(None, message))),
    }
}

pub(super) fn lost_connection() -> ChannelError {
    ChannelError::lost(DriverError::ConnectionLost {
        during: LossPhase::Statement,
    })
}

#[async_trait]
impl DebugChannel for ScriptedChannel {
    async fn execute(&self, sql: &str, binds: &[String]) -> Result<(), ChannelError> {
        self.read_pieces(sql, binds).await.map(drop)
    }

    async fn read_pieces(&self, block: &str, _binds: &[String]) -> Result<Pieces, ChannelError> {
        if self.is_closed() {
            return Err(lost_connection());
        }
        self.ask(block);
        let answer = async {
            let _turn = self.turn.lock().await;
            (self.respond)(block).await
        };
        tokio::select! {
            answer = answer => answer,
            () = self.closed.cancelled() => Err(lost_connection()),
        }
    }

    async fn query(&self, sql: &str, _binds: &[String]) -> Result<Vec<Row>, ChannelError> {
        self.ask(sql);
        Ok(Vec::new())
    }

    fn close(&self) {
        self.closed.cancel();
    }
}
