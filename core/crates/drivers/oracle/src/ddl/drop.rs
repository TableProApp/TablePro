use crate::dialect::{OracleDialect, string_literal};

pub(super) const NO_SUCH_TABLE: i32 = -942;
pub(super) const NO_SUCH_MATERIALIZED_VIEW: i32 = -12_003;
pub(super) const NO_SUCH_SEQUENCE: i32 = -2_289;

// `missing` is the error that says there is no such object, for a drop that may find none.
pub(super) fn drop_statement(dialect: &OracleDialect, keyword: &str, target: &str, missing: Option<i32>) -> String {
    match missing {
        None => format!("DROP {keyword} {target}"),
        Some(_) if dialect.major_version() >= 23 => format!("DROP {keyword} IF EXISTS {target}"),
        Some(code) => ignoring(&format!("DROP {keyword} {target}"), code),
    }
}

pub(super) fn ignoring(statement: &str, code: i32) -> String {
    format!(
        "BEGIN\n  EXECUTE IMMEDIATE {};\nEXCEPTION\n  WHEN OTHERS THEN\n    IF SQLCODE != {code} THEN\n      RAISE;\n    \
         END IF;\nEND;",
        string_literal(statement)
    )
}
