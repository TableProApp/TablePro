use std::collections::HashMap;

use tablepro_core::plan::{
    self, ExplainStep, ExplainVariant, PlanField, PlanFieldChange, PlanFieldValue, PlanNodeChange, PlanNodeChangeKind,
    PlanNodeMetric, PlanSummaryMetric, PlanUnit, PlanVerdict, QueryPlan, QueryPlanDiff, QueryPlanMissingIndex,
    QueryPlanNode,
};

/// A parsed EXPLAIN query plan, for the plan view.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct QueryPlanInfo {
    pub root: QueryPlanNodeInfo,
    pub planning_time: Option<f64>,
    pub execution_time: Option<f64>,
    pub raw_text: String,
}

/// One node of the plan tree. `children` makes it recursive.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct QueryPlanNodeInfo {
    pub operation: String,
    pub relation: Option<String>,
    pub schema: Option<String>,
    pub alias: Option<String>,
    pub estimated_startup_cost: Option<f64>,
    pub estimated_total_cost: Option<f64>,
    pub estimated_rows: Option<i64>,
    pub estimated_width: Option<i64>,
    pub actual_startup_time: Option<f64>,
    pub actual_total_time: Option<f64>,
    pub actual_rows: Option<i64>,
    pub actual_loops: Option<i64>,
    /// This node's share of the plan's total work (0.0-1.0), None when no cost was reported.
    pub cost_fraction: Option<f64>,
    pub properties: HashMap<String, String>,
    pub warnings: Vec<String>,
    pub reported_total_actual_rows: Option<i64>,
    pub missing_indexes: Vec<QueryPlanMissingIndexInfo>,
    pub children: Vec<QueryPlanNodeInfo>,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct QueryPlanMissingIndexInfo {
    pub impact: Option<f64>,
    pub create_statement: String,
}

/// One EXPLAIN option an engine offers, for the plan menu.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ExplainVariantInfo {
    pub id: String,
    pub label: String,
    pub sql_prefix: String,
    pub format: String,
    // False for a plan the driver fetches itself; `QueryEditor::explain` runs either kind.
    pub is_sql_prefix: bool,
    /// Running the variant executes the user's statement, so the app gates it.
    pub runs_statement: bool,
}

impl From<QueryPlan> for QueryPlanInfo {
    fn from(plan: QueryPlan) -> Self {
        Self {
            root: plan.root.into(),
            planning_time: plan.planning_time,
            execution_time: plan.execution_time,
            raw_text: plan.raw_text,
        }
    }
}

impl From<QueryPlanNode> for QueryPlanNodeInfo {
    fn from(node: QueryPlanNode) -> Self {
        Self {
            operation: node.operation,
            relation: node.relation,
            schema: node.schema,
            alias: node.alias,
            estimated_startup_cost: node.estimated_startup_cost,
            estimated_total_cost: node.estimated_total_cost,
            estimated_rows: node.estimated_rows,
            estimated_width: node.estimated_width,
            actual_startup_time: node.actual_startup_time,
            actual_total_time: node.actual_total_time,
            actual_rows: node.actual_rows,
            actual_loops: node.actual_loops,
            cost_fraction: node.cost_fraction,
            properties: node.properties.into_iter().collect(),
            warnings: node.warnings,
            reported_total_actual_rows: node.reported_total_actual_rows,
            missing_indexes: node
                .missing_indexes
                .into_iter()
                .map(QueryPlanMissingIndexInfo::from)
                .collect(),
            children: node.children.into_iter().map(QueryPlanNodeInfo::from).collect(),
        }
    }
}

impl From<QueryPlanMissingIndex> for QueryPlanMissingIndexInfo {
    fn from(index: QueryPlanMissingIndex) -> Self {
        Self {
            impact: index.impact,
            create_statement: index.create_statement,
        }
    }
}

impl From<&ExplainVariant> for ExplainVariantInfo {
    fn from(variant: &ExplainVariant) -> Self {
        Self {
            id: variant.id.to_string(),
            label: variant.label.to_string(),
            sql_prefix: variant.sql_prefix.to_string(),
            format: variant.format.as_str().to_string(),
            is_sql_prefix: matches!(variant.step, ExplainStep::SqlPrefix),
            runs_statement: variant.runs_statement(),
        }
    }
}

