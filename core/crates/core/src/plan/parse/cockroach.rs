use std::collections::BTreeMap;

use super::tree;
use crate::plan::{QueryPlan, QueryPlanNode};

const KNOWN_KEYS: &[&str] = &["estimated row count", "actual row count", "table"];
const TREE_DECORATION: &[char] = &[' ', '\t', '│', '├', '└', '─'];

struct RawNode {
    depth: i64,
    operation: String,
    properties: BTreeMap<String, String>,
}

/// Parse CockroachDB `EXPLAIN` and `EXPLAIN ANALYZE` text output.
/// CockroachDB renders plans as a tree using `•` node markers with
/// `│`, `├──`, and `└──` tree-drawing characters, and `key: value`
/// properties indented beneath each node.
pub(super) fn parse(raw_text: &str) -> Option<QueryPlan> {
    let mut planning_time = None;
    let mut execution_time = None;
    let mut nodes: Vec<RawNode> = Vec::new();

    for line in raw_text.lines() {
        if let Some((depth, operation)) = split_node_line(line) {
            nodes.push(RawNode {
                depth,
                operation,
                properties: BTreeMap::new(),
            });
            continue;
        }

        let trimmed = line.trim_start_matches(TREE_DECORATION).trim_end();
        if trimmed.is_empty() {
            continue;
        }
        let Some((key, value)) = key_value(trimmed) else {
            continue;
        };
        match key.as_str() {
            "planning time" => planning_time = milliseconds(&value),
            "execution time" => execution_time = milliseconds(&value),
            _ => {
                if let Some(last) = nodes.last_mut() {
                    last.properties.insert(key, value);
                }
            }
        }
    }

    let roots = tree::forest(&nodes, |raw| raw.depth, make_node);
    let root = tree::root(roots)?;
    Some(QueryPlan {
        root,
        planning_time,
        execution_time,
        raw_text: raw_text.to_owned(),
    })
}

fn split_node_line(line: &str) -> Option<(i64, String)> {
    let (prefix, rest) = line.split_once('•')?;
    // Ignore bullet characters that appear inside a property value.
    if !prefix.chars().all(|ch| TREE_DECORATION.contains(&ch)) {
        return None;
    }
    Some((prefix.chars().count() as i64, rest.trim().to_owned()))
}

fn make_node(raw: &RawNode, children: Vec<QueryPlanNode>) -> QueryPlanNode {
    let mut properties: BTreeMap<String, String> = raw
        .properties
        .iter()
        .filter(|(key, _)| !KNOWN_KEYS.contains(&key.as_str()))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    let (schema, relation) = parse_table(raw.properties.get("table").map(String::as_str), &mut properties);

    QueryPlanNode {
        operation: if raw.operation.is_empty() {
            "Unknown".to_owned()
        } else {
            raw.operation.clone()
        },
        schema,
        relation,
        estimated_rows: row_count(raw.properties.get("estimated row count").map(String::as_str)),
        actual_rows: row_count(raw.properties.get("actual row count").map(String::as_str)),
        properties,
        children,
        ..Default::default()
    }
}

fn parse_table(raw: Option<&str>, properties: &mut BTreeMap<String, String>) -> (Option<String>, Option<String>) {
    let Some(value) = raw else {
        return (None, None);
    };
    let (table_part, index_part) = match value.split_once('@') {
        Some((table, index)) => (table.trim(), Some(index.trim()).filter(|name| !name.is_empty())),
        None => (value.trim(), None),
    };
    if let Some(index) = index_part {
        properties.entry("index".to_owned()).or_insert_with(|| index.to_owned());
    }
    if table_part.is_empty() {
        return (None, None);
    }
    match table_part.rsplit_once('.') {
        Some((schema, table)) if !schema.is_empty() && !table.is_empty() => {
            (Some(schema.to_owned()), Some(table.to_owned()))
        }
        _ => (None, Some(table_part.to_owned())),
    }
}

fn key_value(line: &str) -> Option<(String, String)> {
    let (key, value) = line.split_once(": ")?;
    let key = key.trim().to_lowercase();
    let value = value.trim().to_owned();
    (!key.is_empty()).then_some((key, value))
}

fn row_count(value: Option<&str>) -> Option<i64> {
    let digits: String = value?
        .trim_start()
        .chars()
        .take_while(|ch| ch.is_ascii_digit() || *ch == ',')
        .filter(|ch| *ch != ',')
        .collect();
    digits.parse().ok()
}

