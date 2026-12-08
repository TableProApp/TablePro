//! Parsers that turn an engine's EXPLAIN output into a [`QueryPlan`]. One per
//! [`ExplainPlanFormat`]; the driver's variant names the format.

mod json;
mod mysql;
mod postgres;
mod sqlite;
mod tree;

use super::{ExplainPlanFormat, QueryPlan};

// Parsing recurses once per level of JSON, up to 512 deep (json::read), and the caller's thread may be a pool's with
// a small stack.
const JSON_PARSE_STACK: usize = 32 << 20;

/// Parse an engine's EXPLAIN output into a [`QueryPlan`], keyed by the variant's
/// [`ExplainPlanFormat`] string. None when the format has no structured parser or
/// the text does not parse as that format (the app shows the raw text instead).
pub fn parse(format: &str, raw_text: &str) -> Option<QueryPlan> {
    if format == ExplainPlanFormat::POSTGRES_JSON.as_str() {
        on_own_stack(|| postgres::parse(raw_text))
    } else if format == ExplainPlanFormat::MYSQL_COMPOSITE.as_str() {
        on_own_stack(|| mysql::parse(raw_text))
    } else if format == ExplainPlanFormat::SQLITE_QUERY_PLAN.as_str() {
        sqlite::parse(raw_text)
    } else {
        None
    }
}

fn on_own_stack(parse: impl FnOnce() -> Option<QueryPlan> + Send) -> Option<QueryPlan> {
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .name("plan-parse".to_owned())
            .stack_size(JSON_PARSE_STACK)
            .spawn_scoped(scope, parse)
            .ok()?
            .join()
            .ok()?
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn postgres_chain(nodes: usize) -> String {
        let mut node = r#"{"Node Type": "Result"}"#.to_owned();
        for _ in 1..nodes {
            node = format!(r#"{{"Node Type": "Nested Loop", "Plans": [{node}]}}"#);
        }
        format!(r#"[{{"Plan": {node}}}]"#)
    }

    #[test]
    fn a_plan_nests_as_deep_as_foundation_reads() {
        let plan = parse(ExplainPlanFormat::POSTGRES_JSON.as_str(), &postgres_chain(200)).expect("a plan");

        let mut node = &plan.root;
        let mut levels = 1;
        while let Some(child) = node.children.first() {
            node = child;
            levels += 1;
        }
        assert_eq!(levels, 200);
        assert!(parse(ExplainPlanFormat::POSTGRES_JSON.as_str(), &postgres_chain(300)).is_none());
    }

    #[test]
    fn an_unparsed_format_returns_none() {
        assert!(parse(ExplainPlanFormat::PLAIN_TEXT.as_str(), "anything").is_none());
    }

    #[test]
    fn the_format_picks_the_parser() {
        assert!(parse(ExplainPlanFormat::SQLITE_QUERY_PLAN.as_str(), "2\t0\t0\tSCAN TABLE t").is_some());
    }
}
