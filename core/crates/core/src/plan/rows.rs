use std::collections::BTreeSet;

use super::{QueryPlan, QueryPlanNode};

/// Which per-node figure the plan tree's magnitude bars show.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PlanMetric {
    Cost,
    Rows,
}

/// One visible node laid out for a query plan tree view.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanRow {
    pub path: Vec<usize>,
    pub depth: usize,
    pub node: QueryPlanNode,
    pub has_children: bool,
    pub is_collapsed: bool,
    pub is_costliest: bool,
    /// Value in `0.0..=1.0` for the magnitude bar; `0.0` when absent.
    pub magnitude: f64,
    /// Text beside the magnitude bar; empty when the node lacks this metric.
    pub metric_text: String,
    /// Short heading combining operation with relation and alias.
    pub label: String,
    /// Schema, relation, alias, width, and engine-specific properties.
    pub detail_lines: Vec<(String, String)>,
}

/// The metrics present anywhere in `plan`, cost first.
pub fn metrics_for(plan: &QueryPlan) -> Vec<PlanMetric> {
    let mut has_cost = false;
    let mut has_rows = false;
    let mut stack = vec![&plan.root];
    while let Some(node) = stack.pop() {
        has_cost |= node.cost_fraction.is_some();
        has_rows |= node.estimated_rows.is_some();
        if has_cost && has_rows {
            break;
        }
        stack.extend(node.children.iter());
    }
    let mut metrics = Vec::with_capacity(2);
    if has_cost {
        metrics.push(PlanMetric::Cost);
    }
    if has_rows {
        metrics.push(PlanMetric::Rows);
    }
    metrics
}

/// Flatten `plan` in pre-order, skipping descendants of nodes whose path is in
/// `collapsed_paths`. Magnitude and costliest calculations cover the whole plan
/// so collapsing a branch does not distort sibling bars.
pub fn flatten_plan(plan: &QueryPlan, metric: PlanMetric, collapsed_paths: &BTreeSet<Vec<usize>>) -> Vec<PlanRow> {
    let largest_rows = match metric {
        PlanMetric::Rows => largest_estimated_rows(&plan.root),
        PlanMetric::Cost => 0,
    };
    let costliest_path = find_costliest_path(&plan.root);
    let mut rows = Vec::new();
    let mut stack = vec![(&plan.root, Vec::new(), 0usize)];
    while let Some((node, path, depth)) = stack.pop() {
        let has_children = !node.children.is_empty();
        let is_collapsed = has_children && collapsed_paths.contains(&path);
        let is_costliest = costliest_path.as_deref() == Some(path.as_slice());
        let (magnitude, metric_text) = metric_display(node, metric, largest_rows);
        rows.push(PlanRow {
            label: node_label(node),
            detail_lines: node_details(node),
            path: path.clone(),
            depth,
            node: leaf_node(node),
            has_children,
            is_collapsed,
            is_costliest,
            magnitude,
            metric_text,
        });
        if !is_collapsed {
            for (index, child) in node.children.iter().enumerate().rev() {
                let mut child_path = path.clone();
                child_path.push(index);
                stack.push((child, child_path, depth + 1));
            }
        }
    }
    rows
}

/// Join result rows into the text shape every plan parser reads: cells
/// separated by tabs and rows separated by newlines.
pub fn collect_plan_text(rows: &[Vec<String>]) -> String {
    rows.iter().map(|row| row.join("\t")).collect::<Vec<_>>().join("\n")
}

fn metric_display(node: &QueryPlanNode, metric: PlanMetric, largest_rows: i64) -> (f64, String) {
    match metric {
        PlanMetric::Cost => match node.cost_fraction {
            Some(fraction) if fraction.is_finite() => {
                let clamped = fraction.clamp(0.0, 1.0);
                (clamped, format!("{:.0}%", clamped * 100.0))
            }
            _ => (0.0, String::new()),
        },
        PlanMetric::Rows => match node.estimated_rows {
            Some(rows) => {
                let magnitude = if largest_rows > 0 && rows > 0 {
                    (rows as f64 / largest_rows as f64).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                (magnitude, rows.to_string())
            }
            None => (0.0, String::new()),
        },
    }
}

fn largest_estimated_rows(root: &QueryPlanNode) -> i64 {
    let mut largest = 0i64;
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        if let Some(rows) = node.estimated_rows {
            largest = largest.max(rows);
        }
        stack.extend(node.children.iter());
    }
    largest
}

