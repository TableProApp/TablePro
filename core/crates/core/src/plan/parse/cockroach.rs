use std::collections::BTreeMap;

use super::tree;
use crate::plan::{QueryPlan, QueryPlanNode};

const TREE: &[char] = &[' ', '│', '├', '└', '─'];

struct Step {
    depth: i64,
    operation: String,
    properties: BTreeMap<String, String>,
}

// The whole query's figures, a tree of `•` steps with a `name: value` line for each property, then the advice on
// indexes, which starts at the left edge.
pub(super) fn parse(raw_text: &str) -> Option<QueryPlan> {
    let mut planning_time = None;
    let mut execution_time = None;
    let mut steps: Vec<Step> = Vec::new();

    for line in raw_text.lines() {
        let text = line.trim_start_matches(TREE);
        if let Some(operation) = text.strip_prefix('•') {
            steps.push(Step {
                depth: (line.chars().count() - text.chars().count()) as i64,
                operation: operation.trim().to_owned(),
                properties: BTreeMap::new(),
            });
            continue;
        }
        let property = text.split_once(": ");
        let Some(step) = steps.last_mut() else {
            match property {
                Some(("planning time", value)) => planning_time = milliseconds(value),
                Some(("execution time", value)) => execution_time = milliseconds(value),
                _ => {}
            }
            continue;
        };
        if text.len() == line.len() && !text.is_empty() {
            break;
        }
        if let Some((name, value)) = property {
            step.properties.insert(name.to_owned(), value.trim_end().to_owned());
        }
    }

    Some(QueryPlan {
        root: tree::root(tree::forest(&steps, |step| step.depth, node))?,
        planning_time,
        execution_time,
        raw_text: raw_text.to_owned(),
    })
}

fn node(step: &Step, children: Vec<QueryPlanNode>) -> QueryPlanNode {
    let mut properties = step.properties.clone();
    let estimated_rows = properties.remove("estimated row count").and_then(|value| rows(&value));
    let actual_rows = properties.remove("actual row count").and_then(|value| rows(&value));
    // `table@index`. The schema is never named, and a dot belongs to the table's own name.
    let relation = properties.remove("table").map(|target| match target.split_once('@') {
        Some((table, index)) => {
            properties.insert("index".to_owned(), index.to_owned());
            table.to_owned()
        }
        None => target,
    });
    QueryPlanNode {
        operation: step.operation.clone(),
        relation,
        estimated_rows,
        actual_rows,
        properties,
        children,
        ..Default::default()
    }
}

// `3,937 (79% of the table; stats collected 2 minutes ago)`
fn rows(value: &str) -> Option<i64> {
    value.split(' ').next()?.replace(',', "").parse().ok()
}

