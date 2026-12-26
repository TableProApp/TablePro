use tablepro_core::statement::{GuardedStatement, RowGuard, Statement};
use tablepro_core::{
    DriverError, LossPhase, SessionFate, StopReason, StopRequest, TimeoutPhase, WriteAtomicity, WriteBatch, WriteKind,
    WriteLedger, WriteReport,
};

use crate::errors::ends_connection;
use crate::session::Session;
use crate::statement_role::StatementRole;

// The rows of an import that go to the server together.
const MAX_ROWS_TOGETHER: usize = 1_000;

// Oracle commits before and after each structure change, so nothing takes back one that landed.
pub(crate) fn atomicity(kind: WriteKind) -> WriteAtomicity {
    match kind {
        WriteKind::RowChanges => WriteAtomicity::Transactional,
        WriteKind::SchemaChanges | WriteKind::DatabaseChanges => WriteAtomicity::StatementByStatement,
    }
}

pub(crate) fn perform(
    session: &Session<'_>,
    batch: &WriteBatch,
    ledger: &WriteLedger,
    request: &StopRequest,
) -> Result<WriteReport, DriverError> {
    let write = Write {
        session,
        ledger,
        request,
        transactional: atomicity(batch.kind) == WriteAtomicity::Transactional,
    };
    write.run(&batch.steps)
}

struct Write<'a> {
    session: &'a Session<'a>,
    ledger: &'a WriteLedger,
    request: &'a StopRequest,
    transactional: bool,
}

enum StepFailure {
    Guard { expected: u64, actual: u64 },
    Error(DriverError),
}

impl From<DriverError> for StepFailure {
    fn from(error: DriverError) -> Self {
        Self::Error(error)
    }
}

