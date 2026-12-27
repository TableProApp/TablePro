use std::collections::BTreeSet;

use oracledb::DB_TYPE_VARCHAR;
use tablepro_core::meta::TableRef;
use tablepro_core::{DriverError, SessionHeldState};

use crate::catalog::Cells;
use crate::catalog::dictionary_sql;
use crate::dialect::{quote, string_literal};
use crate::errors::map_error;
use crate::session::Session;
use crate::statement_role::{StatementRole, declares_code, names};

pub(crate) const CURRENT_SCHEMA: &str = "SYS_CONTEXT('USERENV', 'CURRENT_SCHEMA')";

const ORACLES_OWN: &str = "(SELECT username FROM {users} WHERE oracle_maintained = 'Y')";

const FIRST_WITH_PRIVATE_TABLES: u32 = 18;

// 23ai ends the duration with a zero byte.
const PRIVATE_TABLES_SQL: &str = "SELECT owner, table_name FROM sys.user_private_temp_tables \
    WHERE duration LIKE 'SESSION%' ORDER BY owner, table_name";

// One IN list takes 1,000.
const MAX_NAMES: usize = 1_000;

pub(crate) fn current_schema(session: &Session<'_>) -> Result<Option<String>, DriverError> {
    let rows = session.rows(&format!("SELECT {CURRENT_SCHEMA} FROM sys.dual"), &[])?;
    Ok(rows.first().and_then(|row| Cells::new(row, "USERENV").text(0)))
}

pub(crate) fn use_schema(session: &Session<'_>, schema: &str) -> Result<(), DriverError> {
    session
        .run(&format!("ALTER SESSION SET CURRENT_SCHEMA = {}", quote(schema)))
        .map(drop)
}

// What the session ran, as far as a connection opened in its place could miss it.
#[derive(Debug, Clone, Default)]
pub(crate) struct Ran {
    beyond_reads: bool,
    names: BTreeSet<String>,
}

impl Ran {
    pub(crate) fn note(&mut self, sql: &str) {
        if self.beyond_reads {
            return;
        }
        if StatementRole::of(sql) == StatementRole::Query && !declares_code(sql) {
            self.names.extend(names(sql));
        } else {
            self.beyond_reads = true;
        }
        self.beyond_reads = self.beyond_reads || self.names.len() > MAX_NAMES;
        if self.beyond_reads {
            self.names.clear();
        }
    }

    // The server hears nothing of it, and a connection in this one's place would save each statement as it ends.
    pub(crate) fn begin_transaction(&mut self) {
        self.beyond_reads = true;
        self.names.clear();
    }

    pub(crate) fn is_beyond_reads(&self) -> bool {
        self.beyond_reads
    }

    // A query calls a function without a word that says so, and one can keep anything for its session. So the names
    // are looked up: code, what may lead to it, and another user, whose objects none of this looks at.
    pub(crate) fn may_have_called_code(&self, session: &Session<'_>, schema: &str) -> Result<bool, DriverError> {
        if self.names.is_empty() {
            return Ok(false);
        }
        let sql = dictionary_sql(&called_code_sql(&self.names, schema), session.version()?.major);
        Ok(!session.rows(&sql, &[])?.is_empty())
    }
}

fn called_code_sql(names: &BTreeSet<String>, schema: &str) -> String {
    const CODE: &str = "'FUNCTION', 'PACKAGE', 'TYPE', 'OPERATOR'";
    let names = names
        .iter()
        .map(|name| string_literal(name))
        .collect::<Vec<_>>()
        .join(", ");
    let schema = string_literal(schema);
    format!(
        "SELECT 1 FROM sys.dual WHERE EXISTS ( \
            SELECT 1 FROM sys.all_objects o WHERE o.owner = {schema} AND o.object_type IN ({CODE}) \
                AND o.object_name IN ({names})) \
        OR EXISTS ( \
            SELECT 1 FROM sys.all_dependencies d WHERE d.owner = {schema} AND d.type = 'VIEW' AND d.name IN ({names}) \
                AND (d.referenced_link_name IS NOT NULL OR d.referenced_type IN ({CODE}, 'VIEW', 'SYNONYM')) \
                AND d.referenced_owner NOT IN {ORACLES_OWN}) \
        OR EXISTS ( \
            SELECT 1 FROM sys.all_synonyms s WHERE s.owner IN ({schema}, 'PUBLIC') AND s.synonym_name IN ({names}) \
                AND (s.db_link IS NOT NULL OR s.table_owner NOT IN {ORACLES_OWN} AND NOT EXISTS ( \
                    SELECT 1 FROM sys.all_tables t WHERE t.owner = s.table_owner AND t.table_name = s.table_name))) \
        OR EXISTS ( \
            SELECT 1 FROM {{users}} u WHERE u.username IN ({names}) AND u.username <> {schema} \
                AND u.oracle_maintained = 'N')"
    )
}

