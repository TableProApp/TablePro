use std::time::SystemTime;

use tablepro_session::ConnectionMetadata;
use tablepro_storage::query_history::{NewEntry, Outcome, RunDetails, RunSource};

use super::run_log::{RunLog, TimeLimit};

/// The history line for one press of Run: the SQL that was sent, which
/// is the selection when there was one, the database it went to, and
/// how the run ended.
pub fn history_entry(
    query: String,
    metadata: &ConnectionMetadata,
    executed_at: SystemTime,
    log: &RunLog,
    database: Option<String>,
    source: RunSource,
) -> NewEntry {
    let outcome = if let Some(message) = log.first_failure() {
        Outcome::Error(message.to_owned())
    } else if let Some(limit) = log.timed_out() {
        Outcome::Error(timed_out_text(limit))
    } else if log.was_stopped() {
        Outcome::Cancelled
    } else {
        Outcome::Success
    };
    let duration_us = SystemTime::now()
        .duration_since(executed_at)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_micros()).ok());
    NewEntry {
        record_id: uuid::Uuid::new_v4(),
        query,
        driver_id: metadata.driver_id.clone(),
        connection_id: metadata.id,
        connection_name: metadata.name.clone(),
        executed_at,
        duration_us,
        rows_affected: log.rows_for_history(),
        outcome,
        details: RunDetails {
            database,
            source: Some(source),
            ..RunDetails::default()
        },
    }
}

fn timed_out_text(limit: TimeLimit) -> String {
    match limit {
        TimeLimit::Connection => crate::i18n::gettext("The statement ran past this connection’s Custom Query Timeout."),
        TimeLimit::Preferences => crate::i18n::gettext("The statement ran past the query timeout in Preferences."),
        TimeLimit::Other => crate::i18n::gettext("The statement ran past its time limit."),
    }
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::super::run_log::{BatchReport, EntryKind, RunEvent, Verdict};
    use super::*;

    fn metadata() -> ConnectionMetadata {
        ConnectionMetadata {
            id: Uuid::new_v4(),
            name: "Prod".to_owned(),
            driver_id: "postgres".to_owned(),
        }
    }

    fn log_of(entries: Vec<EntryKind>, verdict: Verdict) -> RunLog {
        let mut log = RunLog::new(vec![tablepro_core::UserSql::new("SELECT 2")], Vec::new());
        log.apply(RunEvent::Batch(BatchReport {
            batch: 0,
            entries,
            verdict,
            transaction: None,
            lost: false,
            elapsed_ms: 1,
        }));
        log.apply(RunEvent::Finished);
        log
    }

    #[test]
    fn history_records_executed_selection() {
        let log = log_of(vec![EntryKind::Command { rows_affected: Some(3) }], Verdict::Completed);
        let metadata = metadata();

        let entry = history_entry(
            "SELECT 2".to_owned(),
            &metadata,
            SystemTime::now(),
            &log,
            None,
            RunSource::Editor,
        );

        assert_eq!(entry.query, "SELECT 2");
        assert_eq!(entry.connection_id, metadata.id);
        assert_eq!(entry.rows_affected, Some(3));
        assert_eq!(entry.outcome, Outcome::Success);
    }

    // A synced run shows another device where it went. A file, or a login that named no database, has none.
    #[test]
    fn history_records_the_database_the_run_went_to() {
        let log = log_of(vec![EntryKind::Command { rows_affected: Some(1) }], Verdict::Completed);
        let metadata = metadata();

        let moved = history_entry(
            "SELECT 1".to_owned(),
            &metadata,
            SystemTime::now(),
            &log,
            Some("analytics".to_owned()),
            RunSource::Editor,
        );
        let file = history_entry(
            "SELECT 1".to_owned(),
            &metadata,
            SystemTime::now(),
            &log,
            None,
            RunSource::Editor,
        );
        let explained = history_entry(
            "SELECT 1".to_owned(),
            &metadata,
            SystemTime::now(),
            &log,
            None,
            RunSource::Explain,
        );

        assert_eq!(moved.details.database.as_deref(), Some("analytics"));
        assert_eq!(moved.details.source, Some(RunSource::Editor));
        assert_eq!(file.details.database, None);
        assert_eq!(explained.details.source, Some(RunSource::Explain));
    }

    #[test]
    fn a_timeout_is_remembered_with_the_limit_it_ran_past() {
        let remembered = |limit| {
            let log = log_of(
                vec![EntryKind::TimedOut {
                    limit,
                    server_cancelled: true,
                }],
                Verdict::Stopped,
            );
            history_entry(
                String::new(),
                &metadata(),
                SystemTime::now(),
                &log,
                None,
                RunSource::Editor,
            )
            .outcome
        };

        for (limit, text) in [
            (
                TimeLimit::Connection,
                "The statement ran past this connection’s Custom Query Timeout.",
            ),
            (
                TimeLimit::Preferences,
                "The statement ran past the query timeout in Preferences.",
            ),
            (TimeLimit::Other, "The statement ran past its time limit."),
        ] {
            assert_eq!(remembered(limit), Outcome::Error(text.to_owned()));
        }
    }

    #[test]
    fn a_failure_or_a_stop_is_what_history_remembers() {
        let failed = log_of(
            vec![EntryKind::Failed {
                message: "boom".to_owned(),
                error_char: None,
                file_access_off: false,
            }],
            Verdict::Failed,
        );
        let stopped = log_of(vec![EntryKind::Cancelled], Verdict::Stopped);

        let metadata = metadata();
        assert_eq!(
            history_entry(
                String::new(),
                &metadata,
                SystemTime::now(),
                &failed,
                None,
                RunSource::Editor
            )
            .outcome,
            Outcome::Error("boom".to_owned())
        );
        assert_eq!(
            history_entry(
                String::new(),
                &metadata,
                SystemTime::now(),
                &stopped,
                None,
                RunSource::Editor
            )
            .outcome,
            Outcome::Cancelled
        );
        let mut never_sent = RunLog::new(vec![tablepro_core::UserSql::new("SELECT 2")], Vec::new());
        never_sent.apply(RunEvent::Finished);
        assert_eq!(
            history_entry(
                String::new(),
                &metadata,
                SystemTime::now(),
                &never_sent,
                None,
                RunSource::Editor
            )
            .outcome,
            Outcome::Cancelled,
            "a run stopped before it began is remembered as a success"
        );
    }
}
