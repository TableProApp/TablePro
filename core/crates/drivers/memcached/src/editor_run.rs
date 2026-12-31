use std::time::Duration;

use tablepro_core::sql_syntax::StatementAccess;
use tablepro_core::{
    DriverError, ReadOnlyRefusal, ResultSink, RunEnd, RunOptions, RunSummary, SinkFlow, TransactionState,
    UnsupportedFeature, UserSql, deadline_elapsed,
};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::command::{EditorUse, command_access, editor_use, parse, split_commands};
use crate::errors::{command_error, invalid_arguments};
use crate::link::Link;
use crate::protocol::{Command, Reply};
use crate::reply_rows::{emit, table_of};

/// Why a run stopped before the command did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Interrupt {
    Cancelled,
    DeadlineElapsed,
}

/// One run of an editor tab's text on its link: each command in turn,
/// until one fails or the run is stopped. The text protocol has no stop
/// of its own, so a run stopped with a request in flight poisons the
/// link, and the session opens a new one on its next run.
pub(crate) struct EditorRun {
    pub(crate) read_only: bool,
    pub(crate) statement_timeout: Option<Duration>,
    pub(crate) shutdown: CancellationToken,
}

enum Sent {
    Reply(Reply),
    Failed(DriverError),
    Stopped(Interrupt),
    Lost(DriverError),
}

impl EditorRun {
    /// The run's outcome, and whether the link is still in step for the
    /// next run.
    pub(crate) async fn run(
        self,
        link: &mut Link,
        sql: UserSql,
        options: RunOptions,
        mut sink: Box<dyn ResultSink>,
    ) -> (Result<RunSummary, DriverError>, bool) {
        let started = Instant::now();
        let run_deadline = options.deadline.map(|bound| started + bound);
        let line_limit = usize::try_from(options.row_limit.get()).unwrap_or(usize::MAX);
        for lexed in split_commands(sql.as_str()) {
            let arguments = match lexed.values {
                Ok(arguments) => arguments,
                Err(error) => return (Ok(summary(started, RunEnd::Failed(invalid_arguments(error)))), true),
            };
            if let Some(refused) = self.refusal(&arguments) {
                return (Ok(summary(started, RunEnd::Failed(refused))), true);
            }
            let command = match parse(&arguments) {
                Ok(command) => command,
                Err(error) => return (Ok(summary(started, RunEnd::Failed(command_error(error)))), true),
            };
            let deadline = match (run_deadline, self.statement_timeout) {
                (Some(run), Some(statement)) => Some(run.min(Instant::now() + statement)),
                (run, statement) => run.or_else(|| statement.map(|statement| Instant::now() + statement)),
            };
            if let Some(interrupt) = self.interrupted(&options.cancel, deadline) {
                return (Ok(summary(started, interrupt.end(false))), true);
            }
            let with_cas = matches!(
                command,
                Command::Get { with_cas: true, .. } | Command::GetAndTouch { with_cas: true, .. }
            );
            match self.send(link, &command, line_limit, &options.cancel, deadline).await {
                Sent::Reply(reply) => {
                    let table = table_of(reply, with_cas);
                    // A listing cut at the line limit leaves the rest on
                    // the wire, so the link cannot serve the next run.
                    let cut = table.server_cut;
                    let flow = self.deliver(sink.as_mut(), table, &options, deadline).await;
                    if cut {
                        link.poison();
                    }
                    match flow {
                        Ok(SinkFlow::ConsumerGone) => return (Ok(summary(started, RunEnd::Cancelled)), !cut),
                        Ok(SinkFlow::Continue) => {
                            if cut {
                                return (Ok(summary(started, RunEnd::Completed)), false);
                            }
                        }
                        Err(interrupt) => return (Ok(summary(started, interrupt.end(false))), true),
                    }
                }
                Sent::Failed(error) => return (Ok(summary(started, RunEnd::Failed(error))), true),
                Sent::Stopped(interrupt) => return (Ok(summary(started, interrupt.end(false))), false),
                Sent::Lost(error) => return (Err(error), false),
            }
        }
        (Ok(summary(started, RunEnd::Completed)), true)
    }

    /// Why the command is not sent: it would turn the link into a stream
    /// the editor cannot read, or it writes on a read-only connection,
    /// which Memcached itself cannot refuse.
    fn refusal(&self, arguments: &[Vec<u8>]) -> Option<DriverError> {
        if let EditorUse::Refused(command) = editor_use(arguments) {
            return Some(DriverError::Unsupported {
                feature: UnsupportedFeature::EditorCommand { command },
            });
        }
        (self.read_only && command_access(arguments) != StatementAccess::Read)
            .then_some(DriverError::ReadOnly(ReadOnlyRefusal::ClientGuard))
    }

    fn interrupted(&self, cancel: &CancellationToken, deadline: Option<Instant>) -> Option<Interrupt> {
        if cancel.is_cancelled() || self.shutdown.is_cancelled() {
            return Some(Interrupt::Cancelled);
        }
        deadline
            .is_some_and(|deadline| Instant::now() >= deadline)
            .then_some(Interrupt::DeadlineElapsed)
    }

    async fn send(
        &self,
        link: &mut Link,
        command: &Command,
        line_limit: usize,
        cancel: &CancellationToken,
        deadline: Option<Instant>,
    ) -> Sent {
        let outcome = tokio::select! {
            biased;
            reply = link.exchange(command, line_limit) => Some(reply),
            () = cancel.cancelled() => None,
            () = self.shutdown.cancelled() => None,
            () = deadline_elapsed(deadline) => None,
        };
        match outcome {
            Some(Ok(reply)) => Sent::Reply(reply),
            Some(Err(error)) if link.is_reusable() => Sent::Failed(error),
            Some(Err(error)) => Sent::Lost(error),
            None => {
                link.poison();
                Sent::Stopped(self.interrupted(cancel, deadline).unwrap_or(Interrupt::Cancelled))
            }
        }
    }

    async fn deliver(
        &self,
        sink: &mut dyn ResultSink,
        table: crate::reply_rows::ReplyTable,
        options: &RunOptions,
        deadline: Option<Instant>,
    ) -> Result<SinkFlow, Interrupt> {
        tokio::select! {
            biased;
            flow = emit(sink, table, Some(options.row_limit)) => Ok(flow),
            () = options.cancel.cancelled() => Err(Interrupt::Cancelled),
            () = self.shutdown.cancelled() => Err(Interrupt::Cancelled),
            () = deadline_elapsed(deadline) => Err(Interrupt::DeadlineElapsed),
        }
    }
}

fn summary(started: Instant, end: RunEnd) -> RunSummary {
    RunSummary {
        elapsed: started.elapsed(),
        end,
        // Memcached has no transaction.
        transaction_state: TransactionState::Idle,
    }
}

impl Interrupt {
    fn end(self, server_cancelled: bool) -> RunEnd {
        match self {
            Self::Cancelled => RunEnd::Cancelled,
            Self::DeadlineElapsed => RunEnd::TimedOut { server_cancelled },
        }
    }
}
