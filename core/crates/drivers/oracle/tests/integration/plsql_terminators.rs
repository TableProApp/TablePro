use tablepro_core::sql_syntax::SqlGrammar;
use tablepro_core::sql_syntax::script::{LexicalSettings, ScriptPlan};
use tablepro_core::{Connection, WriteKind};

use crate::support::{apply, connect, rows, setup, start, text};

// Which form the server takes: with the last `;`, without it, or both.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Takes {
    Ended,
    Bare,
    Either,
    // Either from 23 on, and before that the bare one.
    BareUntil23,
}

use Takes::{Bare, BareUntil23, Either, Ended};

// The name and kind of what a statement makes.
type Made = Option<(&'static str, &'static str)>;

// Each without its last `;`.
const STATEMENTS: &[(&str, Made, Takes)] = &[
    (
        "CREATE OR REPLACE PROCEDURE ends_p IS v NUMBER; BEGIN v := 1; END",
        Some(("ENDS_P", "PROCEDURE")),
        Ended,
    ),
    (
        "CREATE OR REPLACE FUNCTION ends_f RETURN NUMBER IS BEGIN RETURN 1; END",
        Some(("ENDS_F", "FUNCTION")),
        Ended,
    ),
    (
        "CREATE OR REPLACE PACKAGE ends_k AS PROCEDURE a; END ends_k",
        Some(("ENDS_K", "PACKAGE")),
        Ended,
    ),
    (
        "CREATE OR REPLACE PACKAGE BODY ends_k AS PROCEDURE a IS BEGIN NULL; END a; END ends_k",
        Some(("ENDS_K", "PACKAGE BODY")),
        Ended,
    ),
    (
        "CREATE OR REPLACE TYPE ends_t AS OBJECT (a NUMBER, MEMBER FUNCTION b RETURN NUMBER)",
        Some(("ENDS_T", "TYPE")),
        Either,
    ),
    (
        "CREATE OR REPLACE TYPE BODY ends_t AS MEMBER FUNCTION b RETURN NUMBER IS BEGIN RETURN a; END; END",
        Some(("ENDS_T", "TYPE BODY")),
        Ended,
    ),
    (
        "CREATE OR REPLACE TRIGGER ends_r BEFORE INSERT ON ends FOR EACH ROW BEGIN :NEW.a := 1; END",
        Some(("ENDS_R", "TRIGGER")),
        Ended,
    ),
    (
        "CREATE OR REPLACE TRIGGER ends_compound FOR INSERT ON ends COMPOUND TRIGGER \
         BEFORE STATEMENT IS BEGIN NULL; END BEFORE STATEMENT; END ends_compound",
        Some(("ENDS_COMPOUND", "TRIGGER")),
        Ended,
    ),
    (
        "CREATE OR REPLACE TRIGGER ends_call BEFORE INSERT ON ends FOR EACH ROW CALL ends_log(:NEW.a)",
        Some(("ENDS_CALL", "TRIGGER")),
        Bare,
    ),
    (
        "CREATE OR REPLACE VIEW ends_v AS SELECT a FROM ends",
        Some(("ENDS_V", "VIEW")),
        BareUntil23,
    ),
    ("BEGIN NULL; END", None, Ended),
    ("DECLARE v NUMBER; BEGIN v := 1; END", None, Ended),
    ("<<outer>> BEGIN NULL; END", None, Ended),
    ("CALL ends_log(1)", None, BareUntil23),
    ("UPDATE ends SET a = 1", None, BareUntil23),
];

// Sent as it stands, past what splits a script.
async fn works(connection: &dyn Connection, sql: &str, object: Made) -> bool {
    if apply(connection, WriteKind::SchemaChanges, &[sql]).await.is_err() {
        return false;
    }
    let Some((name, kind)) = object else { return true };
    let status = format!("SELECT status FROM user_objects WHERE object_name = '{name}' AND object_type = '{kind}'");
    rows(connection, &status)
        .await
        .iter()
        .any(|row| text(&row[0]) == "VALID")
}

fn split(script: &str) -> Vec<String> {
    let grammar = SqlGrammar::Oracle;
    ScriptPlan::build(script, grammar, LexicalSettings::default_for(grammar))
        .batches()
        .iter()
        .map(|batch| script[batch.range.clone()].to_owned())
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_script_sends_the_last_semicolon_where_the_server_needs_it() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let connection = connection.as_ref();
    let major = fixture.version().major();
    setup(
        connection,
        &[
            "CREATE TABLE ends (a NUMBER)",
            "CREATE PROCEDURE ends_log(p NUMBER) IS BEGIN NULL; END;",
        ],
    )
    .await;

    let mut wrong = Vec::new();
    for (sql, object, takes) in STATEMENTS {
        let ended = format!("{sql};");
        let bare_works = works(connection, sql, *object).await;
        let ended_works = works(connection, &ended, *object).await;
        let measured = match (ended_works, bare_works) {
            (true, true) => Some(Either),
            (true, false) => Some(Ended),
            (false, true) => Some(Bare),
            (false, false) => None,
        };
        let sent = split(&format!("{ended}\n/\nSELECT 1 FROM dual;"));
        let sent_works = if sent[0] == ended { ended_works } else { bare_works };
        let expected = match takes {
            BareUntil23 if major >= 23 => Either,
            BareUntil23 => Bare,
            takes => *takes,
        };
        if measured != Some(expected) || sent.len() != 2 || !sent_works {
            wrong.push((*sql, measured, sent));
        }
        // What the next statement depends on is whole again.
        if !bare_works || !ended_works {
            works(connection, if ended_works { &ended } else { sql }, *object).await;
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    assert!(
        !works(connection, "BEGIN NULL; END;\n/", None).await,
        "the server takes a slash line"
    );
    assert_eq!(split("BEGIN NULL; END;\n/"), ["BEGIN NULL; END;"]);
}