fn find_costliest_path(root: &QueryPlanNode) -> Option<Vec<usize>> {
    let mut best_fraction = 0.0f64;
    let mut best_path = None;
    let mut stack = vec![(root, Vec::new())];
    while let Some((node, path)) = stack.pop() {
        if let Some(fraction) = node.cost_fraction
            && fraction.is_finite()
            && fraction > best_fraction
        {
            best_fraction = fraction;
            best_path = Some(path.clone());
        }
        for (index, child) in node.children.iter().enumerate().rev() {
            let mut child_path = path.clone();
            child_path.push(index);
            stack.push((child, child_path));
        }
    }
    best_path
}

fn node_label(node: &QueryPlanNode) -> String {
    let relation = node.relation.as_deref().filter(|text| !text.is_empty());
    let alias = node.alias.as_deref().filter(|text| !text.is_empty());
    match (relation, alias) {
        (Some(relation), Some(alias)) if alias != relation => format!("{} on {relation} ({alias})", node.operation),
        (Some(relation), _) => format!("{} on {relation}", node.operation),
        (None, Some(alias)) => format!("{} ({alias})", node.operation),
        (None, None) => node.operation.clone(),
    }
}

fn leaf_node(node: &QueryPlanNode) -> QueryPlanNode {
    QueryPlanNode {
        operation: node.operation.clone(),
        relation: node.relation.clone(),
        schema: node.schema.clone(),
        alias: node.alias.clone(),
        estimated_startup_cost: node.estimated_startup_cost,
        estimated_total_cost: node.estimated_total_cost,
        estimated_rows: node.estimated_rows,
        estimated_width: node.estimated_width,
        actual_startup_time: node.actual_startup_time,
        actual_total_time: node.actual_total_time,
        actual_rows: node.actual_rows,
        actual_loops: node.actual_loops,
        properties: node.properties.clone(),
        children: Vec::new(),
        cost_fraction: node.cost_fraction,
        warnings: node.warnings.clone(),
        reported_total_actual_rows: node.reported_total_actual_rows,
        missing_indexes: node.missing_indexes.clone(),
    }
}

