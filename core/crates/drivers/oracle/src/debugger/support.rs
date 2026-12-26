use std::time::Duration;

use tablepro_core::DriverError;
use tablepro_core::debug::{DebugError, DebugFailure, DebugNotice, DebugResultValue, DebugServerSession, DebugStop};
use tokio::time::Instant;

use super::catalog::{SOURCE_SQL, assembled_source, cell};
use super::channel::{ChannelError, DebugChannel, Pieces, read_payload};
use super::dbms_statements;
use super::entry_point::EntryPoint;
use super::invocation::Report;
use super::notices::Notices;
use super::payload::Payload;
use super::routine_call::{CallResult, RoutineCall, answered_by_server};
use super::unit::{Unit, keyword};

// A stop answers within it. The apps close the transport 5 seconds after they asked, and nothing reaches the server
// through a tunnel after that.
pub(super) const STOP_BUDGET: Duration = Duration::from_secs(3);
// Kept back from the budget for the rollback and the detach that follow the end.
pub(super) const STOP_CLEANUP: Duration = Duration::from_millis(500);

// How many stops in a row may have nothing to show before the answers stop making sense.
pub(super) const SILENT_STOPS: usize = 1_000;

// How long the routine's call gets to return once the debugger saw it end, or lost it.
pub(super) const CALL_END_WAIT: Duration = Duration::from_secs(30);

// The target's own numbers, read before it is debugged. Any user may ask the package, V$SESSION takes a grant, and the
// SID alone is always there.
const IDENTITY_SQL: [&str; 3] = [
    "SELECT TO_CHAR(sys.dbms_debug_jdwp.current_session_id), TO_CHAR(sys.dbms_debug_jdwp.current_session_serial), \
        SYS_CONTEXT('USERENV', 'INSTANCE') FROM sys.dual",
    "SELECT TO_CHAR(sid), TO_CHAR(serial#), SYS_CONTEXT('USERENV', 'INSTANCE') FROM sys.v_$session \
        WHERE sid = SYS_CONTEXT('USERENV', 'SID')",
    "SELECT SYS_CONTEXT('USERENV', 'SID'), NULL, SYS_CONTEXT('USERENV', 'INSTANCE') FROM sys.dual",
];

// What the target names itself by, and the supervisor finds it with.
pub(super) fn debug_id() -> Result<String, DebugError> {
    let mut bytes = [0_u8; 16];
    aws_lc_rs::rand::fill(&mut bytes)
        .map_err(|error| DebugError::Driver(DriverError::Protocol(format!("no random bytes: {error}"))))?;
    let digits: String = bytes.iter().map(|byte| format!("{byte:02X}")).collect();
    Ok(format!("TP{digits}"))
}

pub(super) async fn session_identity(channel: &dyn DebugChannel) -> Option<DebugServerSession> {
    for sql in IDENTITY_SQL {
        if let Ok(rows) = channel.query(sql, &[]).await
            && let Some(identity) = rows.first().and_then(|row| identity_of(row))
        {
            return Some(identity);
        }
    }
    None
}

fn identity_of(row: &[Option<String>]) -> Option<DebugServerSession> {
    let number = |index| cell(row, index).and_then(|text| text.trim().parse::<i64>().ok());
    Some(session(number(0)?, number(1), number(2)))
}

// On RAC a SID and a SERIAL# name a session only within its instance.
pub(super) fn session(id: i64, serial: Option<i64>, instance: Option<i64>) -> DebugServerSession {
    let on = instance.map(|instance| format!(",@{instance}")).unwrap_or_default();
    DebugServerSession {
        id,
        serial,
        instance,
        end_statement: serial.map(|serial| format!("ALTER SYSTEM KILL SESSION '{id},{serial}{on}' IMMEDIATE")),
    }
}

pub(super) async fn source(channel: &dyn DebugChannel, unit: &Unit) -> Result<String, DebugError> {
    let binds = [unit.owner.clone(), unit.name.clone(), keyword(unit.kind).to_owned()];
    let rows = channel.query(SOURCE_SQL, &binds).await?;
    assembled_source(&rows).ok_or(DebugError::SourceUnavailable)
}

pub(super) async fn executable_lines(channel: &dyn DebugChannel, unit: &Unit) -> Result<Option<Vec<u32>>, DebugError> {
    let payload = read_payload(channel, &dbms_statements::line_map(unit), &[]).await?;
    dbms_statements::read_line_map(payload)
}

// Ends the target from the other session, in any state, and rolls its work back. A session that is busy is only marked,
// and ends at its next check. False without ALTER SYSTEM, or without a SERIAL# to name it by.
pub(super) async fn kill(identity: Option<&DebugServerSession>, channel: &dyn DebugChannel, deadline: Instant) -> bool {
    let Some(statement) = identity.and_then(|identity| identity.end_statement.as_deref()) else {
        return false;
    };
    match within(deadline, channel, channel.execute(statement, &[])).await {
        Some(Err(error)) => error.is_marked_for_kill(),
        Some(Ok(())) => true,
        None => false,
    }
}

// Kills the target, then waits what is left of the budget for its call to end.
pub(super) async fn end_running<T: Clone + Send + Sync + 'static>(
    call: &RoutineCall<T>,
    identity: Option<&DebugServerSession>,
    channel: &dyn DebugChannel,
    deadline: Instant,
) -> bool {
    kill(identity, channel, deadline).await;
    call.ends_on_server_within(deadline.saturating_duration_since(Instant::now()))
        .await
}

