use oracledb::ToDbValue;
use tablepro_core::sql_syntax::SqlGrammar;
use tablepro_core::sql_syntax::script::{LexicalSettings, ScriptPlan};
use tablepro_core::statement::Statement;
use tablepro_core::{DriverError, ResultEvent, RowLimit, RunEnd, StopReason, StopRequest, TransactionState};

use crate::encode::{as_binds, encode_params};
use crate::errors::ends_connection;
use crate::server_output::{Notices, holds_transaction};
use crate::session::{Events, Session, Streamed};
use crate::statement_role::{StatementRole, commits, may_keep_transaction};

#[derive(Debug)]
pub(crate) struct RunOutcome {
    pub(crate) end: RunEnd,
    pub(crate) transaction: TransactionState,
    // Where the run left the session, and None where the server would not say.
    pub(crate) schema: Option<String>,
}

// One run on an editor tab's own connection.
//
// Oracle opens a transaction at the first write and keeps it until a COMMIT. Here, as on the other engines, a
// statement is saved as it ends, unless the person opened a transaction first.
pub(crate) struct EditorRun<'a> {
    pub(crate) session: &'a Session<'a>,
    pub(crate) events: &'a Events,
    pub(crate) request: &'a StopRequest,
    pub(crate) limit: RowLimit,
    // Whether the person opened a transaction that has not ended.
    pub(crate) open: bool,
    // Whether the last statement was a query, which may have locked rows.
    pub(crate) queried: bool,
}

enum Halt {
    Failed(DriverError),
    Stopped,
}

impl From<DriverError> for Halt {
    fn from(error: DriverError) -> Self {
        match error {
            DriverError::Cancelled => Self::Stopped,
            error => Self::Failed(error),
        }
    }
}

impl EditorRun<'_> {
    // An error is the connection's own: what the statements ended with is in the outcome.
    pub(crate) fn script(self, sql: &str) -> Result<RunOutcome, DriverError> {
        self.each(sql, statements(sql), &[])
    }

    // Text that is not one statement goes whole, so its parameters keep their places.
    pub(crate) fn bound(self, statement: &Statement) -> Result<RunOutcome, DriverError> {
        let sql = statement.sql();
        let binds = match encode_params(statement.params()) {
            Ok(binds) => binds,
            // Nothing was sent, so the connection and its transaction are as they were.
            Err(error) => return self.finish(RunEnd::Failed(error), &mut Notices::default()),
        };
        let sent = match statements(sql) {
            one if one.len() == 1 => one,
            _ => vec![(0, sql)],
        };
        self.each(sql, sent, &as_binds(&binds))
    }

    fn each(
        mut self,
        sql: &str,
        sent: Vec<(usize, &str)>,
        binds: &[&dyn ToDbValue],
    ) -> Result<RunOutcome, DriverError> {
        let mut notices = Notices::default();
        let mut end = RunEnd::Completed;
        for (start, text) in sent {
            if self.request.is_requested() {
                end = stopped(self.request);
                break;
            }
            match self.statement(text, binds, &mut notices) {
                Ok(()) => {}
                Err(Halt::Failed(error)) if ends_connection(&error) => return Err(error),
                Err(Halt::Failed(error)) => {
                    end = RunEnd::Failed(placed(error, sql, start));
                    break;
                }
                Err(Halt::Stopped) => {
                    end = stopped(self.request);
                    break;
                }
            }
        }
        self.finish(end, &mut notices)
    }

    fn statement(&mut self, text: &str, binds: &[&dyn ToDbValue], notices: &mut Notices) -> Result<(), Halt> {
        // The locks of a SELECT ... FOR UPDATE last no longer than the statement.
        if std::mem::take(&mut self.queried) && !self.open {
            self.save()?;
            // A stop during the COMMIT sent no break.
            if self.request.is_requested() {
                return Err(Halt::Stopped);
            }
        }
        let role = StatementRole::of(text);
        if role == StatementRole::EndsTransaction {
            return self.end_transaction(text);
        }
        // One the person opened and wrote nothing in yet has nothing a block could end.
        let empty = self.open
            && matches!(role, StatementRole::Block | StatementRole::Definition)
            && self.in_transaction()? == Some(false);
        let mut outcome = match role {
            StatementRole::Query => self.query(text, binds),
            _ => self.command(text, binds, role),
        };
        if role == StatementRole::Block && !matches!(&outcome, Err(Halt::Failed(error)) if ends_connection(error)) {
            let collected = notices.collect(self.session, self.events);
            outcome = outcome.and(collected.map(drop).map_err(Halt::from));
        }
        match &outcome {
            Ok(()) => match role {
                StatementRole::Query => self.queried = true,
                StatementRole::OpensTransaction => self.open = true,
                StatementRole::Definition => {
                    self.open = self.open && self.in_transaction()?.unwrap_or_else(|| may_keep_transaction(text));
                    notices.compile_errors(self.session, text, self.events)?;
                }
                StatementRole::Block if self.open => self.open = empty || self.may_be_in_transaction()?,
                StatementRole::Block | StatementRole::RowChange | StatementRole::Other if !self.open => self.save()?,
                _ => {}
            },
            Err(Halt::Failed(error)) if ends_connection(error) => {}
            Err(_) if self.open => {
                if role.may_end_transaction() {
                    self.open = empty || self.may_be_in_transaction()?;
                }
            }
            Err(_) => self.session.roll_back()?,
        }
        outcome
    }

    fn query(&self, text: &str, binds: &[&dyn ToDbValue]) -> Result<(), Halt> {
        let mut read = self
            .session
            .open_query(text, binds, self.limit.get().saturating_add(1))?;
        match self.session.stream(&mut read, Some(self.limit), self.events)? {
            Streamed::Finished { .. } => Ok(()),
            Streamed::ConsumerGone { .. } => Err(Halt::Stopped),
        }
    }

    fn command(&self, text: &str, binds: &[&dyn ToDbValue], role: StatementRole) -> Result<(), Halt> {
        let rows = self.session.run_with(text, binds)?;
        let rows_affected = (role == StatementRole::RowChange).then_some(rows);
        match self.events.send(ResultEvent::CommandCompleted { rows_affected }) {
            true => Ok(()),
            false => Err(Halt::Stopped),
        }
    }

    // A break that lands in a COMMIT would leave its outcome unknown, so none is sent while one runs.
    fn save(&self) -> Result<(), Halt> {
        if !self.session.gate().hold() || self.request.is_requested() {
            self.session.settle()?;
            self.session.roll_back()?;
            return Err(Halt::Stopped);
        }
        let saved = self.session.commit();
        self.session.gate().allow();
        Ok(saved?)
    }

    // Stopped before it is sent, or not at all.
    fn end_transaction(&mut self, text: &str) -> Result<(), Halt> {
        if !self.session.gate().hold() || self.request.is_requested() {
            self.session.settle()?;
            return Err(Halt::Stopped);
        }
        let ended = match commits(text) {
            true => self.session.committing(|| self.session.run(text)),
            false => self.session.run(text),
        };
        self.session.gate().allow();
        match ended {
            Ok(_) => self.open = false,
            // A COMMIT the server refuses may have rolled back.
            Err(error) if !ends_connection(&error) => {
                self.open = self.open && self.may_be_in_transaction()?;
                return Err(error.into());
            }
            Err(error) => return Err(error.into()),
        }
        match self.events.send(ResultEvent::CommandCompleted { rows_affected: None }) {
            true => Ok(()),
            false => Err(Halt::Stopped),
        }
    }

    // Where the server will not say, a transaction that was open counts as open still.
    fn may_be_in_transaction(&self) -> Result<bool, DriverError> {
        Ok(self.in_transaction()?.unwrap_or(true))
    }

    fn in_transaction(&self) -> Result<Option<bool>, DriverError> {
        // A stop that came meanwhile is seen before the next statement.
        self.session.gate().hold();
        self.session.settle()?;
        let open = holds_transaction(self.session);
        self.session.gate().allow();
        open
    }

    // Prints what is left, and lets go of the locks the last query took outside a transaction.
    fn finish(self, end: RunEnd, notices: &mut Notices) -> Result<RunOutcome, DriverError> {
        self.session.gate().hold();
        self.session.settle()?;
        // Ending a transaction that is not there does no harm.
        let settled = notices.collect(self.session, self.events)?;
        if settled.in_transaction.unwrap_or(true) && !self.open {
            match end {
                RunEnd::Completed => self.session.commit()?,
                _ => self.session.roll_back()?,
            }
        }
        let transaction = match self.open {
            true => TransactionState::InTransaction,
            false => TransactionState::Idle,
        };
        Ok(RunOutcome {
            end,
            transaction,
            schema: settled.schema,
        })
    }
}