impl Write<'_> {
    fn run(&self, steps: &[GuardedStatement]) -> Result<WriteReport, DriverError> {
        let mut affected = Vec::with_capacity(steps.len());
        while let Some(rest) = steps.get(affected.len()..).filter(|rest| !rest.is_empty()) {
            let index = affected.len();
            if let Some(cause) = self.request.reason().map(stop_cause) {
                return Err(self.ledger.interrupted(cause, self.roll_back()));
            }
            let together = if self.transactional { alike(rest) } else { 1 };
            let group = rest.get(..together).unwrap_or_default();
            if together > 1
                && self
                    .send_together(index, group)
                    .map_err(|error| self.failed(index, error))?
            {
                affected.extend(std::iter::repeat_n(Some(1), together));
                continue;
            }
            for (offset, step) in group.iter().enumerate() {
                let rows = self
                    .step(index + offset, step)
                    .map_err(|failure| self.failed(index + offset, failure))?;
                affected.push(Some(rows));
            }
        }
        if self.transactional {
            self.commit(steps.len())?;
        }
        Ok(WriteReport::new(affected))
    }

    // False when the server refused a row: it says neither which nor undoes those before it, so they are taken back
    // and go one by one.
    fn send_together(&self, index: usize, group: &[GuardedStatement]) -> Result<bool, StepFailure> {
        const MARK: &str = "SAVEPOINT tablepro_rows";
        const UNDO: &str = "ROLLBACK TO SAVEPOINT tablepro_rows";
        let rows: Vec<&Statement> = group.iter().map(|step| &step.statement).collect();
        let Some(first) = rows.first() else {
            return Ok(true);
        };
        self.session.run(MARK)?;
        self.ledger.statement_sending(index);
        match self.session.execute_many(first.sql(), &rows) {
            Ok(written) if usize::try_from(written) == Ok(group.len()) => {
                self.ledger.statement_confirmed(index + group.len() - 1);
                Ok(true)
            }
            Err(error) if ends_connection(&error) || error == DriverError::Cancelled => Err(error.into()),
            Ok(_) | Err(_) => {
                self.session.run(UNDO)?;
                Ok(false)
            }
        }
    }

    fn step(&self, index: usize, step: &GuardedStatement) -> Result<u64, StepFailure> {
        if let Some((probe, expected)) = step.guard.probe() {
            let actual = self.session.count(probe)?;
            if actual != expected {
                return Err(StepFailure::Guard { expected, actual });
            }
        }
        self.ledger.statement_sending(index);
        let actual = self.session.execute(&step.statement)?;
        if !self.transactional && StatementRole::of(step.statement.sql()) != StatementRole::Definition {
            self.save()?;
        }
        self.ledger.statement_confirmed(index);
        match step.guard {
            RowGuard::AffectedExactly(expected) if actual != expected => Err(StepFailure::Guard { expected, actual }),
            _ => Ok(actual),
        }
    }

    // The rows a structure change copies between two of its statements, which Oracle does not commit by itself.
    fn save(&self) -> Result<(), DriverError> {
        let gate = self.session.gate();
        if !gate.hold() {
            self.session.settle()?;
            return Err(DriverError::Cancelled);
        }
        let saved = self.session.commit();
        gate.allow();
        saved
    }

    // A break that lands in a COMMIT would leave its outcome unknown, so none is sent from here on.
    fn commit(&self, steps: usize) -> Result<(), DriverError> {
        if !self.session.gate().hold() || self.request.is_requested() {
            self.session.settle()?;
            let cause = self.request.reason().map_or(DriverError::Cancelled, stop_cause);
            return Err(self.ledger.interrupted(cause, self.roll_back()));
        }
        self.ledger.commit_sending(None);
        match self.session.commit() {
            Ok(()) => Ok(()),
            Err(error) if ends_connection(&error) => Err(error),
            // The server answered, a deferred constraint for one, so nothing was committed.
            Err(error) => {
                self.roll_back();
                Err(DriverError::RolledBack {
                    statement_index: steps,
                    source: Box::new(error),
                })
            }
        }
    }

    fn failed(&self, index: usize, failure: StepFailure) -> DriverError {
        match failure {
            StepFailure::Guard { expected, actual } => {
                self.ledger.guard_failed(index, expected, actual, self.roll_back())
            }
            StepFailure::Error(error) if ends_connection(&error) => {
                self.ledger.interrupted(error, SessionFate::Discarded)
            }
            StepFailure::Error(DriverError::Cancelled) => {
                let cause = self.request.reason().map_or(DriverError::Cancelled, stop_cause);
                // The server answered the break, so the statement it stopped left nothing behind.
                match self.transactional {
                    true => self.ledger.interrupted(cause, self.roll_back()),
                    false => self.ledger.failed(index, cause, self.roll_back()),
                }
            }
            StepFailure::Error(error) => self.ledger.failed(index, error, self.roll_back()),
        }
    }

    fn roll_back(&self) -> SessionFate {
        match self.session.roll_back() {
            Ok(()) => SessionFate::RolledBack,
            // No COMMIT was sent, so the transaction goes with the connection.
            Err(error) => {
                tracing::warn!(%error, "a rollback failed");
                SessionFate::Discarded
            }
        }
    }
}

// How many steps from the first write one row each with the same text, which an import's do.
fn alike(steps: &[GuardedStatement]) -> usize {
    let Some(first) = steps.first().filter(|step| inserts_one_row(step)) else {
        return 1;
    };
    steps
        .iter()
        .take(MAX_ROWS_TOGETHER)
        .take_while(|step| step.guard == RowGuard::None && step.statement.sql() == first.statement.sql())
        .count()
}

fn inserts_one_row(step: &GuardedStatement) -> bool {
    step.guard == RowGuard::None && !step.statement.params().is_empty() && step.statement.sql().starts_with("INSERT ")
}

pub(crate) fn stop_cause(reason: StopReason) -> DriverError {
    match reason {
        StopReason::Cancelled => DriverError::Cancelled,
        StopReason::DeadlineElapsed => DriverError::Timeout {
            phase: TimeoutPhase::Statement,
            server_cancelled: true,
        },
        StopReason::Shutdown => DriverError::ConnectionLost {
            during: LossPhase::Statement,
        },
    }
}
