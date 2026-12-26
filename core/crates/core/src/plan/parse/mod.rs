//! Parsers that turn an engine's EXPLAIN output into a [`QueryPlan`]. One per
//! [`ExplainPlanFormat`]; the driver's variant names the format.

mod cockroach;
mod json;
mod mysql;
mod oracle;
mod postgres;
mod showplan;
mod sqlite;
mod tree;

use super::{ExplainPlanFormat, QueryPlan};

// Parsing recurses once per level of JSON, up to 512 deep (json::read), and so does walking the tree it builds; the
// caller's thread may be a pool's with a small stack.
const PARSE_STACK: usize = 32 << 20;

/// Parse an engine's EXPLAIN output into a [`QueryPlan`], keyed by the variant's
/// [`ExplainPlanFormat`] string. None when the format has no structured parser or
/// the text does not parse as that format (the app shows the raw text instead).
pub fn parse(format: &str, raw_text: &str) -> Option<QueryPlan> {
    parse_then(format, raw_text, |plan| plan)
}

// As `parse`, with `then` run on the parse's own stack too, for a caller that walks the whole tree, such as the FFI's
// conversion. None also when no thread could start.
pub fn parse_then<T: Send>(format: &str, raw_text: &str, then: impl FnOnce(QueryPlan) -> T + Send) -> Option<T> {
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .name("plan-parse".to_owned())
            .stack_size(PARSE_STACK)
            .spawn_scoped(scope, || parse_here(format, raw_text).map(then))
            .ok()?
            .join()
            .ok()?
    })
}

fn parse_here(format: &str, raw_text: &str) -> Option<QueryPlan> {
    if format == ExplainPlanFormat::POSTGRES_JSON.as_str() {
        postgres::parse(raw_text)
    } else if format == ExplainPlanFormat::MYSQL_COMPOSITE.as_str() {
        mysql::parse(raw_text)
    } else if format == ExplainPlanFormat::SQLITE_QUERY_PLAN.as_str() {
        sqlite::parse(raw_text)
    } else if format == ExplainPlanFormat::SQL_SERVER_SHOWPLAN_XML.as_str() {
        showplan::parse(raw_text)
    } else if format == ExplainPlanFormat::ORACLE_PLAN_ROWS.as_str() {
        oracle::parse(raw_text)
    } else if format == ExplainPlanFormat::COCKROACH_TEXT.as_str() {
        cockroach::parse(raw_text)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Nests 2 * nodes + 1 deep.
    fn postgres_chain(nodes: usize) -> String {
        let mut node = r#"{"Node Type": "Result"}"#.to_owned();
        for _ in 1..nodes {
            node = format!(r#"{{"Node Type": "Nested Loop", "Plans": [{node}]}}"#);
        }
        format!(r#"[{{"Plan": {node}}}]"#)
    }

    #[test]
    fn a_plan_nests_as_deep_as_foundation_reads() {
        let plan = parse(ExplainPlanFormat::POSTGRES_JSON.as_str(), &postgres_chain(255)).expect("a plan");

        let mut node = &plan.root;
        let mut levels = 1;
        while let Some(child) = node.children.first() {
            node = child;
            levels += 1;
        }
        assert_eq!(levels, 255);
        assert!(parse(ExplainPlanFormat::POSTGRES_JSON.as_str(), &postgres_chain(256)).is_none());
    }

    #[test]
    fn an_unparsed_format_returns_none() {
        assert!(parse(ExplainPlanFormat::PLAIN_TEXT.as_str(), "anything").is_none());
    }

    #[test]
    fn the_format_picks_the_parser() {
        assert!(parse(ExplainPlanFormat::SQLITE_QUERY_PLAN.as_str(), "2\t0\t0\tSCAN TABLE t").is_some());
        assert!(parse(ExplainPlanFormat::COCKROACH_TEXT.as_str(), "• scan\n  table: t@t_pkey").is_some());
    }
}
