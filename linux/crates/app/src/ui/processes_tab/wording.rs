//! What the Server Processes tab says about sessions and the actions on
//! them.

use tablepro_core::admin::{LockWait, ProcessAction, ProcessActivity, ProcessColumn, ServerProcess};
use tablepro_session::Session;
use tablepro_session::processes::ProcessError;

use super::{Awaited, Refusal, cell_text, column_title, query_snippet};
use crate::i18n::{gettext, gettext_f, ngettext_f};
use crate::ui::error_text::process_error_message;
use crate::ui::write_confirmation::{WriteConfirmation, with_hidden_characters_shown};

/// The characters of the session's own statement the question shows. The
/// list has more of it.
const STATEMENT_SHOWN: usize = 200;

pub(super) fn count(sessions: usize, read_only: bool) -> String {
    let n = sessions.to_string();
    let args = [("n", n.as_str())];
    match read_only {
        true => ngettext_f(
            "{n} session, read-only connection",
            "{n} sessions, read-only connection",
            sessions,
            &args,
        ),
        false => ngettext_f("{n} session", "{n} sessions", sessions, &args),
    }
}

pub(super) fn lock_count(waits: u32) -> String {
    ngettext_f("{n} lock wait", "{n} lock waits", waits, &[("n", &waits.to_string())])
}

/// The largest unit that fits, since the label shares its line.
pub(super) fn uptime(seconds: u64) -> String {
    let counted = |n: u64| (n, n.to_string());
    match seconds {
        0..60 => gettext("Up less than a minute"),
        60..3_600 => {
            let (n, text) = counted(seconds / 60);
            ngettext_f("Up {n} minute", "Up {n} minutes", n, &[("n", &text)])
        }
        3_600..86_400 => {
            let (n, text) = counted(seconds / 3_600);
            ngettext_f("Up {n} hour", "Up {n} hours", n, &[("n", &text)])
        }
        _ => {
            let (n, text) = counted(seconds / 86_400);
            ngettext_f("Up {n} day", "Up {n} days", n, &[("n", &text)])
        }
    }
}

/// The product and its release, as the server names them.
pub(super) fn server(session: &Session) -> String {
    let Some(info) = session.server_info() else {
        return String::new();
    };
    format!("{} {}", info.product, info.release).trim().to_owned()
}

/// A row for a screen reader, such as “Session 101, app, active”.
pub(super) fn row_name(process: &ServerProcess) -> String {
    let mut parts = vec![gettext_f("Session {id}", &[("id", &process.id.to_string())])];
    parts.extend(process.user.clone());
    parts.extend(process.state.clone());
    parts.join(", ")
}

/// A waiting session for a screen reader, such as “Session 101, blocked by 42, orders”.
pub(super) fn lock_row_name(wait: &LockWait) -> String {
    let mut parts = vec![gettext_f("Session {id}", &[("id", &wait.id.to_string())])];
    if !wait.blocked_by.is_empty() {
        parts.push(gettext_f("blocked by {ids}", &[("ids", &blockers(&wait.blocked_by))]));
    }
    parts.extend(wait.relation.clone());
    parts.join(", ")
}

/// A prepared transaction has no session, so the server gives it the id 0.
pub(super) fn blockers(ids: &[i64]) -> String {
    let named = ids.iter().map(|id| match id {
        0 => gettext("prepared transaction"),
        id => id.to_string(),
    });
    named.collect::<Vec<_>>().join(", ")
}

pub(super) fn prepared_transaction() -> String {
    gettext("A prepared transaction has no session to terminate. Commit it or roll it back by its name.")
}

pub(super) fn refusal(refusal: Refusal) -> String {
    match refusal {
        Refusal::ReadOnly => gettext("This connection is read-only."),
        Refusal::NothingSelected => gettext("Select a session first."),
        Refusal::NoStatement => gettext("This session runs no statement."),
        Refusal::Unidentified => {
            gettext("The server doesn’t say enough about this session to tell it from a later one with the same ID.")
        }
    }
}

/// The server lists sessions and keeps back what they do. Only PostgreSQL has a role that shows them.
pub(super) fn hidden_details(postgres: bool) -> String {
    match postgres {
        true => gettext("This login can’t see what other accounts’ sessions do. The pg_read_all_stats role lets it."),
        false => gettext("This login can’t see what other accounts’ sessions do."),
    }
}

