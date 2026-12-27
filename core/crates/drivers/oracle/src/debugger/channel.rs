use std::error::Error as _;
use std::sync::Arc;

use async_trait::async_trait;
use oracledb::{Connection, Cursor, DB_TYPE_CURSOR, Error, ErrorKind};
use tablepro_core::DriverError;
use tablepro_core::debug::DebugError;
use tokio::sync::Mutex;

use super::payload::Payload;
use crate::encode::{Bind, as_binds, text};
use crate::errors::map_error;
use crate::link::OracleLink;

const MARKED_FOR_KILL: u32 = 31;

#[derive(Debug, Clone, PartialEq)]
pub(super) struct ChannelError {
    // The server's own number. None when the connection failed, which says nothing about the session at its other end.
    pub(super) number: Option<u32>,
    pub(super) message: String,
    pub(super) error: Box<DriverError>,
}

impl ChannelError {
    pub(super) fn of(error: &Error) -> Self {
        let message = error.to_string();
        // The crate adds a link to Oracle's error help below the server's text.
        let message = message.split("\nHelp: ").next().unwrap_or_default().trim_end();
        Self {
            number: number_of(error),
            message: message.to_owned(),
            error: Box::new(map_error(error)),
        }
    }

    pub(super) fn lost(error: DriverError) -> Self {
        Self {
            number: None,
            message: error.to_string(),
            error: Box::new(error),
        }
    }

    pub(super) fn is_marked_for_kill(&self) -> bool {
        self.number == Some(MARKED_FOR_KILL)
    }
}

// The crate reports an answer that ends the session, ORA-00028 of a kill for one, as a dead connection caused by it.
fn number_of(error: &Error) -> Option<u32> {
    let caused = error.source().and_then(|cause| cause.downcast_ref::<Error>());
    match caused.unwrap_or(error).kind() {
        ErrorKind::DbError(error) => u32::try_from(error.code()).ok(),
        _ => None,
    }
}

impl From<ChannelError> for DebugError {
    fn from(error: ChannelError) -> Self {
        Self::Driver(*error.error)
    }
}

pub(super) type Pieces = Vec<Option<String>>;
pub(super) type Row = Vec<Option<String>>;

// One session of the debugger: the target, the one that drives it over DBMS_DEBUG, or the one that helps JDWP. Its
// calls run one after the other, and one whose caller went away still runs to its end before the next.
#[async_trait]
pub(super) trait DebugChannel: Send + Sync {
    async fn execute(&self, sql: &str, binds: &[String]) -> Result<(), ChannelError>;

    // Runs a block whose last bind is `:rows`, and reads the pieces of its cursor.
    async fn read_pieces(&self, block: &str, binds: &[String]) -> Result<Pieces, ChannelError>;

    async fn query(&self, sql: &str, binds: &[String]) -> Result<Vec<Row>, ChannelError>;

    // Closes the connection under whatever runs on it.
    fn close(&self);
}

pub(super) async fn read_payload(
    channel: &dyn DebugChannel,
    block: &str,
    binds: &[String],
) -> Result<Payload, DebugError> {
    Payload::from_pieces(&channel.read_pieces(block, binds).await?)
}

pub(super) struct LinkChannel {
    link: Arc<OracleLink>,
    turn: Arc<Mutex<()>>,
}

impl LinkChannel {
    pub(super) fn new(link: OracleLink) -> Self {
        Self {
            link: Arc::new(link),
            turn: Arc::default(),
        }
    }

    async fn run<T, W>(&self, sql: &str, binds: &[String], work: W) -> Result<T, ChannelError>
    where
        T: Send + 'static,
        W: FnOnce(&Connection, &str, Vec<Bind>) -> Result<T, Error> + Send + 'static,
    {
        let (link, turn) = (self.link.clone(), self.turn.clone());
        let (sql, binds) = (sql.to_owned(), binds.to_vec());
        let running = tokio::spawn(async move {
            let _turn = turn.lock_owned().await;
            // The server's refusals pass through as they are: a killed session's number matters here.
            link.call(move |client| {
                let binds = binds.iter().map(|bind| text(bind)).collect();
                match work(client, &sql, binds) {
                    Ok(done) => Ok(Ok(done)),
                    Err(error) => {
                        let error = ChannelError::of(&error);
                        match error.number {
                            Some(_) => Ok(Err(error)),
                            None => Err(*error.error),
                        }
                    }
                }
            })
            .await
            .unwrap_or_else(|error| Err(ChannelError::lost(error)))
        });
        running
            .await
            .unwrap_or_else(|error| Err(ChannelError::lost(DriverError::Protocol(error.to_string()))))
    }
}

#[async_trait]
impl DebugChannel for LinkChannel {
    async fn execute(&self, sql: &str, binds: &[String]) -> Result<(), ChannelError> {
        self.run(sql, binds, |client, sql, binds| {
            client.execute(sql, as_binds(&binds).as_slice()).map(drop)
        })
        .await
    }

    async fn read_pieces(&self, block: &str, binds: &[String]) -> Result<Pieces, ChannelError> {
        self.run(block, binds, |client, block, mut binds| {
            binds.push(Box::new(DB_TYPE_CURSOR));
            let mut done = client.execute(block, as_binds(&binds).as_slice())?;
            let cursor: Cursor = done.out_bind_data().take(0)?;
            cursor.map(|row| row?.get(0)).collect()
        })
        .await
    }

    async fn query(&self, sql: &str, binds: &[String]) -> Result<Vec<Row>, ChannelError> {
        self.run(sql, binds, |client, sql, binds| {
            client
                .query(sql, as_binds(&binds).as_slice())?
                .map(|row| {
                    let row = row?;
                    (0..row.columns().len()).map(|index| row.get(index)).collect()
                })
                .collect()
        })
        .await
    }

    fn close(&self) {
        self.link.sever();
    }
}