fn node_details(node: &QueryPlanNode) -> Vec<(String, String)> {
    let mut lines = Vec::new();
    if let Some(schema) = node.schema.as_deref().filter(|text| !text.is_empty()) {
        lines.push(("Schema".to_owned(), schema.to_owned()));
    }
    if let Some(relation) = node.relation.as_deref().filter(|text| !text.is_empty()) {
        lines.push(("Relation".to_owned(), relation.to_owned()));
    }
    if let Some(alias) = node.alias.as_deref().filter(|text| !text.is_empty()) {
        lines.push(("Alias".to_owned(), alias.to_owned()));
    }
    if let Some(width) = node.estimated_width {
        lines.push(("Estimated Width".to_owned(), width.to_string()));
    }
    for (key, value) in &node.properties {
        lines.push((key.clone(), value.clone()));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::{ExplainPlanFormat, parse};

    const SAMPLE_PG_JSON: &str = r#"[
      {
        "Plan": {
          "Node Type": "Limit",
          "Startup Cost": 0.0,
          "Total Cost": 0.04,
          "Plan Rows": 2,
          "Plan Width": 4,
          "Plans": [
            {
              "Node Type": "Sort",
              "Startup Cost": 10.0,
              "Total Cost": 12.0,
              "Plan Rows": 100,
              "Plan Width": 4,
              "Sort Key": ["id"],
              "Plans": [
                {
                  "Node Type": "Seq Scan",
                  "Relation Name": "orders",
                  "Schema": "public",
                  "Alias": "o",
                  "Startup Cost": 0.0,
                  "Total Cost": 5.0,
                  "Plan Rows": 100,
                  "Plan Width": 4
                }
              ]
            }
          ]
        },
        "Planning Time": 0.12,
        "Execution Time": 0.45
      }
    ]"#;

    fn sample_plan() -> QueryPlan {
        parse(ExplainPlanFormat::POSTGRES_JSON.as_str(), SAMPLE_PG_JSON).expect("parses postgres plan")
    }

    #[test]
    fn metrics_for_lists_cost_then_rows_only_when_present() {
        let plan = sample_plan();
        assert_eq!(metrics_for(&plan), vec![PlanMetric::Cost, PlanMetric::Rows]);

        let bare = parse(
            ExplainPlanFormat::POSTGRES_JSON.as_str(),
            r#"[{"Plan": {"Node Type": "Result"}}]"#,
        )
        .expect("parses bare plan");
        assert!(metrics_for(&bare).is_empty());

        let rows_only = parse(
            ExplainPlanFormat::POSTGRES_JSON.as_str(),
            r#"[{"Plan": {"Node Type": "Seq Scan", "Plan Rows": 42}}]"#,
        )
        .expect("parses rows-only plan");
        assert_eq!(metrics_for(&rows_only), vec![PlanMetric::Rows]);
    }

    #[test]
    fn flatten_marks_costliest_node_and_respects_collapsed_branches() {
        let plan = sample_plan();
        let expanded = flatten_plan(&plan, PlanMetric::Cost, &BTreeSet::new());

        assert_eq!(expanded.len(), 3);
        assert_eq!(expanded[0].depth, 0);
        assert_eq!(expanded[0].path, Vec::<usize>::new());
        assert!(expanded[0].has_children);
        assert!(expanded[0].node.children.is_empty());
        assert!(!expanded[0].is_collapsed);
        assert_eq!(expanded[0].label, "Limit");

        assert_eq!(expanded[1].depth, 1);
        assert_eq!(expanded[1].path, vec![0]);
        assert!(expanded[1].is_costliest);
        assert_eq!(expanded[1].metric_text, "58%");
        assert!(
            expanded[1]
                .detail_lines
                .iter()
                .any(|(key, value)| key == "Sort Key" && value == "[\"id\"]")
        );

        assert_eq!(expanded[2].depth, 2);
        assert_eq!(expanded[2].path, vec![0, 0]);
        assert!(!expanded[2].has_children);
        assert!(!expanded[2].is_costliest);
        assert_eq!(expanded[2].label, "Seq Scan on orders (o)");
        assert!(
            expanded[2]
                .detail_lines
                .iter()
                .any(|(key, value)| key == "Schema" && value == "public")
        );

        let mut collapsed = BTreeSet::new();
        collapsed.insert(vec![0]);
        let folded = flatten_plan(&plan, PlanMetric::Cost, &collapsed);
        assert_eq!(folded.len(), 2);
        assert!(folded[1].is_collapsed);
        assert!(folded[1].is_costliest);
        assert_eq!(folded[1].metric_text, "58%");
    }

    #[test]
    fn flatten_rows_metric_scales_against_largest_node() {
        let plan = sample_plan();
        let rows = flatten_plan(&plan, PlanMetric::Rows, &BTreeSet::new());

        assert_eq!(rows[0].metric_text, "2");
        assert!((rows[0].magnitude - 0.02).abs() < 1e-9);
        assert_eq!(rows[1].metric_text, "100");
        assert_eq!(rows[1].magnitude, 1.0);
        assert_eq!(rows[2].metric_text, "100");
        assert_eq!(rows[2].magnitude, 1.0);
    }

    #[test]
    fn collect_plan_text_joins_cells_and_rows() {
        assert_eq!(collect_plan_text(&[]), "");
        assert_eq!(
            collect_plan_text(&[vec!["[{\"Plan\": {}}]".to_owned()]]),
            "[{\"Plan\": {}}]"
        );
        assert_eq!(
            collect_plan_text(&[
                vec!["2".to_owned(), "0".to_owned(), "SCAN t".to_owned()],
                vec!["5".to_owned(), "2".to_owned(), "USE TEMP B-TREE".to_owned()],
            ]),
            "2\t0\tSCAN t\n5\t2\tUSE TEMP B-TREE"
        );
    }

    #[test]
    fn node_details_skips_empty_schema_relation_and_alias() {
        let bare = parse(
            ExplainPlanFormat::POSTGRES_JSON.as_str(),
            r#"[{"Plan": {"Node Type": "Seq Scan", "Schema": "", "Relation Name": "", "Alias": ""}}]"#,
        )
        .expect("parses plan with empty strings");
        let rows = flatten_plan(&bare, PlanMetric::Cost, &BTreeSet::new());
        assert!(rows[0].detail_lines.is_empty());
    }
}
