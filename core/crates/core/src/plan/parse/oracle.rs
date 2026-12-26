use std::collections::BTreeMap;

use serde_json::Value;

use super::json::{Object, object, read};
use super::tree;
use crate::plan::{QueryPlan, QueryPlanNode};

const MAX_DEPTH: usize = 256;

/// The rows of `PLAN_TABLE` or `V$SQL_PLAN_STATISTICS_ALL`, as a JSON array of
/// objects by column name with NULLs left out.
pub(super) fn parse(raw_text: &str) -> Option<QueryPlan> {
    let Value::Array(rows) = read(raw_text)? else {
        return None;
    };
    let steps: BTreeMap<i64, Step> = rows
        .iter()
        .filter_map(|row| Step::read(object(row)?))
        .map(|step| (step.id, step))
        .collect();
    let mut children: BTreeMap<i64, Vec<i64>> = BTreeMap::new();
    let mut roots = Vec::new();
    for step in steps.values() {
        match step
            .parent
            .filter(|parent| *parent != step.id && steps.contains_key(parent))
        {
            Some(parent) => children.entry(parent).or_default().push(step.id),
            None => roots.push(step.id),
        }
    }
    let forest = Forest { steps, children };
    let root = tree::root(roots.iter().filter_map(|id| forest.node(*id, 0)).collect())?;
    let elapsed = forest
        .steps
        .values()
        .filter_map(|step| step.number("LAST_ELAPSED_TIME"))
        .max_by(f64::total_cmp);
    let mut plan = QueryPlan {
        root,
        planning_time: None,
        execution_time: elapsed.map(|micros| micros / 1_000.0),
        raw_text: raw_text.to_owned(),
    };
    plan.compute_cost_fractions();
    Some(plan)
}

struct Forest {
    steps: BTreeMap<i64, Step>,
    children: BTreeMap<i64, Vec<i64>>,
}

impl Forest {
    fn node(&self, id: i64, depth: usize) -> Option<QueryPlanNode> {
        let children = match depth < MAX_DEPTH {
            true => self
                .children
                .get(&id)
                .into_iter()
                .flatten()
                .filter_map(|child| self.node(*child, depth + 1))
                .collect(),
            false => Vec::new(),
        };
        self.steps.get(&id).map(|step| step.node(children))
    }
}

struct Step {
    id: i64,
    parent: Option<i64>,
    row: Object,
}

const PROPERTIES: &[(&str, &str)] = &[
    ("ACCESS_PREDICATES", "Access Predicates"),
    ("FILTER_PREDICATES", "Filter Predicates"),
    ("BYTES", "Bytes"),
    ("CPU_COST", "CPU Cost"),
    ("IO_COST", "I/O Cost"),
    ("PARTITION_START", "Partition Start"),
    ("PARTITION_STOP", "Partition Stop"),
    ("QBLOCK_NAME", "Query Block"),
    ("LAST_CR_BUFFER_GETS", "Buffer Gets"),
    ("LAST_DISK_READS", "Disk Reads"),
    ("LAST_MEMORY_USED", "Memory Used"),
    ("LAST_TEMPSEG_SIZE", "Temp Space"),
];

impl Step {
    fn read(row: Object) -> Option<Self> {
        let whole = |name: &str| row.get(name).and_then(number).and_then(whole);
        Some(Self {
            id: whole("ID")?,
            parent: whole("PARENT_ID"),
            row,
        })
    }

    fn text(&self, name: &str) -> Option<String> {
        let text = match self.row.get(name)? {
            Value::Null => return None,
            Value::String(text) => text.trim().to_owned(),
            value => value.to_string(),
        };
        (!text.is_empty()).then_some(text)
    }

    fn number(&self, name: &str) -> Option<f64> {
        self.row.get(name).and_then(number)
    }

    fn node(&self, children: Vec<QueryPlanNode>) -> QueryPlanNode {
        let words: Vec<String> = ["OPERATION", "OPTIONS"]
            .iter()
            .filter_map(|name| self.text(name))
            .collect();
        let is_index = self.text("OBJECT_TYPE").is_some_and(|kind| kind.starts_with("INDEX"));
        let mut properties: BTreeMap<String, String> = PROPERTIES
            .iter()
            .filter_map(|(column, name)| Some(((*name).to_owned(), self.text(column)?)))
            .collect();
        if let Some(index) = self.text("OBJECT_NAME").filter(|_| is_index) {
            properties.insert("Index Name".to_owned(), index);
        }
        // The view adds up rows and time over every start, where a node holds them for one.
        let starts = self.number("LAST_STARTS").and_then(whole);
        let per_start = |name: &str| {
            starts
                .filter(|starts| *starts > 0)
                .and_then(|starts| Some(self.number(name)? / starts as f64))
        };
        if starts == Some(0) {
            properties.insert("Execution".to_owned(), "Never executed".to_owned());
        }
        QueryPlanNode {
            operation: match words.is_empty() {
                true => "Unknown".to_owned(),
                false => words.join(" "),
            },
            relation: self.text("OBJECT_NAME").filter(|_| !is_index),
            schema: self.text("OBJECT_OWNER"),
            alias: self.text("OBJECT_ALIAS"),
            estimated_total_cost: self.number("COST"),
            estimated_rows: self.number("CARDINALITY").and_then(whole),
            actual_total_time: per_start("LAST_ELAPSED_TIME").map(|micros| micros / 1_000.0),
            actual_rows: per_start("LAST_OUTPUT_ROWS").and_then(whole),
            actual_loops: starts,
            reported_total_actual_rows: self.number("LAST_OUTPUT_ROWS").and_then(whole),
            properties,
            children,
            ..QueryPlanNode::default()
        }
    }
}

