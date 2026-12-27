use tablepro_core::sql_syntax::SqlGrammar;
use tablepro_core::sql_syntax::script::{LexicalSettings, ScriptPlan, ScriptTokenKind};

// What a statement does to the session's transaction, read from its first words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StatementRole {
    Query,
    // SET TRANSACTION, SAVEPOINT and LOCK TABLE only mean something inside a transaction.
    OpensTransaction,
    EndsTransaction,
    // Oracle commits before and after one.
    Definition,
    // A block can run a structure change, commit or roll back, so only the server knows what is left open.
    Block,
    RowChange,
    Other,
}

const HEADER_WORDS: usize = 12;
// PRIVATE_TEMP_TABLE_PREFIX, unless the server's administrator set another.
const PRIVATE_TABLE: &str = "ORA$PTT_";

impl StatementRole {
    pub(crate) fn of(sql: &str) -> Self {
        let words = header(sql);
        let word = |index: usize| words.get(index).map(HeaderWord::keyword).unwrap_or_default();
        // COMMIT WORK and ROLLBACK WORK say no more than without it.
        let after_work = if word(1) == "WORK" { word(2) } else { word(1) };
        match word(0) {
            "SELECT" | "WITH" | "(" => Self::Query,
            "BEGIN" | "DECLARE" | "CALL" | "<" | "<<" => Self::Block,
            "INSERT" | "UPDATE" | "DELETE" | "MERGE" => Self::RowChange,
            "SAVEPOINT" => Self::OpensTransaction,
            "SET" if word(1) == "TRANSACTION" => Self::OpensTransaction,
            "LOCK" if word(1) == "TABLE" => Self::OpensTransaction,
            // FORCE settles a distributed transaction in doubt, not this session's.
            "COMMIT" if after_work != "FORCE" => Self::EndsTransaction,
            "ROLLBACK" if !matches!(after_work, "TO" | "FORCE") => Self::EndsTransaction,
            "ALTER" if matches!(word(1), "SESSION" | "SYSTEM") => Self::Other,
            "CREATE" | "ALTER" | "DROP" | "TRUNCATE" | "RENAME" | "GRANT" | "REVOKE" | "COMMENT" | "AUDIT"
            | "NOAUDIT" | "ANALYZE" | "PURGE" | "FLASHBACK" | "ASSOCIATE" | "DISASSOCIATE" => Self::Definition,
            _ => Self::Other,
        }
    }

    pub(crate) fn may_end_transaction(self) -> bool {
        matches!(self, Self::EndsTransaction | Self::Definition | Self::Block)
    }
}

struct HeaderWord {
    text: String,
    quoted: bool,
}

impl HeaderWord {
    fn keyword(&self) -> &str {
        if self.quoted { "" } else { &self.text }
    }
}

fn header(sql: &str) -> Vec<HeaderWord> {
    words(sql, HEADER_WORDS)
}

fn words(sql: &str, most: usize) -> Vec<HeaderWord> {
    let plan = ScriptPlan::build(
        sql,
        SqlGrammar::Oracle,
        LexicalSettings::default_for(SqlGrammar::Oracle),
    );
    plan.tokens(0..sql.len())
        .filter(|token| !token.kind.is_trivia())
        .take(most)
        .map(|token| {
            let text = sql.get(token.range).unwrap_or_default();
            match token.kind {
                ScriptTokenKind::QuotedIdentifier => HeaderWord {
                    text: text.trim_matches('"').to_owned(),
                    quoted: true,
                },
                _ => HeaderWord {
                    text: text.to_uppercase(),
                    quoted: false,
                },
            }
        })
        .collect()
}

// A stored unit the server compiles, as ALL_ERRORS names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CompiledUnit {
    pub(crate) kind: String,
    pub(crate) schema: Option<String>,
    pub(crate) name: String,
}

impl CompiledUnit {
    pub(crate) fn of(sql: &str) -> Option<Self> {
        const KINDS: &[&str] = &["FUNCTION", "PROCEDURE", "PACKAGE", "TRIGGER", "TYPE", "VIEW"];
        let words = header(sql);
        if !matches!(words.first()?.keyword(), "CREATE" | "ALTER") {
            return None;
        }
        let at = words.iter().position(|word| KINDS.contains(&word.keyword()))?;
        let mut rest = words.get(at..)?.iter().peekable();
        let mut kind = rest.next()?.text.clone();
        if rest.next_if(|word| word.keyword() == "BODY").is_some() {
            kind.push_str(" BODY");
        }
        if rest.next_if(|word| word.keyword() == "IF").is_some() {
            rest.by_ref().take(2).for_each(drop);
        }
        let first = rest.next()?.text.clone();
        let (schema, name) = match rest.next_if(|word| word.keyword() == ".") {
            Some(_) => (Some(first), rest.next()?.text.clone()),
            None => (None, first),
        };
        Some(Self { kind, schema, name })
    }
}