fn milliseconds(value: &str) -> Option<f64> {
    let trimmed = value.trim();
    let number_len = trimmed
        .find(|ch: char| !(ch.is_ascii_digit() || ch == '.'))
        .unwrap_or(trimmed.len());
    let (number_part, unit_part) = trimmed.split_at(number_len);
    let number: f64 = number_part.parse().ok()?;
    if !number.is_finite() {
        return None;
    }
    let unit = unit_part.trim().to_lowercase();
    match unit.as_str() {
        "s" => Some(number * 1_000.0),
        "ms" => Some(number),
        "µs" | "us" | "μs" => Some(number / 1_000.0),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXPLAIN_OUTPUT: &str = "\
distribution: local
vectorized: true

• sort
│ estimated row count: 333
│ order: +name
│
└── • filter
    │ estimated row count: 333
    │ filter: age > 18
    │
    └── • scan
          estimated row count: 1,000 (100% of the table)
          table: users@users_pkey
          spans: FULL SCAN";

    #[test]
    fn parses_single_node_plan() {
        let raw = "\
• scan
  estimated row count: 42
  table: orders@orders_pkey";
        let plan = parse(raw).expect("parses single node");
        assert_eq!(plan.root.operation, "scan");
        assert_eq!(plan.root.estimated_rows, Some(42));
        assert_eq!(plan.root.relation.as_deref(), Some("orders"));
        assert!(plan.root.children.is_empty());
        assert_eq!(plan.planning_time, None);
        assert_eq!(plan.execution_time, None);
    }

    #[test]
    fn parses_nested_tree_with_depth_nesting() {
        let plan = parse(EXPLAIN_OUTPUT).expect("parses nested tree");
        assert_eq!(plan.root.operation, "sort");
        assert_eq!(plan.root.children.len(), 1);

        let filter = &plan.root.children[0];
        assert_eq!(filter.operation, "filter");
        assert_eq!(filter.children.len(), 1);

        let scan = &filter.children[0];
        assert_eq!(scan.operation, "scan");
        assert!(scan.children.is_empty());
        assert_eq!(plan.raw_text, EXPLAIN_OUTPUT);
    }

    #[test]
    fn parses_sibling_branches() {
        let raw = "\
• hash join
│ estimated row count: 10
│
├── • scan
│     table: a@a_pkey
│     estimated row count: 5
│
└── • scan
      table: b@b_pkey
      estimated row count: 2";
        let plan = parse(raw).expect("parses join");
        assert_eq!(plan.root.operation, "hash join");
        assert_eq!(plan.root.children.len(), 2);
        assert_eq!(plan.root.children[0].relation.as_deref(), Some("a"));
        assert_eq!(plan.root.children[1].relation.as_deref(), Some("b"));
    }

    #[test]
    fn extracts_row_counts_table_and_properties() {
        let plan = parse(EXPLAIN_OUTPUT).expect("parses plan");
        assert_eq!(plan.root.estimated_rows, Some(333));
        assert_eq!(plan.root.properties.get("order").map(String::as_str), Some("+name"));
        assert!(!plan.root.properties.contains_key("estimated row count"));

        let filter = &plan.root.children[0];
        assert_eq!(filter.properties.get("filter").map(String::as_str), Some("age > 18"));

        let scan = &filter.children[0];
        assert_eq!(scan.estimated_rows, Some(1_000));
        assert_eq!(scan.relation.as_deref(), Some("users"));
        assert_eq!(scan.properties.get("spans").map(String::as_str), Some("FULL SCAN"));
        assert!(!scan.properties.contains_key("table"));
    }

    #[test]
    fn parses_planning_and_execution_times_and_actual_rows() {
        let raw = "\
planning time: 1ms
execution time: 5ms
distribution: local

• scan
  estimated row count: 10
  actual row count: 10
  table: users@users_pkey";
        let plan = parse(raw).expect("parses analyze plan");
        assert_eq!(plan.planning_time, Some(1.0));
        assert_eq!(plan.execution_time, Some(5.0));
        assert_eq!(plan.root.operation, "scan");
        assert_eq!(plan.root.estimated_rows, Some(10));
        assert_eq!(plan.root.actual_rows, Some(10));
        assert!(!plan.root.properties.contains_key("actual row count"));
    }

    #[test]
    fn converts_time_units_to_milliseconds() {
        assert_eq!(milliseconds("2.5s"), Some(2_500.0));
        assert_eq!(milliseconds("500µs"), Some(0.5));
        assert_eq!(milliseconds("250 us"), Some(0.25));
        assert_eq!(milliseconds("7.5ms"), Some(7.5));
        assert_eq!(milliseconds("500ns"), None);
        assert_eq!(milliseconds("2m"), None);
        assert_eq!(milliseconds("unknown"), None);
    }

    #[test]
    fn splits_schema_table_and_index() {
        let raw = "\
• scan
  table: app.users@users_email_idx";
        let plan = parse(raw).expect("parses schema-qualified table");
        assert_eq!(plan.root.schema.as_deref(), Some("app"));
        assert_eq!(plan.root.relation.as_deref(), Some("users"));
        assert_eq!(
            plan.root.properties.get("index").map(String::as_str),
            Some("users_email_idx")
        );
    }

    #[test]
    fn ignores_bullet_inside_property_value() {
        let raw = "\
• filter
  estimated row count: 1
  filter: marker = '•'";
        let plan = parse(raw).expect("parses filter");
        assert_eq!(plan.root.operation, "filter");
        assert!(plan.root.children.is_empty());
        assert_eq!(
            plan.root.properties.get("filter").map(String::as_str),
            Some("marker = '•'")
        );
    }

    #[test]
    fn returns_none_for_empty_or_non_plan_text() {
        assert!(parse("").is_none());
        assert!(parse("   \n\n  ").is_none());
        assert!(parse("distribution: local\nvectorized: true").is_none());
        assert!(parse("plain error message without nodes").is_none());
    }

    #[test]
    fn empty_operation_becomes_unknown() {
        let plan = parse("• ").expect("parses empty op");
        assert_eq!(plan.root.operation, "Unknown");
    }
}