// A statement that would pass the deadline has its connection closed, which is what ends it.
pub(super) async fn within<T>(
    deadline: Instant,
    channel: &dyn DebugChannel,
    work: impl Future<Output = T>,
) -> Option<T> {
    if Instant::now() >= deadline {
        return None;
    }
    let done = tokio::time::timeout_at(deadline, work).await.ok();
    if done.is_none() {
        channel.close();
    }
    done
}

// The routine's result, with its work committed. Anything else is rolled back. `ended` is None while the call still
// runs: a ROLLBACK would then wait behind it without a limit.
pub(super) async fn conclude(
    ended: Option<CallResult<Pieces>>,
    entry_point: &EntryPoint,
    target: &dyn DebugChannel,
    identity: Option<DebugServerSession>,
    notices: &Notices,
) -> DebugStop {
    let Some(result) = ended else {
        return DebugStop::Failed(DebugFailure::StillRunning { session: identity });
    };
    let lost = |error: ChannelError| {
        DebugStop::Failed(DebugFailure::ConnectionLost {
            message: Some(error.message),
        })
    };
    let report = match &result {
        Ok(pieces) => Payload::from_pieces(pieces).and_then(Report::read).ok(),
        Err(_) => None,
    };
    for text in report.iter().flat_map(|report| report.lines.clone()) {
        notices.send(DebugNotice::ServerOutput { text });
    }
    if let Some(report) = &report
        && report.error.is_none()
    {
        return match target.execute("COMMIT", &[]).await {
            Ok(()) => DebugStop::Finished(outcome(report, entry_point)),
            Err(error) => lost(error),
        };
    }
    let _ = target.execute("ROLLBACK", &[]).await;
    let answered = answered_by_server(&result);
    match (report, result) {
        (Some(report), _) => DebugStop::Failed(DebugFailure::RoutineFailed {
            message: report.error.unwrap_or_default(),
        }),
        // Only the server's own error says the routine failed and rolled back.
        (None, Err(error)) if answered => DebugStop::Failed(DebugFailure::RoutineFailed { message: error.message }),
        (None, Err(error)) => lost(error),
        (None, Ok(_)) => DebugStop::Failed(DebugFailure::ConnectionLost { message: None }),
    }
}

fn outcome(report: &Report, entry_point: &EntryPoint) -> Vec<DebugResultValue> {
    let result = entry_point
        .result
        .iter()
        .map(|result| (&entry_point.entry.subprogram, result));
    let parameters = entry_point
        .parameters
        .iter()
        .map(|parameter| (&parameter.name, parameter));
    let described: Vec<_> = result.chain(parameters).collect();
    report
        .outputs
        .iter()
        .map(|(name, value)| DebugResultValue {
            name: name.clone(),
            type_name: described
                .iter()
                .find(|(described, _)| *described == name)
                .map(|(_, parameter)| parameter.shown_type())
                .unwrap_or_default(),
            value: value.clone(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use tablepro_core::debug::DebugUnitKind;

    use super::*;
    use crate::debugger::scripted_channel::{ScriptedChannel, lost_connection, server_error};
    use crate::debugger::unit::Entry;

    // ORA-00028 is how the call of a killed target fails.
    #[test]
    fn only_the_servers_answer_proves_the_call_ended() {
        let killed = server_error(28, "ORA-00028: your session has been killed");
        assert!(answered_by_server::<Pieces>(&Ok(Vec::new())));
        assert!(answered_by_server::<Pieces>(&Err(killed)));
        assert!(!answered_by_server::<Pieces>(&Err(lost_connection())));
    }

    // The kill can wait one poll of the supervisor. That and the cleanup still leave time to see the end.
    #[test]
    fn the_supervisors_poll_fits_inside_the_budget() {
        assert!(dbms_statements::SUPERVISOR_TIMEOUT + STOP_CLEANUP < STOP_BUDGET);
    }

    #[tokio::test]
    async fn a_dropped_call_is_a_lost_connection_and_a_server_error_the_routines() {
        let entry_point = EntryPoint {
            entry: Entry {
                unit: Unit::new("PROBE", "RUN_CALC", DebugUnitKind::Procedure),
                subprogram: "RUN_CALC".to_owned(),
                subprogram_id: 1,
            },
            parameters: Vec::new(),
            result: None,
        };
        let concluded = async |error: ChannelError| {
            let target = ScriptedChannel::silent();
            conclude(Some(Err(error)), &entry_point, &target, None, &Notices::new(Vec::new())).await
        };

        assert!(matches!(
            concluded(lost_connection()).await,
            DebugStop::Failed(DebugFailure::ConnectionLost { .. })
        ));
        assert_eq!(
            concluded(server_error(1_476, "ORA-01476: divisor is equal to zero")).await,
            DebugStop::Failed(DebugFailure::RoutineFailed {
                message: "ORA-01476: divisor is equal to zero".to_owned()
            })
        );
    }

    #[test]
    fn a_session_is_named_for_the_statement_that_ends_it() {
        let row = |cells: [Option<&str>; 3]| identity_of(&cells.map(|cell| cell.map(str::to_owned)));

        let known = row([Some("213"), Some("28648"), Some("2")]).unwrap();
        assert_eq!((known.id, known.serial, known.instance), (213, Some(28_648), Some(2)));
        assert_eq!(
            known.end_statement.as_deref(),
            Some("ALTER SYSTEM KILL SESSION '213,28648,@2' IMMEDIATE")
        );
        assert_eq!(
            session(213, Some(28_648), None).end_statement.as_deref(),
            Some("ALTER SYSTEM KILL SESSION '213,28648' IMMEDIATE")
        );
        assert_eq!(row([Some("213"), None, Some("1")]), Some(session(213, None, Some(1))));
        assert_eq!(session(213, None, Some(1)).end_statement, None);
        assert_eq!(row([None, None, Some("1")]), None);
    }
}