// A query that declares a function of its own, or reaches another database.
pub(crate) fn declares_code(sql: &str) -> bool {
    let words = words(sql, usize::MAX);
    let word = |index: usize| words.get(index).map(HeaderWord::keyword).unwrap_or_default();
    word(0) == "WITH" && matches!(word(1), "FUNCTION" | "PROCEDURE") || words.iter().any(|word| word.keyword() == "@")
}

// Every name and keyword of a statement, as the dictionary spells it.
pub(crate) fn names(sql: &str) -> impl Iterator<Item = String> {
    words(sql, usize::MAX)
        .into_iter()
        .filter(|word| word.quoted || word.text.starts_with(char::is_alphabetic))
        .map(|word| word.text)
}

// The one structure change that commits nothing is of a private temporary table: made to go with its transaction, emptied
// or dropped. A drop doesn't say which kind it is, and a transaction taken for open is still there to be rolled back.
pub(crate) fn may_keep_transaction(sql: &str) -> bool {
    let words = words(sql, usize::MAX);
    let holds = |at: usize, keywords: &[&str]| {
        let found = words.iter().skip(at).map(HeaderWord::keyword);
        found.take(keywords.len()).eq(keywords.iter().copied())
    };
    if holds(0, &["DROP", "TABLE"]) || holds(0, &["TRUNCATE", "TABLE"]) {
        return words.iter().any(|word| word.text.starts_with(PRIVATE_TABLE));
    }
    holds(0, &["CREATE", "PRIVATE", "TEMPORARY", "TABLE"])
        && !(0..words.len()).any(|at| holds(at, &["ON", "COMMIT", "PRESERVE"]))
}

// Whether running the statement leaves a plan of its own to read.
pub(crate) fn runs_by_a_plan(sql: &str) -> bool {
    match StatementRole::of(sql) {
        StatementRole::Query | StatementRole::RowChange => true,
        StatementRole::Definition => fills_a_new_table(sql),
        _ => false,
    }
}

fn fills_a_new_table(sql: &str) -> bool {
    let words = words(sql, usize::MAX);
    let word = |index: usize| words.get(index).map(HeaderWord::keyword).unwrap_or_default();
    let makes_a_table = word(0) == "CREATE" && (1..=3).any(|at| word(at) == "TABLE");
    let mut depth = 0_i32;
    makes_a_table
        && (0..words.len()).any(|at| {
            match word(at) {
                "(" => depth += 1,
                ")" => depth -= 1,
                _ => {}
            }
            let query = (at + 1..words.len()).map(word).find(|word| *word != "(");
            depth == 0 && word(at) == "AS" && matches!(query, Some("SELECT" | "WITH"))
        })
}

pub(crate) fn commits(sql: &str) -> bool {
    header(sql).first().is_some_and(|word| word.keyword() == "COMMIT")
}

// Whether the query itself ends in FOR UPDATE, which no query around it may hold.
pub(crate) fn locks_rows(sql: &str) -> bool {
    let words = words(sql, usize::MAX);
    let mut depth = 0_i32;
    words.iter().zip(words.iter().skip(1)).any(|(word, next)| {
        match word.keyword() {
            "(" => depth += 1,
            ")" => depth -= 1,
            _ => {}
        }
        depth == 0 && word.keyword() == "FOR" && next.keyword() == "UPDATE"
    })
}

pub(crate) fn opens_with_a_subquery(sql: &str) -> bool {
    header(sql).first().is_some_and(|word| word.keyword() == "WITH")
}

