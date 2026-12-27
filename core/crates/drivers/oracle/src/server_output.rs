use oracledb::DB_TYPE_VARCHAR;
use tablepro_core::{CompiledUnitName, DriverError, ResultEvent, ServerNotice};

use crate::errors::{ends_connection, map_error};
use crate::session::{Events, Session};
use crate::session_state::{CURRENT_SCHEMA, current_schema};
use crate::statement_role::CompiledUnit;

// In a block, `sys` is first a package of that name in the session's schema, whose code would run as the reader. SQL
// takes it for the schema.
pub(crate) const ENABLE_SQL: &str = "CALL sys.DBMS_OUTPUT.ENABLE(NULL)";

const FIRST_WITH_LONG_CALLS: u32 = 12;

// Sets the statement that brings the next printed line. A call of 11.2 brings none over 4,000 bytes, so there a block of
// its own asks, once the server says that `sys` in a block is the schema.
pub(crate) fn choose_get_line(major: u32, statement: &str) -> String {
    let call = format!("{statement} := 'CALL sys.DBMS_OUTPUT.GET_LINE(:1, :2)';");
    if major >= FIRST_WITH_LONG_CALLS {
        return call;
    }
    format!(
        "{call} \
        DECLARE a VARCHAR2(200); b VARCHAR2(200); c VARCHAR2(200); d VARCHAR2(200); e NUMBER; g NUMBER; BEGIN \
            EXECUTE IMMEDIATE 'CALL sys.DBMS_UTILITY.NAME_RESOLVE(''sys.DBMS_OUTPUT'', 1, :1, :2, :3, :4, :5, :6)' \
                USING OUT a, OUT b, OUT c, OUT d, OUT e, OUT g; \
            IF a = 'SYS' AND b = 'DBMS_OUTPUT' AND c IS NULL AND d IS NULL THEN \
                {statement} := 'BEGIN sys.DBMS_OUTPUT.GET_LINE(:1, :2); END;'; \
            END IF; \
            EXCEPTION WHEN OTHERS THEN IF SQLCODE = -1013 THEN RAISE; END IF; \
        END;"
    )
}

// Into a VARCHAR2(32767) and an INTEGER that is 0 when there was a line.
pub(crate) fn get_line(statement: &str, line: &str, status: &str) -> String {
    format!("EXECUTE IMMEDIATE {statement} USING OUT {line}, OUT {status}")
}

const TRANSACTION_SQL: &str = "SELECT sys.DBMS_TRANSACTION.LOCAL_TRANSACTION_ID FROM sys.dual";

// What the server says of the session after a run. None for what the login may not ask.
#[derive(Debug, Default)]
pub(crate) struct Settled {
    pub(crate) in_transaction: Option<bool>,
    pub(crate) schema: Option<String>,
}

// A text bind returns at most 4,000 characters, and a VARCHAR2 may hold 32,767.
const PIECE: usize = 4_000;
const PIECES: usize = 9;

fn pieces(variable: &str, first_bind: usize) -> String {
    (0..PIECES)
        .map(|piece| {
            format!(
                ":{} := SUBSTR({variable}, {}, {PIECE}); ",
                first_bind + piece,
                piece * PIECE + 1
            )
        })
        .collect()
}

// One line may fill a VARCHAR2 too: the line that no longer fits goes on its own.
// The transaction comes first: a login that may not ask still has its lines.
fn read_sql(transaction_sql: &str, major: u32) -> String {
    let (choose, get_line) = (choose_get_line(major, "r"), get_line("r", "l", "s"));
    let (lines, line) = (pieces("o", 1), pieces("l", PIECES + 1));
    let (more, open, schema) = (2 * PIECES + 1, 2 * PIECES + 2, 2 * PIECES + 3);
    format!(
        "DECLARE l VARCHAR2(32767); o VARCHAR2(32767); s INTEGER; f VARCHAR2(1); t VARCHAR2(200); \
            r VARCHAR2(200); BEGIN \
            EXECUTE IMMEDIATE '{transaction_sql}' INTO t; \
            {choose} \
            LOOP \
                {get_line}; \
                EXIT WHEN s <> 0; \
                IF NVL(LENGTHB(o), 0) + NVL(LENGTHB(l), 0) > 32000 THEN f := 'Y'; EXIT; END IF; \
                o := o || l || CHR(10); \
            END LOOP; \
            {lines}{line}:{more} := f; :{open} := t; :{schema} := {CURRENT_SCHEMA}; \
        END;"
    )
}

const COMPILE_ERRORS_SQL: &str = "SELECT line, position, text, attribute FROM sys.all_errors \
    WHERE owner = NVL(:1, SYS_CONTEXT('USERENV', 'CURRENT_SCHEMA')) AND name = :2 AND type = :3 \
    ORDER BY sequence";

const MAX_NOTICES: u64 = 10_000;

// Counts what one run printed, and stops keeping it at the limit.
#[derive(Debug, Default)]
pub(crate) struct Notices {
    sent: u64,
    limit_reported: bool,
}

impl Notices {
    fn send(&mut self, severity: &str, message: String, unit: Option<&CompiledUnitName>, events: &Events) {
        if self.sent < MAX_NOTICES {
            self.sent += 1;
            events.send(ResultEvent::Notice(ServerNotice {
                severity: severity.to_owned(),
                message,
                code: None,
                unit: unit.cloned(),
            }));
        } else {
            self.report_limit(events);
        }
    }