// A stop is not swallowed with what a table the login may not read answers.
fn held_tables_sql() -> String {
    format!(
        "DECLARE n INTEGER; o VARCHAR2(32767); BEGIN \
            FOR t IN (SELECT owner, table_name FROM sys.all_tables \
                WHERE temporary = 'Y' AND duration = 'SYS$SESSION' AND nested = 'NO' AND owner NOT IN {ORACLES_OWN} \
                ORDER BY owner, table_name) \
            LOOP \
                BEGIN \
                    EXECUTE IMMEDIATE 'SELECT COUNT(*) FROM \"' || t.owner || '\".\"' || t.table_name \
                        || '\" WHERE ROWNUM = 1' INTO n; \
                    IF n > 0 THEN o := o || t.owner || CHR(10) || t.table_name || CHR(10); END IF; \
                EXCEPTION WHEN OTHERS THEN IF SQLCODE = -1013 THEN RAISE; END IF; \
                END; \
                EXIT WHEN LENGTHB(o) > 3500; \
            END LOOP; \
            :1 := o; \
        END;"
    )
}

pub(crate) fn held_state(session: &Session<'_>) -> Result<SessionHeldState, DriverError> {
    let major = session.version()?.major;
    let mut done = session
        .client()
        .execute(&dictionary_sql(&held_tables_sql(), major), &[&DB_TYPE_VARCHAR])
        .map_err(|error| map_error(&error))?;
    let listed = done
        .out_bind_data()
        .get::<Option<String>>(0)
        .map_err(|error| map_error(&error))?;
    let mut temporary_tables = tables(&listed.unwrap_or_default());
    if major >= FIRST_WITH_PRIVATE_TABLES {
        for row in session.rows(PRIVATE_TABLES_SQL, &[])? {
            let cells = Cells::new(&row, "USER_PRIVATE_TEMP_TABLES");
            temporary_tables.push(TableRef {
                schema: cells.text(0),
                name: cells.required_text(1)?,
            });
        }
    }
    Ok(SessionHeldState { temporary_tables })
}

fn tables(listed: &str) -> Vec<TableRef> {
    let mut lines = listed.split_terminator('\n');
    std::iter::from_fn(|| {
        Some(TableRef {
            schema: Some(lines.next()?.to_owned()),
            name: lines.next()?.to_owned(),
        })
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ran(statements: &[&str]) -> Ran {
        let mut ran = Ran::default();
        statements.iter().for_each(|sql| ran.note(sql));
        ran
    }

    #[test]
    fn plain_reads_leave_only_the_names_to_look_up() {
        let read = ran(&[
            "SELECT total, \"Mixed\" FROM orders o -- pay()",
            "WITH x AS (SELECT 1 FROM dual) TABLE x",
        ]);

        assert!(!read.is_beyond_reads());
        for name in ["TOTAL", "Mixed", "ORDERS", "O", "DUAL"] {
            assert!(read.names.contains(name), "{name}");
        }
        assert!(!read.names.contains("PAY") && !read.names.contains("MIXED"));
    }

    #[test]
    fn a_transaction_the_app_opened_is_not_a_plain_read() {
        let mut opened = ran(&["SELECT 1 FROM dual"]);
        opened.begin_transaction();
        assert!(opened.is_beyond_reads());
    }

    #[test]
    fn whatever_is_not_a_plain_read_may_leave_something() {
        for sql in [
            "ALTER SESSION SET NLS_DATE_FORMAT = 'YYYY'",
            "INSERT INTO scratch VALUES (1)",
            "BEGIN fill; END;",
            "CREATE TABLE t (id NUMBER)",
            "SAVEPOINT here",
            "WITH FUNCTION f RETURN NUMBER IS BEGIN RETURN 1; END; SELECT f FROM dual",
            "SELECT * FROM orders@far",
        ] {
            assert!(
                ran(&["SELECT 1 FROM dual", sql, "SELECT 2 FROM dual"]).is_beyond_reads(),
                "{sql}"
            );
        }
    }

    #[test]
    fn more_names_than_one_list_takes_are_not_looked_up() {
        let columns: Vec<String> = (0..=MAX_NAMES).map(|at| format!("c{at}")).collect();

        assert!(ran(&[&format!("SELECT {} FROM t", columns.join(", "))]).is_beyond_reads());
    }

    #[test]
    fn a_name_cannot_end_its_literal() {
        let sql = called_code_sql(&BTreeSet::from(["it's".to_owned()]), "O'Neil");

        assert!(sql.contains("IN ('it''s')") && sql.contains("= 'O''Neil'"), "{sql}");
    }

    #[test]
    fn tables_come_as_pairs_of_lines() {
        assert_eq!(tables(""), []);
        assert_eq!(
            tables("SHOP\nBASKET\nshop\nmy rows\n"),
            [
                TableRef {
                    schema: Some("SHOP".to_owned()),
                    name: "BASKET".to_owned()
                },
                TableRef {
                    schema: Some("shop".to_owned()),
                    name: "my rows".to_owned()
                },
            ]
        );
    }
}