// EXPLAIN PLAN and DBMS_SQL take no terminator.
pub(crate) fn bare(sql: &str) -> &str {
    sql.trim().trim_end_matches(|c: char| c == ';' || c.is_whitespace())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_lock_of_the_query_itself_counts() {
        assert!(locks_rows("SELECT a FROM t WHERE (a > 1) FOR UPDATE OF a NOWAIT"));
        assert!(!locks_rows("SELECT 'for update' FROM t"));
        assert!(!locks_rows("SELECT (SELECT 1 FROM t FOR UPDATE) FROM t"));
        assert!(commits("commit work") && !commits("ROLLBACK"));
    }

    #[test]
    fn a_statement_is_told_apart_by_its_first_words() {
        for (sql, role) in [
            ("/* c */ select 1 from dual", StatementRole::Query),
            ("(SELECT 1 FROM dual)", StatementRole::Query),
            ("WITH a AS (SELECT 1 x FROM dual) SELECT * FROM a", StatementRole::Query),
            ("BEGIN NULL; END;", StatementRole::Block),
            ("<<outer>> BEGIN NULL; END;", StatementRole::Block),
            ("merge into t using s on (1=1)", StatementRole::RowChange),
            ("SET TRANSACTION READ ONLY", StatementRole::OpensTransaction),
            ("SET ROLE dba", StatementRole::Other),
            ("lock table t in share mode", StatementRole::OpensTransaction),
            ("COMMIT WORK", StatementRole::EndsTransaction),
            ("COMMIT FORCE '1.2.3'", StatementRole::Other),
            ("ROLLBACK", StatementRole::EndsTransaction),
            ("ROLLBACK WORK TO SAVEPOINT a", StatementRole::Other),
            ("ALTER SESSION SET x = 1", StatementRole::Other),
            ("ALTER TABLE t ADD a NUMBER", StatementRole::Definition),
            ("", StatementRole::Other),
        ] {
            assert_eq!(StatementRole::of(sql), role, "{sql}");
        }
    }

    #[test]
    fn only_a_private_table_may_leave_the_transaction_open() {
        for (sql, keeps) in [
            (
                "CREATE PRIVATE TEMPORARY TABLE ora$ptt_t (id NUMBER) ON COMMIT DROP DEFINITION",
                true,
            ),
            (
                "create /* c */ private temporary table ora$ptt_t as select 1 a from dual",
                true,
            ),
            (
                "CREATE PRIVATE TEMPORARY TABLE ora$ptt_t (id NUMBER) ON COMMIT PRESERVE DEFINITION",
                false,
            ),
            ("CREATE PRIVATE TEMPORARY TABLE t (\"ON COMMIT PRESERVE\" NUMBER)", true),
            (
                "CREATE GLOBAL TEMPORARY TABLE t (id NUMBER) ON COMMIT DELETE ROWS",
                false,
            ),
            ("DROP TABLE ora$ptt_t", true),
            ("drop table shop.\"ORA$PTT_T\"", true),
            ("DROP TABLE t", false),
            ("TRUNCATE TABLE ora$ptt_t", true),
            ("TRUNCATE TABLE t", false),
            ("ALTER TABLE t ADD ora$ptt_a NUMBER", false),
        ] {
            assert_eq!(may_keep_transaction(sql), keeps, "{sql}");
        }
    }

    #[test]
    fn only_a_statement_with_a_plan_is_run_for_one() {
        for sql in [
            "SELECT 1 FROM dual",
            "WITH a AS (SELECT 1 x FROM dual) SELECT * FROM a",
            "MERGE INTO t USING s ON (1=1) WHEN MATCHED THEN UPDATE SET a = 1",
            "CREATE TABLE c AS SELECT * FROM t",
            "CREATE GLOBAL TEMPORARY TABLE c (a) ON COMMIT PRESERVE ROWS AS (WITH q AS (SELECT 1 a FROM dual) SELECT a FROM q)",
        ] {
            assert!(runs_by_a_plan(sql), "{sql}");
        }
        for sql in [
            "COMMIT",
            "/* c */ rollback",
            "BEGIN COMMIT; END;",
            "CREATE TABLE c (a NUMBER, b NUMBER AS (a + 1))",
            "CREATE TABLE \"AS\" (a CLOB) LOB (a) STORE AS (TABLESPACE users)",
            "CREATE VIEW v AS SELECT 1 a FROM dual",
            "CREATE INDEX i ON t (a)",
            "TRUNCATE TABLE t",
            "SAVEPOINT here",
            "",
        ] {
            assert!(!runs_by_a_plan(sql), "{sql}");
        }
    }

    #[test]
    fn a_compiled_unit_is_named_as_the_catalogue_names_it() {
        let named = |sql: &str| CompiledUnit::of(sql).map(|unit| (unit.kind, unit.schema, unit.name));

        assert_eq!(
            named("CREATE OR REPLACE EDITIONABLE PACKAGE BODY hr.\"Pay\" AS END;"),
            Some(("PACKAGE BODY".to_owned(), Some("HR".to_owned()), "Pay".to_owned()))
        );
        assert_eq!(
            named("CREATE PROCEDURE IF NOT EXISTS p IS BEGIN NULL; END;"),
            Some(("PROCEDURE".to_owned(), None, "P".to_owned()))
        );
        assert_eq!(named("CREATE TABLE t (a NUMBER)"), None);
        assert_eq!(named("SELECT 1 FROM dual"), None);
    }
}
