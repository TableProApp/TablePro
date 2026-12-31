//! The DynamoDB operations the driver uses, and which ones read.
//!
//! The service names an operation in the `X-Amz-Target` header as
//! `DynamoDB_20120810.<Operation>`. The read set is what a read-only
//! connection may send; the guard refuses everything else, and an
//! unknown PartiQL statement counts as a write.

const TARGET_PREFIX: &str = "DynamoDB_20120810.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    ListTables,
    DescribeTable,
    Scan,
    Query,
    GetItem,
    ExecuteStatement,
    BatchExecuteStatement,
    PutItem,
    UpdateItem,
    DeleteItem,
    BatchWriteItem,
    CreateTable,
    DeleteTable,
}

impl Operation {
    pub fn name(self) -> &'static str {
        match self {
            Self::ListTables => "ListTables",
            Self::DescribeTable => "DescribeTable",
            Self::Scan => "Scan",
            Self::Query => "Query",
            Self::GetItem => "GetItem",
            Self::ExecuteStatement => "ExecuteStatement",
            Self::BatchExecuteStatement => "BatchExecuteStatement",
            Self::PutItem => "PutItem",
            Self::UpdateItem => "UpdateItem",
            Self::DeleteItem => "DeleteItem",
            Self::BatchWriteItem => "BatchWriteItem",
            Self::CreateTable => "CreateTable",
            Self::DeleteTable => "DeleteTable",
        }
    }

    pub fn target(self) -> String {
        format!("{TARGET_PREFIX}{}", self.name())
    }

    /// Whether the operation only reads. `ExecuteStatement` and
    /// `BatchExecuteStatement` carry PartiQL, so they are classified from
    /// the statement, not here.
    pub fn is_read(self) -> bool {
        matches!(
            self,
            Self::ListTables | Self::DescribeTable | Self::Scan | Self::Query | Self::GetItem
        )
    }
}

/// Whether a PartiQL statement only reads. A statement that does not
/// start with `SELECT` is a write, as is one whose first word is unknown.
pub fn partiql_is_read(statement: &str) -> bool {
    first_keyword(statement).is_some_and(|word| word.eq_ignore_ascii_case("SELECT"))
}

/// The first keyword, skipping line (`--`) and block (`/* */`) comments
/// and leading blanks, so a comment cannot hide the verb from the guard.
fn first_keyword(statement: &str) -> Option<&str> {
    let mut rest = statement.trim_start();
    loop {
        if let Some(after) = rest.strip_prefix("--") {
            rest = after.split_once('\n').map_or("", |(_, tail)| tail).trim_start();
        } else if let Some(after) = rest.strip_prefix("/*") {
            rest = after.split_once("*/").map_or("", |(_, tail)| tail).trim_start();
        } else {
            break;
        }
    }
    rest.split(|c: char| c.is_whitespace() || c == '(')
        .next()
        .filter(|word| !word.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_target_header_names_the_operation() {
        assert_eq!(Operation::ListTables.target(), "DynamoDB_20120810.ListTables");
        assert_eq!(
            Operation::ExecuteStatement.target(),
            "DynamoDB_20120810.ExecuteStatement"
        );
    }

    #[test]
    fn the_read_set_is_the_four_reads_and_a_point_get() {
        assert!(Operation::Scan.is_read());
        assert!(Operation::Query.is_read());
        assert!(Operation::GetItem.is_read());
        assert!(Operation::ListTables.is_read());
        assert!(!Operation::PutItem.is_read());
        assert!(!Operation::BatchWriteItem.is_read());
        assert!(!Operation::CreateTable.is_read());
    }

    #[test]
    fn only_a_select_reads_and_an_unknown_verb_writes() {
        assert!(partiql_is_read("SELECT * FROM \"orders\""));
        assert!(partiql_is_read("  select a from t"));
        assert!(partiql_is_read("-- a comment\nSELECT 1"));
        assert!(partiql_is_read("/* c */ SELECT 1"));
        assert!(!partiql_is_read("INSERT INTO \"orders\" VALUE {'id': 1}"));
        assert!(!partiql_is_read("UPDATE \"orders\" SET a = 1 WHERE id = 1"));
        assert!(!partiql_is_read("DELETE FROM \"orders\" WHERE id = 1"));
        assert!(!partiql_is_read(""));
        assert!(!partiql_is_read("WITH x AS (SELECT 1) SELECT * FROM x"));
    }
}