fn number(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    }
}

fn whole(number: f64) -> Option<i64> {
    let rounded = number.round();
    (rounded >= i64::MIN as f64 && rounded < i64::MAX as f64).then_some(rounded as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ESTIMATED: &str = r#"[
        {"ID":0,"OPERATION":"SELECT STATEMENT","COST":7,"CARDINALITY":3,"BYTES":153},
        {"ID":1,"PARENT_ID":0,"OPERATION":"HASH JOIN","COST":7,"CARDINALITY":3,"ACCESS_PREDICATES":"\"O\".\"C\"=\"C\".\"ID\""},
        {"ID":2,"PARENT_ID":1,"OPERATION":"TABLE ACCESS","OPTIONS":"BY INDEX ROWID BATCHED","OBJECT_OWNER":"APP","OBJECT_NAME":"CUSTOMERS","OBJECT_TYPE":"TABLE","OBJECT_ALIAS":"C@SEL$1","COST":2,"CARDINALITY":1},
        {"ID":3,"PARENT_ID":2,"OPERATION":"INDEX","OPTIONS":"RANGE SCAN","OBJECT_NAME":"CITY_IX","OBJECT_TYPE":"INDEX","COST":1},
        {"ID":4,"PARENT_ID":1,"OPERATION":"TABLE ACCESS","OPTIONS":"FULL","OBJECT_NAME":"ORDERS","OBJECT_TYPE":"TABLE","COST":"5","FILTER_PREDICATES":"\"O\".\"STATUS\"='open'"}
    ]"#;

    #[test]
    fn the_steps_become_a_tree() {
        let plan = parse(ESTIMATED).unwrap();
        let join = &plan.root.children[0];
        let (customers, orders) = (&join.children[0], &join.children[1]);

        assert_eq!(plan.root.operation, "SELECT STATEMENT");
        assert_eq!(customers.operation, "TABLE ACCESS BY INDEX ROWID BATCHED");
        assert_eq!(customers.relation.as_deref(), Some("CUSTOMERS"));
        assert_eq!(customers.schema.as_deref(), Some("APP"));
        assert_eq!(customers.estimated_rows, Some(1));
        assert_eq!(orders.estimated_total_cost, Some(5.0));
        assert_eq!(orders.properties["Filter Predicates"], r#""O"."STATUS"='open'"#);
        assert!(plan.root.cost_fraction.is_some());
    }

    #[test]
    fn an_index_is_not_called_a_table() {
        let plan = parse(ESTIMATED).unwrap();
        let index = &plan.root.children[0].children[0].children[0];

        assert_eq!(index.relation, None);
        assert_eq!(index.properties["Index Name"], "CITY_IX");
    }

    #[test]
    fn what_was_measured_is_shared_over_the_starts() {
        let plan = parse(
            r#"[
            {"ID":0,"OPERATION":"NESTED LOOPS","LAST_STARTS":1,"LAST_OUTPUT_ROWS":12,"LAST_ELAPSED_TIME":4000},
            {"ID":1,"PARENT_ID":0,"OPERATION":"INDEX","LAST_STARTS":4,"LAST_OUTPUT_ROWS":12,"LAST_ELAPSED_TIME":2000},
            {"ID":2,"PARENT_ID":0,"OPERATION":"TABLE ACCESS","LAST_STARTS":0,"LAST_OUTPUT_ROWS":0}
        ]"#,
        )
        .unwrap();
        let (scan, skipped) = (&plan.root.children[0], &plan.root.children[1]);

        assert_eq!(plan.execution_time, Some(4.0));
        assert_eq!((scan.actual_loops, scan.actual_rows), (Some(4), Some(3)));
        assert_eq!(scan.actual_total_time, Some(0.5));
        assert_eq!(scan.reported_total_actual_rows, Some(12));
        assert_eq!(skipped.properties["Execution"], "Never executed");
        assert_eq!(skipped.actual_total_time, None);
    }

    #[test]
    fn a_step_that_is_its_own_ancestor_ends() {
        let looped = r#"[{"ID":0,"OPERATION":"A"},{"ID":1,"PARENT_ID":2,"OPERATION":"B"},{"ID":2,"PARENT_ID":1,"OPERATION":"C"}]"#;

        assert_eq!(parse(looped).unwrap().root.operation, "A");
        for text in ["", "[]", "{}", "no", r#"[{"OPERATION":"X"}]"#] {
            assert!(parse(text).is_none(), "{text}");
        }
    }
}