/// Parse an engine's EXPLAIN output into a plan tree, keyed by the variant's
/// format. None when the format has no parser or the text does not parse (the app
/// shows the raw text instead).
#[uniffi::export]
pub fn parse_query_plan(format: String, raw_text: String) -> Option<QueryPlanInfo> {
    plan::parse_then(&format, &raw_text, QueryPlanInfo::from)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum PlanUnitTag {
    Cost,
    Count,
    Milliseconds,
    Bytes,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum PlanNodeMetricTag {
    EstimatedStartupCost,
    EstimatedTotalCost,
    EstimatedRows,
    EstimatedWidth,
    ActualStartupTime,
    ActualTotalTime,
    ActualRows,
    ActualLoops,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum PlanSummaryMetricTag {
    TotalCost,
    EstimatedRows,
    PlanningTime,
    ExecutionTime,
    NodeCount,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum PlanFieldTag {
    Summary { value: PlanSummaryMetricTag },
    Metric { value: PlanNodeMetricTag },
    Property { key: String },
}

#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum PlanFieldValueTag {
    Number { value: f64 },
    Text { value: String },
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct PlanFieldChangeInfo {
    pub field: PlanFieldTag,
    pub unit: Option<PlanUnitTag>,
    pub before: Option<PlanFieldValueTag>,
    pub after: Option<PlanFieldValueTag>,
    pub delta: Option<f64>,
    pub ratio: Option<f64>,
    pub has_change: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum PlanNodeChangeKindTag {
    Added,
    Removed,
    Changed,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct PlanNodeChangeInfo {
    pub kind: PlanNodeChangeKindTag,
    pub path: String,
    pub operation: String,
    pub relation: Option<String>,
    pub schema: Option<String>,
    pub alias: Option<String>,
    pub field_changes: Vec<PlanFieldChangeInfo>,
}

#[derive(Debug, Clone, Copy, PartialEq, uniffi::Enum)]
pub enum PlanVerdictTag {
    Slower { ratio: f64 },
    Faster { ratio: f64 },
    ShapeChanged,
    ValuesChanged,
    Unchanged,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct QueryPlanDiffInfo {
    pub verdict: PlanVerdictTag,
    pub summary: Vec<PlanFieldChangeInfo>,
    pub node_changes: Vec<PlanNodeChangeInfo>,
    pub has_changes: bool,
}

impl From<PlanUnit> for PlanUnitTag {
    fn from(unit: PlanUnit) -> Self {
        match unit {
            PlanUnit::Cost => Self::Cost,
            PlanUnit::Count => Self::Count,
            PlanUnit::Milliseconds => Self::Milliseconds,
            PlanUnit::Bytes => Self::Bytes,
        }
    }
}

impl From<PlanNodeMetric> for PlanNodeMetricTag {
    fn from(metric: PlanNodeMetric) -> Self {
        match metric {
            PlanNodeMetric::EstimatedStartupCost => Self::EstimatedStartupCost,
            PlanNodeMetric::EstimatedTotalCost => Self::EstimatedTotalCost,
            PlanNodeMetric::EstimatedRows => Self::EstimatedRows,
            PlanNodeMetric::EstimatedWidth => Self::EstimatedWidth,
            PlanNodeMetric::ActualStartupTime => Self::ActualStartupTime,
            PlanNodeMetric::ActualTotalTime => Self::ActualTotalTime,
            PlanNodeMetric::ActualRows => Self::ActualRows,
            PlanNodeMetric::ActualLoops => Self::ActualLoops,
        }
    }
}

impl From<PlanSummaryMetric> for PlanSummaryMetricTag {
    fn from(metric: PlanSummaryMetric) -> Self {
        match metric {
            PlanSummaryMetric::TotalCost => Self::TotalCost,
            PlanSummaryMetric::EstimatedRows => Self::EstimatedRows,
            PlanSummaryMetric::PlanningTime => Self::PlanningTime,
            PlanSummaryMetric::ExecutionTime => Self::ExecutionTime,
            PlanSummaryMetric::NodeCount => Self::NodeCount,
        }
    }
}

impl From<PlanField> for PlanFieldTag {
    fn from(field: PlanField) -> Self {
        match field {
            PlanField::Summary(value) => Self::Summary { value: value.into() },
            PlanField::Metric(value) => Self::Metric { value: value.into() },
            PlanField::Property(key) => Self::Property { key },
        }
    }
}

impl From<PlanFieldValue> for PlanFieldValueTag {
    fn from(value: PlanFieldValue) -> Self {
        match value {
            PlanFieldValue::Number(value) => Self::Number { value },
            PlanFieldValue::Text(value) => Self::Text { value },
        }
    }
}

impl From<PlanFieldChange> for PlanFieldChangeInfo {
    fn from(change: PlanFieldChange) -> Self {
        let unit = change.field.unit().map(PlanUnitTag::from);
        let delta = change.delta();
        let ratio = change.ratio();
        let has_change = change.has_change();
        Self {
            field: change.field.into(),
            unit,
            before: change.before.map(PlanFieldValueTag::from),
            after: change.after.map(PlanFieldValueTag::from),
            delta,
            ratio,
            has_change,
        }
    }
}

impl From<PlanNodeChangeKind> for PlanNodeChangeKindTag {
    fn from(kind: PlanNodeChangeKind) -> Self {
        match kind {
            PlanNodeChangeKind::Added => Self::Added,
            PlanNodeChangeKind::Removed => Self::Removed,
            PlanNodeChangeKind::Changed => Self::Changed,
        }
    }
}

impl From<PlanNodeChange> for PlanNodeChangeInfo {
    fn from(change: PlanNodeChange) -> Self {
        Self {
            kind: change.kind.into(),
            path: change.path,
            operation: change.operation,
            relation: change.relation,
            schema: change.schema,
            alias: change.alias,
            field_changes: change.field_changes.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<PlanVerdict> for PlanVerdictTag {
    fn from(verdict: PlanVerdict) -> Self {
        match verdict {
            PlanVerdict::Slower { ratio } => Self::Slower { ratio },
            PlanVerdict::Faster { ratio } => Self::Faster { ratio },
            PlanVerdict::ShapeChanged => Self::ShapeChanged,
            PlanVerdict::ValuesChanged => Self::ValuesChanged,
            PlanVerdict::Unchanged => Self::Unchanged,
        }
    }
}

impl From<QueryPlanDiff> for QueryPlanDiffInfo {
    fn from(diff: QueryPlanDiff) -> Self {
        let has_changes = diff.has_changes();
        Self {
            verdict: diff.verdict.into(),
            summary: diff.summary.into_iter().map(Into::into).collect(),
            node_changes: diff.node_changes.into_iter().map(Into::into).collect(),
            has_changes,
        }
    }
}

/// Compare two EXPLAIN plans directly from raw text. Returns None when either
/// text fails to parse for `format`, so the app can show a raw line diff instead.
#[uniffi::export]
pub fn compare_query_plans(format: String, baseline_raw: String, current_raw: String) -> Option<QueryPlanDiffInfo> {
    // Inside both parses, whose stacks are deep enough to walk and drop the trees.
    plan::parse_then(&format, &baseline_raw, |baseline| {
        plan::parse_then(&format, &current_raw, |current| {
            QueryPlanDiff::compare(&baseline, &current).into()
        })
    })?
}

#[cfg(all(test, feature = "engines"))]
mod tests {
    use super::*;

    #[test]
    fn a_variant_crosses_with_what_it_runs() {
        let driver_plans = crate::drivers::registry()
            .get("mssql")
            .expect("SQL Server")
            .explain_variants();
        let variants: Vec<ExplainVariantInfo> = driver_plans.iter().map(ExplainVariantInfo::from).collect();

        let ids: Vec<&str> = variants.iter().map(|variant| variant.id.as_str()).collect();
        assert_eq!(ids, ["estimated", "actual"]);
        assert!(variants.iter().all(|variant| !variant.is_sql_prefix));
        assert!(variants.iter().all(|variant| variant.format == "sqlServerShowplanXML"));
        assert!(!variants[0].runs_statement);
        assert!(variants[1].runs_statement);
    }

    #[test]
    fn parse_builds_a_tree_for_a_known_format() {
        let plan = parse_query_plan("sqliteQueryPlan".to_string(), "2\t0\t0\tSCAN TABLE t".to_string());
        assert_eq!(plan.map(|plan| plan.root.operation), Some("SCAN TABLE t".to_string()));
    }

    #[test]
    fn parse_returns_none_for_an_unknown_format() {
        assert!(parse_query_plan("plainText".to_string(), "anything".to_string()).is_none());
    }

    #[test]
    fn compare_reports_shape_change_and_falls_back_on_unparseable_text() {
        let diff = compare_query_plans(
            "sqliteQueryPlan".to_owned(),
            "2\t0\t0\tSCAN people".to_owned(),
            "2\t0\t0\tSEARCH people USING INDEX idx_name (name=?)".to_owned(),
        )
        .expect("diff");
        assert_eq!(diff.verdict, PlanVerdictTag::ShapeChanged);
        assert!(diff.has_changes);
        assert_eq!(diff.node_changes.len(), 2);

        assert!(compare_query_plans("plainText".to_owned(), "a".to_owned(), "b".to_owned()).is_none());
        assert!(compare_query_plans("postgresJson".to_owned(), "bad".to_owned(), "[]".to_owned()).is_none());
    }

    #[test]
    fn a_text_plan_of_several_lines_is_compared_line_by_line() {
        let before = "3\t0\t0\tSCAN people\n8\t0\t0\tSCAN orders";
        let after = "3\t0\t0\tSCAN people\n8\t0\t0\tSEARCH orders USING INDEX by_person (person=?)";
        let compared = |baseline: &str, current: &str| {
            compare_query_plans("sqliteQueryPlan".to_owned(), baseline.to_owned(), current.to_owned()).expect("diff")
        };

        assert_eq!(compared(before, before).verdict, PlanVerdictTag::Unchanged);
        let changed = compared(before, after);
        assert_eq!(changed.verdict, PlanVerdictTag::ShapeChanged);
        assert_eq!(
            changed.node_changes.len(),
            2,
            "the unchanged scan of people was reported"
        );
    }

    #[test]
    fn a_plan_255_nodes_deep_crosses_whole() {
        let mut node = r#"{"Node Type": "Result"}"#.to_owned();
        for _ in 1..255 {
            node = format!(r#"{{"Node Type": "Nested Loop", "Plans": [{node}]}}"#);
        }

        let plan = parse_query_plan("postgresJson".to_owned(), format!(r#"[{{"Plan": {node}}}]"#)).expect("a plan");

        let mut node = &plan.root;
        let mut levels = 1;
        while let Some(child) = node.children.first() {
            node = child;
            levels += 1;
        }
        assert_eq!(levels, 255);
    }
}
