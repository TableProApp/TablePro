use std::collections::HashSet;

use oracledb::DB_TYPE_VARCHAR;
use tablepro_core::DriverError;

use crate::catalog::{Cells, dictionary_sql};
use crate::dialect::quote;
use crate::errors::{ends_connection, map_statement_error, oracle_number};
use crate::session::Session;
use crate::statement_role::{StatementRole, bare, locks_rows, opens_with_a_subquery};

// DBMS_SQL.PARSE runs a structure change, so only a query is ever described. A thousand long names may not fit, and only a
// document's query needs them, so they come on their own.
const DESCRIBE_SQL: &str = "DECLARE c INTEGER; n INTEGER; d sys.DBMS_SQL.DESC_TAB3; o VARCHAR2(32767); m VARCHAR2(32767); \
    BEGIN \
    c := sys.DBMS_SQL.OPEN_CURSOR; \
    sys.DBMS_SQL.PARSE(c, :1, sys.DBMS_SQL.NATIVE); \
    sys.DBMS_SQL.DESCRIBE_COLUMNS3(c, n, d); \
    FOR i IN 1..n LOOP \
        o := o || d(i).col_type || CHR(31) || d(i).col_schema_name || CHR(31) || d(i).col_type_name || CHR(30); \
        IF NVL(LENGTHB(m), 0) + LENGTHB(d(i).col_name) < 32767 THEN m := m || d(i).col_name || CHR(30); END IF; \
    END LOOP; \
    sys.DBMS_SQL.CLOSE_CURSOR(c); \
    :2 := o; :3 := m; \
    EXCEPTION WHEN OTHERS THEN \
        IF sys.DBMS_SQL.IS_OPEN(c) THEN sys.DBMS_SQL.CLOSE_CURSOR(c); END IF; \
        RAISE; \
    END;";

// LONG, LONG RAW, an object, CLOB, BLOB, BFILE, JSON and VECTOR.
const LARGE_TYPES: &[u32] = &[8, 24, 109, 112, 113, 114, 119, 127];

const OBJECT: u32 = 109;
const REFERENCE: u32 = 111;
const LOBS: &[u32] = &[112, 113];
const LOCATED_TYPES: &[u32] = &[112, 113, 114, 119, 127];

const XML: &str = "XMLTYPE";

#[derive(Debug, Clone, PartialEq, Eq)]
struct DescribedColumn {
    code: u32,
    type_schema: String,
    type_name: String,
}

impl DescribedColumn {
    fn read_as_text(&self) -> Option<String> {
        let owned = || format!("{}.{}", quote(&self.type_schema), quote(&self.type_name));
        match self.code {
            REFERENCE => Some(format!("REF {}", owned())),
            _ => (self.type_name == XML).then(|| XML.to_owned()),
        }
    }
}

// What a query returns, asked without running it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Described {
    columns: Vec<DescribedColumn>,
    // One for each column, or none.
    names: Vec<String>,
}

pub(crate) struct Readable {
    pub(crate) sql: String,
    // The columns read as text, and the type each has.
    pub(crate) texts: Vec<(usize, String)>,
}

pub(crate) enum Description {
    Columns(Described),
    Unknown,
    // The query may be fine: a hardened server takes DBMS_SQL from PUBLIC, and very many columns do not fit the answer.
    NotRead,
}

// Every type a column has and every one a query can make, since nothing says which of them this one reads. Oracle's own
// are thousands, so one of those has to be named.
const OBJECT_TYPES_SQL: &str = "SELECT c.data_type_owner, c.data_type, 'Y' FROM sys.all_tab_cols c \
    WHERE c.data_type_owner IS NOT NULL AND c.data_type <> 'XMLTYPE' \
        AND c.owner IN (SELECT username FROM {users} WHERE oracle_maintained = 'N') \
    UNION SELECT t.owner, t.type_name, DECODE(u.oracle_maintained, 'N', 'Y', 'N') FROM sys.all_types t \
    JOIN {users} u ON u.username = t.owner WHERE t.type_name <> 'XMLTYPE'";

pub(crate) fn load_object_types(session: &Session<'_>, sql: &str) -> Result<(), DriverError> {
    let sql = sql.to_uppercase();
    for row in session.rows(&dictionary_sql(OBJECT_TYPES_SQL, session.version()?.major), &[])? {
        let cells = Cells::new(&row, "ALL_TYPES");
        let (owner, name) = (cells.required_text(0)?, cells.required_text(1)?);
        if cells.required_text(2)? != "Y" && !sql.contains(&name) {
            continue;
        }
        let name = format!("{}.{}", quote(&owner), quote(&name));
        match session.load_type(&name) {
            Err(error) if ends_connection(&error) || error == DriverError::Cancelled => return Err(error),
            _ => {}
        }
    }
    Ok(())
}