// Go's own format: `853µs`, `1.2s`, `1m2s`.
fn milliseconds(value: &str) -> Option<f64> {
    let mut rest = value.trim();
    let mut total = 0.0;
    while !rest.is_empty() {
        let (number, tail) = rest.split_at(rest.find(|ch: char| !ch.is_ascii_digit() && ch != '.')?);
        let (unit, next) = tail.split_at(tail.find(|ch: char| ch.is_ascii_digit()).unwrap_or(tail.len()));
        let scale = match unit {
            "h" => 3_600_000.0,
            "m" => 60_000.0,
            "s" => 1_000.0,
            "ms" => 1.0,
            "µs" => 0.001,
            _ => return None,
        };
        total += number.parse::<f64>().ok()? * scale;
        rest = next;
    }
    Some(total)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Both plans as CockroachDB 26.4.3 sent them.
    const ESTIMATED: &str = "\
distribution: local

• hash join
│ estimated row count: 56
│ equality: (org) = (id)
│ right cols are key
│
├── • index join
│   │ estimated row count: 56
│   │ table: users@users_pkey
│   │
│   └── • scan
│         estimated row count: 1,056 (1.1% of the table; stats collected 0 seconds ago)
│         table: users@age_idx
│         spans: [/5 - /5]
│
└── • scan
      missing stats
      table: We.ird@orgs_pkey
      spans: FULL SCAN

index recommendations: 1
1. type: index creation
   SQL command: CREATE INDEX ON defaultdb.public.users (age, org) STORING (name);";

    const ACTUAL: &str = "\
planning time: 446µs
execution time: 1ms
distribution: local
plan type: custom
rows decoded from KV: 1 (18 B, 1 gRPC calls)

• update
│ sql nodes: n1
│ execution time: 382µs
│ actual row count: 1
│ table: users
│ set: age
│ auto commit
│
└── • filter
    │ execution time: 7µs
    │ actual row count: 1
    │ estimated row count: 1
    │ filter: name = 'a: • b'
    │
    └── • scan
          actual row count: 5,000
          estimated row count: 5,000 (100% of the table; stats collected 1 second ago)
          table: users@users_pkey
          spans: FULL SCAN
          locking strength: for update";

    fn property<'a>(node: &'a QueryPlanNode, name: &str) -> Option<&'a str> {
        node.properties.get(name).map(String::as_str)
    }

    #[test]
    fn an_estimated_plan_keeps_its_branches_rows_and_tables() {
        let plan = parse(ESTIMATED).expect("a plan");
        assert_eq!((plan.planning_time, plan.execution_time), (None, None));
        assert_eq!(plan.raw_text, ESTIMATED);

        let join = &plan.root;
        assert_eq!(join.operation, "hash join");
        assert_eq!(join.estimated_rows, Some(56));
        assert_eq!(property(join, "equality"), Some("(org) = (id)"));
        assert_eq!(join.children.len(), 2);

        let index_scan = &join.children[0].children[0];
        assert_eq!(index_scan.operation, "scan");
        assert_eq!(index_scan.estimated_rows, Some(1_056));
        assert_eq!(index_scan.relation.as_deref(), Some("users"));
        assert_eq!(property(index_scan, "index"), Some("age_idx"));

        let table_scan = &join.children[1];
        assert_eq!(table_scan.estimated_rows, None);
        assert_eq!(table_scan.relation.as_deref(), Some("We.ird"));
        assert_eq!(table_scan.schema, None);
    }

    #[test]
    fn the_index_advice_belongs_to_no_step() {
        let plan = parse(ESTIMATED).expect("a plan");
        let last = &plan.root.children[1];
        let names: Vec<&str> = last.properties.keys().map(String::as_str).collect();
        assert_eq!(names, ["index", "spans"]);
    }

    #[test]
    fn the_whole_querys_time_is_not_a_steps() {
        let plan = parse(ACTUAL).expect("a plan");
        assert_eq!(plan.planning_time, Some(0.446));
        assert_eq!(plan.execution_time, Some(1.0));

        let update = &plan.root;
        assert_eq!(update.actual_rows, Some(1));
        assert_eq!(update.relation.as_deref(), Some("users"));
        assert_eq!(property(update, "execution time"), Some("382µs"));

        let filter = &update.children[0];
        assert_eq!(property(filter, "filter"), Some("name = 'a: • b'"));
        assert_eq!(filter.children[0].actual_rows, Some(5_000));
    }

    #[test]
    fn times_read_in_every_unit() {
        for (text, expected) in [
            ("853µs", Some(0.853)),
            ("4ms", Some(4.0)),
            ("1.2s", Some(1_200.0)),
            ("1m2s", Some(62_000.0)),
            ("1h0m5s", Some(3_605_000.0)),
            ("5", None),
            ("5 parsecs", None),
        ] {
            assert_eq!(milliseconds(text), expected, "{text}");
        }
    }

    #[test]
    fn text_without_a_step_is_no_plan() {
        assert!(parse("").is_none());
        assert!(parse("distribution: local\nvectorized: true").is_none());
    }
}