    // Lines read together are one notice, and each still counts towards the limit.
    fn print(&mut self, lines: &str, events: &Events) {
        let room = usize::try_from(MAX_NOTICES.saturating_sub(self.sent)).unwrap_or(usize::MAX);
        let kept: Vec<&str> = lines.split_terminator('\n').take(room).collect();
        if !kept.is_empty() {
            self.send("NOTICE", kept.join("\n"), None, events);
            self.sent += kept.len() as u64 - 1;
        }
        if lines.split_terminator('\n').nth(room).is_some() {
            self.report_limit(events);
        }
    }

    fn report_limit(&mut self, events: &Events) {
        if !self.limit_reported {
            self.limit_reported = true;
            events.send(ResultEvent::NoticeLimitReached { retained: self.sent });
        }
    }

    // What DBMS_OUTPUT holds, and how the session stands. A login may have lost either package, and the one it still has
    // counts.
    pub(crate) fn collect(&mut self, session: &Session<'_>, events: &Events) -> Result<Settled, DriverError> {
        let major = session.version()?.major;
        if let Some(settled) = self.read(session, events, &read_sql(TRANSACTION_SQL, major))? {
            return Ok(settled);
        }
        self.read(session, events, &read_sql("SELECT NULL FROM sys.dual", major))?;
        Ok(Settled {
            in_transaction: holds_transaction(session)?,
            schema: current_schema(session)?,
        })
    }

    // None when the login may not run it.
    fn read(&mut self, session: &Session<'_>, events: &Events, sql: &str) -> Result<Option<Settled>, DriverError> {
        loop {
            let binds: [&dyn oracledb::ToDbValue; 2 * PIECES + 3] = [&DB_TYPE_VARCHAR; 2 * PIECES + 3];
            let mut done = match session.client().execute(sql, &binds).map_err(|error| map_error(&error)) {
                Ok(done) => done,
                Err(DriverError::Cancelled) => {
                    session.gate().answered();
                    return Err(DriverError::Cancelled);
                }
                Err(error) if ends_connection(&error) => return Err(error),
                Err(error) => {
                    tracing::debug!(%error, "the printed output could not be read");
                    return Ok(None);
                }
            };
            let row = done.out_bind_data();
            let text = |index: usize| row.get::<Option<String>>(index).map_err(|error| map_error(&error));
            let joined = |first: usize| {
                (first..first + PIECES)
                    .map(|index| Ok(text(index)?.unwrap_or_default()))
                    .collect::<Result<String, DriverError>>()
            };
            let (lines, line) = (joined(0)?, joined(PIECES)?);
            let (more, transaction) = (text(2 * PIECES)?, text(2 * PIECES + 1)?);
            self.print(&lines, events);
            // An empty line is NULL too, so the line alone does not say whether there was one.
            match more {
                Some(_) => self.send("NOTICE", line, None, events),
                None => {
                    return Ok(Some(Settled {
                        in_transaction: Some(transaction.is_some()),
                        schema: text(2 * PIECES + 2)?,
                    }));
                }
            }
        }
    }

    // The server stores a unit that does not compile and only warns, so the reasons are read back.
    pub(crate) fn compile_errors(
        &mut self,
        session: &Session<'_>,
        sql: &str,
        events: &Events,
    ) -> Result<(), DriverError> {
        let Some(unit) = CompiledUnit::of(sql) else {
            return Ok(());
        };
        let rows = session.rows(
            COMPILE_ERRORS_SQL,
            &[
                Box::new(unit.schema.clone().unwrap_or_default()),
                Box::new(unit.name.clone()),
                Box::new(unit.kind.clone()),
            ],
        )?;
        let unit = CompiledUnitName {
            schema: unit.schema,
            name: unit.name,
            kind: unit.kind,
        };
        let reasons: Vec<(&str, String)> = rows
            .iter()
            .map(|row| {
                let cells = crate::catalog::Cells::new(row, "ALL_ERRORS");
                let (line, position) = (cells.int(0).unwrap_or_default(), cells.int(1).unwrap_or_default());
                let severity = match cells.text(3).as_deref() {
                    Some("WARNING") => "WARNING",
                    _ => "ERROR",
                };
                let message = format!("{line}:{position} {}", cells.text(2).unwrap_or_default());
                (severity, message)
            })
            .collect();
        // The crate keeps the last warning after the statement that raised it, and only a unit with errors raises one.
        if reasons.iter().any(|(severity, _)| *severity == "ERROR")
            && let Some(warning) = session.client().last_warning().map_err(|error| map_error(&error))?
        {
            self.send("WARNING", warning, Some(&unit), events);
        }
        for (severity, message) in reasons {
            self.send(severity, message, Some(&unit), events);
        }
        Ok(())
    }
}

// None for a login that may not ask.
pub(crate) fn holds_transaction(session: &Session<'_>) -> Result<Option<bool>, DriverError> {
    match session.rows(TRANSACTION_SQL, &[]) {
        Ok(rows) => Ok(Some(
            rows.first().and_then(|row| row.first()).is_some_and(|id| !id.is_null()),
        )),
        Err(error) if ends_connection(&error) || error == DriverError::Cancelled => Err(error),
        Err(_) => Ok(None),
    }
}

// A login without the package still runs its SQL, only without the output.
pub(crate) fn enable(session: &Session<'_>) -> Result<(), DriverError> {
    match session.run(ENABLE_SQL) {
        Err(error) if ends_connection(&error) => Err(error),
        _ => Ok(()),
    }
}