impl Described {
    // None when the server cannot say, which leaves the error to the run itself.
    pub(crate) fn read(session: &Session<'_>, sql: &str) -> Result<Description, DriverError> {
        let sql = bare(sql);
        if StatementRole::of(sql) != StatementRole::Query {
            return Ok(Description::Unknown);
        }
        let outcome = session
            .client()
            .execute(DESCRIBE_SQL, &[&sql, &DB_TYPE_VARCHAR, &DB_TYPE_VARCHAR])
            .map_err(|error| map_statement_error(&error, DESCRIBE_SQL));
        match outcome {
            Ok(mut done) => {
                let answer = done.out_bind_data();
                let text = |index: usize| answer.get::<Option<String>>(index).ok().flatten().unwrap_or_default();
                Ok(Self::parse(&text(0), &text(1)).map_or(Description::Unknown, Description::Columns))
            }
            Err(DriverError::Cancelled) => {
                session.gate().answered();
                Err(DriverError::Cancelled)
            }
            Err(error) if ends_connection(&error) => Err(error),
            Err(error) if matches!(oracle_number(&error), Some(6502 | 6550)) => Ok(Description::NotRead),
            // The query fails in its own words when it runs.
            Err(_) => Ok(Description::Unknown),
        }
    }

    fn parse(types: &str, names: &str) -> Option<Self> {
        let columns = types
            .split_terminator('\u{1e}')
            .map(|column| {
                let mut parts = column.splitn(3, '\u{1f}');
                Some(DescribedColumn {
                    code: parts.next()?.parse().ok()?,
                    type_schema: parts.next()?.to_owned(),
                    type_name: parts.next()?.to_owned(),
                })
            })
            .collect::<Option<Vec<_>>>()?;
        let mut names: Vec<String> = names.split_terminator('\u{1e}').map(str::to_owned).collect();
        if names.len() != columns.len() {
            names.clear();
        }
        (!columns.is_empty()).then_some(Self { columns, names })
    }

    pub(crate) fn lobs(&self) -> Vec<usize> {
        let numbered = self.columns.iter().enumerate();
        numbered
            .filter(|(_, column)| LOBS.contains(&column.code))
            .map(|(index, _)| index)
            .collect()
    }

    pub(crate) fn holds_large_values(&self) -> bool {
        self.columns.iter().any(|column| LARGE_TYPES.contains(&column.code))
    }

    // The crate asks for a LOB's text once it knows the columns, and panics there on an object type it hasn't met: in a
    // drop too, which ends the process. A type it was asked for by name is one it has met.
    pub(crate) fn load_object_types(&self, session: &Session<'_>) -> Result<(), DriverError> {
        for name in self.object_types_to_load() {
            session.load_type(&name)?;
        }
        Ok(())
    }

    fn object_types_to_load(&self) -> Vec<String> {
        // A document is read as a CLOB.
        let is_located = |column: &DescribedColumn| LOCATED_TYPES.contains(&column.code) || column.type_name == XML;
        if !self.columns.iter().any(is_located) {
            return Vec::new();
        }
        self.columns
            .iter()
            .filter(|column| column.code == OBJECT && column.type_name != XML)
            .map(|column| format!("{}.{}", quote(&column.type_schema), quote(&column.type_name)))
            .collect()
    }