// Text the splitter cannot finish goes whole, so the error is the server's own.
pub(crate) fn statements(sql: &str) -> Vec<(usize, &str)> {
    let plan = ScriptPlan::build(
        sql,
        SqlGrammar::Oracle,
        LexicalSettings::default_for(SqlGrammar::Oracle),
    );
    if !plan.diagnostics().is_empty() {
        return vec![(0, sql)];
    }
    plan.statements()
        .iter()
        .map(|statement| (statement.range.start, statement.text(sql)))
        .collect()
}

// The place in the whole run, not in the one statement the server saw.
fn placed(error: DriverError, sql: &str, start: usize) -> DriverError {
    match error {
        DriverError::Server(mut diagnostics) => {
            let before = sql.get(..start).map_or(0, |before| before.chars().count());
            let before = u32::try_from(before).unwrap_or(u32::MAX);
            diagnostics.position = diagnostics.position.map(|position| position.saturating_add(before));
            DriverError::Server(diagnostics)
        }
        error => error,
    }
}

// The server answers every break the run sent, so a stop is always its own.
pub(crate) fn stopped(request: &StopRequest) -> RunEnd {
    match request.reason() {
        Some(StopReason::DeadlineElapsed) => RunEnd::TimedOut { server_cancelled: true },
        Some(StopReason::Cancelled | StopReason::Shutdown) | None => RunEnd::Cancelled,
    }
}

#[cfg(test)]
mod tests {
    use tablepro_core::ServerDiagnostics;

    use super::*;

    #[test]
    fn a_script_is_sent_statement_by_statement() {
        let sql = "SELECT 1 FROM dual;\nBEGIN\n  NULL;\nEND;\n/\nDELETE FROM t";
        let sent: Vec<&str> = statements(sql).into_iter().map(|(_, text)| text).collect();

        assert_eq!(sent, ["SELECT 1 FROM dual", "BEGIN\n  NULL;\nEND;", "DELETE FROM t"]);
    }

    #[test]
    fn an_error_is_placed_in_the_whole_run() {
        let sql = "SELECT 'é' FROM dual;\nSELECT x FROM dual";
        let start = statements(sql)[1].0;
        let error = DriverError::reported(ServerDiagnostics {
            position: Some(8),
            ..ServerDiagnostics::new(None, "invalid identifier")
        });

        let DriverError::Server(diagnostics) = placed(error, sql, start) else {
            unreachable!("the error keeps its kind");
        };
        assert_eq!(diagnostics.position, Some(30));
    }
}