/// The question before `statement` runs. Whose session it is comes from
/// other programs, so a character that hides or reorders text shows as
/// its code.
pub(super) fn question(
    connection: &str,
    action: ProcessAction,
    process: &ServerProcess,
    statement: &str,
) -> WriteConfirmation {
    let id = process.id.to_string();
    let args = [("connection", connection), ("id", id.as_str())];
    let (heading, effect, proceed, destructive) = match action {
        ProcessAction::Cancel => (
            gettext_f("Stop the Query of Session {id}?", &args),
            gettext_f("The session on “{connection}” stays open.", &args),
            gettext("Stop _Query"),
            false,
        ),
        ProcessAction::Terminate => (
            gettext_f("Terminate Session {id}?", &args),
            gettext_f(
                "Its connection to “{connection}” closes, and the server rolls back its open transaction. This can’t be undone.",
                &args,
            ),
            gettext("Terminate _Session"),
            true,
        ),
    };
    let mut lines = vec![effect];
    for column in [
        ProcessColumn::User,
        ProcessColumn::Database,
        ProcessColumn::Client,
        ProcessColumn::Application,
    ] {
        lines.extend(detail(column_title(column), &cell_text(process, column)));
    }
    let ran_last = matches!(
        process.activity,
        ProcessActivity::Idle | ProcessActivity::IdleInTransaction
    );
    let title = match ran_last {
        true => gettext("Last query"),
        false => column_title(ProcessColumn::Query),
    };
    lines.extend(detail(title, &shortened(process.query.as_deref().unwrap_or_default())));
    WriteConfirmation {
        heading,
        body: lines.join("\n"),
        sql: statement.to_owned(),
        proceed,
        destructive,
    }
}

fn detail(title: String, value: &str) -> Option<String> {
    let value = with_hidden_characters_shown(&query_snippet(value));
    (!value.is_empty()).then(|| gettext_f("{title}: {value}", &[("title", &title), ("value", &value)]))
}

fn shortened(statement: &str) -> String {
    let line = query_snippet(statement);
    match line.char_indices().nth(STATEMENT_SHOWN) {
        Some((end, _)) => format!("{}…", &line[..end]),
        None => line,
    }
}

/// A list came back without the session, or without its statement.
pub(super) fn over(awaited: &Awaited) -> String {
    let id = awaited.process.id.to_string();
    match awaited.action {
        ProcessAction::Cancel => gettext_f("The query of session {id} has stopped.", &[("id", &id)]),
        ProcessAction::Terminate => gettext_f("Session {id} has ended.", &[("id", &id)]),
    }
}

/// The server took the order, and its list still shows the session or its
/// statement.
pub(super) fn not_over_yet(awaited: &Awaited) -> String {
    let id = awaited.process.id.to_string();
    match awaited.action {
        ProcessAction::Cancel => gettext_f(
            "The server is still stopping the query of session {id}.",
            &[("id", &id)],
        ),
        ProcessAction::Terminate => gettext_f("The server is still ending session {id}.", &[("id", &id)]),
    }
}

/// The session had ended or moved on by the time the action reached it.
pub(super) fn too_late(action: ProcessAction, id: i64) -> String {
    let id = id.to_string();
    match action {
        ProcessAction::Cancel => gettext_f("The query of session {id} had already finished.", &[("id", &id)]),
        ProcessAction::Terminate => gettext_f("Session {id} had already ended.", &[("id", &id)]),
    }
}

/// The heading and body for an action that did not run or that the server
/// refused.
pub(super) fn failed(action: ProcessAction, id: i64, error: &ProcessError) -> (String, String) {
    let id = id.to_string();
    let heading = match action {
        ProcessAction::Cancel => gettext_f("Could Not Stop the Query of Session {id}", &[("id", &id)]),
        ProcessAction::Terminate => gettext_f("Could Not Terminate Session {id}", &[("id", &id)]),
    };
    (heading, process_error_message(error))
}

/// The heading and body for an action that was sent and never answered.
pub(super) fn unanswered(action: ProcessAction, id: i64, error: &ProcessError) -> (String, String) {
    let id = id.to_string();
    let doubt = match action {
        ProcessAction::Cancel => gettext_f(
            "Check the list to see whether session {id} still runs it.",
            &[("id", &id)],
        ),
        ProcessAction::Terminate => gettext_f("Check the list to see whether session {id} ended.", &[("id", &id)]),
    };
    let heading = match action {
        ProcessAction::Cancel => gettext_f("No Answer About the Query of Session {id}", &[("id", &id)]),
        ProcessAction::Terminate => gettext_f("No Answer About Session {id}", &[("id", &id)]),
    };
    (heading, format!("{} {doubt}", process_error_message(error)))
}