    // The crate reads no XMLTYPE and no REF, so the query is asked for their text. None when nothing needs it.
    pub(crate) fn readable(&self, sql: &str) -> Option<Readable> {
        let texts: Vec<(usize, String)> = self
            .columns
            .iter()
            .enumerate()
            .filter_map(|(index, column)| Some((index, column.read_as_text()?)))
            .collect();
        if texts.is_empty() || self.names.is_empty() || locks_rows(sql) {
            return None;
        }
        let sql = bare(sql);
        let quoted: Vec<String> = self.names.iter().map(|name| quote(name)).collect();
        // Oracle takes no WITH inside a WITH, and no two columns of one name out of a query in brackets.
        let distinct = quoted.iter().collect::<HashSet<_>>().len() == quoted.len();
        let (head, inner, tail) = match opens_with_a_subquery(sql) && distinct {
            true => (String::new(), quoted.clone(), format!("(\n{sql}\n)")),
            false => {
                let names: Vec<String> = (1..=quoted.len()).map(|index| format!("c{index}")).collect();
                let head = format!("WITH q ({}) AS (\n{sql}\n) ", names.join(", "));
                (head, names, "q".to_owned())
            }
        };
        let shown: Vec<String> = inner
            .iter()
            .zip(&quoted)
            .zip(&self.columns)
            .map(|((inner, name), column)| match column.code {
                REFERENCE => format!("REFTOHEX({inner}) AS {name}"),
                _ if column.type_name == XML => {
                    format!("XMLSERIALIZE(CONTENT {inner} AS CLOB NO INDENT) AS {name}")
                }
                _ => format!("{inner} AS {name}"),
            })
            .collect();
        // The line break before a bracket ends a comment on the query's last line.
        Some(Readable {
            sql: format!("{head}SELECT {} FROM {tail}", shown.join(", ")),
            texts,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NUMBER: &str = "2\u{1f}\u{1f}\u{1e}";
    const DOCUMENT: &str = "109\u{1f}SYS\u{1f}XMLTYPE\u{1e}";
    const POINT: &str = "109\u{1f}HR\u{1f}Point\u{1e}";
    const LARGE: &str = "112\u{1f}\u{1f}\u{1e}";

    fn described(types: &[&str], names: &str) -> Described {
        Described::parse(&types.concat(), names).unwrap()
    }

    #[test]
    fn a_document_is_asked_for_as_text() {
        let described = described(&[NUMBER, DOCUMENT], "ID\u{1e}My Doc\u{1e}");
        let readable = described.readable("SELECT id, d AS \"My Doc\" FROM t; ").unwrap();

        assert!(described.holds_large_values());
        assert_eq!(readable.texts, [(1, "XMLTYPE".to_owned())]);
        assert_eq!(
            readable.sql,
            "WITH q (c1, c2) AS (\nSELECT id, d AS \"My Doc\" FROM t\n) SELECT c1 AS \"ID\", \
             XMLSERIALIZE(CONTENT c2 AS CLOB NO INDENT) AS \"My Doc\" FROM q"
        );
    }

    #[test]
    fn a_lob_is_told_from_a_long() {
        let long = "8\u{1f}\u{1f}\u{1e}";
        let blob = "113\u{1f}\u{1f}\u{1e}";
        let described = described(&[NUMBER, LARGE, long, blob], "ID\u{1e}C\u{1e}L\u{1e}B\u{1e}");

        assert_eq!(described.lobs(), [1, 3]);
    }

    #[test]
    fn a_reference_is_asked_for_as_its_digits() {
        let readable = described(&[NUMBER, "111\u{1f}HR\u{1f}Point\u{1e}"], "ID\u{1e}AT\u{1e}")
            .readable("SELECT id, at FROM t")
            .unwrap();

        assert_eq!(readable.texts, [(1, "REF \"HR\".\"Point\"".to_owned())]);
        assert!(
            readable
                .sql
                .ends_with("SELECT c1 AS \"ID\", REFTOHEX(c2) AS \"AT\" FROM q")
        );
    }

    #[test]
    fn a_query_with_a_with_of_its_own_goes_in_no_other() {
        let sql = "WITH s AS (SELECT 1 id FROM dual) SELECT id, d FROM s, t";
        let readable = |names: &str| described(&[NUMBER, DOCUMENT], names).readable(sql).unwrap().sql;

        assert_eq!(
            readable("ID\u{1e}D\u{1e}"),
            format!("SELECT \"ID\" AS \"ID\", XMLSERIALIZE(CONTENT \"D\" AS CLOB NO INDENT) AS \"D\" FROM (\n{sql}\n)")
        );
        assert!(readable("ID\u{1e}ID\u{1e}").starts_with("WITH q (c1, c2) AS (\nWITH s"));
    }

    #[test]
    fn a_query_without_documents_runs_as_written() {
        let described = described(&[NUMBER, NUMBER], "ID\u{1e}NAME\u{1e}");

        assert!(described.readable("SELECT id, name FROM t").is_none());
        assert!(!described.holds_large_values());
        assert_eq!(Described::parse("", ""), None);
    }

    #[test]
    fn names_that_did_not_all_fit_are_not_used() {
        let described = described(&[NUMBER, DOCUMENT], "ID\u{1e}");

        assert!(described.readable("SELECT id, d FROM t").is_none());
        assert!(described.holds_large_values());
    }

    #[test]
    fn an_object_type_is_loaded_only_where_a_lob_is_read_beside_it() {
        let loaded = |types: &[&str]| described(types, "").object_types_to_load();

        assert_eq!(loaded(&[POINT, LARGE]), ["\"HR\".\"Point\""]);
        assert_eq!(loaded(&[POINT, DOCUMENT]), ["\"HR\".\"Point\""]);
        assert!(loaded(&[POINT]).is_empty());
        assert!(loaded(&[LARGE, DOCUMENT]).is_empty());
    }
}
