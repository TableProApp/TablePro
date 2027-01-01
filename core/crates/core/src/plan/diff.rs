//! Pure diff between two parsed [`QueryPlan`] trees.
//!
//! Siblings are aligned by their semantic identity (operation, schema, relation,
//! alias, and structural properties such as join type or index name) rather than
//! position, so inserting a node between two unchanged ones reports one addition.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use super::model::{NOISE, QueryPlan, QueryPlanNode};

/// Two runs of an unchanged plan differ by a few percent on timing alone.
/// Below this ratio, timing jitter is ignored instead of reported as a change.
pub const NOISE_RATIO: f64 = 1.15;

/// Properties that identify what kind of node this is rather than how it performed.
const IDENTIFYING_PROPERTY_KEYS: &[&str] = &[
    "CTE Name",
    "Index Name",
    "Join Type",
    "Parent Relationship",
    "Strategy",
    "Subplan Name",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PlanUnit {
    Cost,
    Count,
    Milliseconds,
    Bytes,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PlanNodeMetric {
    EstimatedStartupCost,
    EstimatedTotalCost,
    EstimatedRows,
    EstimatedWidth,
    ActualStartupTime,
    ActualTotalTime,
    ActualRows,
    ActualLoops,
}

impl PlanNodeMetric {
    pub const ALL: [Self; 8] = [
        Self::EstimatedStartupCost,
        Self::EstimatedTotalCost,
        Self::EstimatedRows,
        Self::EstimatedWidth,
        Self::ActualStartupTime,
        Self::ActualTotalTime,
        Self::ActualRows,
        Self::ActualLoops,
    ];

    pub const fn unit(self) -> PlanUnit {
        match self {
            Self::EstimatedStartupCost | Self::EstimatedTotalCost => PlanUnit::Cost,
            Self::EstimatedRows | Self::ActualRows | Self::ActualLoops => PlanUnit::Count,
            Self::EstimatedWidth => PlanUnit::Bytes,
            Self::ActualStartupTime | Self::ActualTotalTime => PlanUnit::Milliseconds,
        }
    }

    pub fn value_of(self, node: &QueryPlanNode) -> Option<f64> {
        match self {
            Self::EstimatedStartupCost => node.estimated_startup_cost,
            Self::EstimatedTotalCost => node.estimated_total_cost,
            Self::EstimatedRows => node.estimated_rows.map(|v| v as f64),
            Self::EstimatedWidth => node.estimated_width.map(|v| v as f64),
            Self::ActualStartupTime => node.actual_startup_time,
            Self::ActualTotalTime => node.actual_total_time,
            Self::ActualRows => node.actual_rows.map(|v| v as f64),
            Self::ActualLoops => node.actual_loops.map(|v| v as f64),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PlanSummaryMetric {
    TotalCost,
    EstimatedRows,
    PlanningTime,
    ExecutionTime,
    NodeCount,
}

impl PlanSummaryMetric {
    pub const ALL: [Self; 5] = [
        Self::TotalCost,
        Self::EstimatedRows,
        Self::PlanningTime,
        Self::ExecutionTime,
        Self::NodeCount,
    ];

    pub const fn unit(self) -> PlanUnit {
        match self {
            Self::TotalCost => PlanUnit::Cost,
            Self::EstimatedRows | Self::NodeCount => PlanUnit::Count,
            Self::PlanningTime | Self::ExecutionTime => PlanUnit::Milliseconds,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PlanField {
    Summary(PlanSummaryMetric),
    Metric(PlanNodeMetric),
    Property(String),
}

impl PlanField {
    pub const fn unit(&self) -> Option<PlanUnit> {
        match self {
            Self::Summary(metric) => Some(metric.unit()),
            Self::Metric(metric) => Some(metric.unit()),
            Self::Property(_) => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum PlanFieldValue {
    Number(f64),
    Text(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlanFieldChange {
    pub field: PlanField,
    pub before: Option<PlanFieldValue>,
    pub after: Option<PlanFieldValue>,
}

impl PlanFieldChange {
    pub fn has_change(&self) -> bool {
        self.before != self.after
    }

    pub fn delta(&self) -> Option<f64> {
        match (&self.before, &self.after) {
            (Some(PlanFieldValue::Number(before)), Some(PlanFieldValue::Number(after))) => Some(after - before),
            _ => None,
        }
    }

    pub fn ratio(&self) -> Option<f64> {
        match (&self.before, &self.after) {
            (Some(PlanFieldValue::Number(before)), Some(PlanFieldValue::Number(after)))
                if *before > 0.0 && before.is_finite() && after.is_finite() =>
            {
                let ratio = after / before;
                ratio.is_finite().then_some(ratio)
            }
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PlanNodeChangeKind {
    Added,
    Removed,
    Changed,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlanNodeChange {
    pub kind: PlanNodeChangeKind,
    pub path: String,
    pub operation: String,
    pub relation: Option<String>,
    pub schema: Option<String>,
    pub alias: Option<String>,
    pub field_changes: Vec<PlanFieldChange>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PlanVerdict {
    Slower { ratio: f64 },
    Faster { ratio: f64 },
    ShapeChanged,
    ValuesChanged,
    Unchanged,
}

#[derive(Debug, Clone, PartialEq)]
pub struct QueryPlanDiff {
    pub verdict: PlanVerdict,
    pub summary: Vec<PlanFieldChange>,
    pub node_changes: Vec<PlanNodeChange>,
}

impl QueryPlanDiff {
    pub fn has_changes(&self) -> bool {
        self.verdict != PlanVerdict::Unchanged
    }

    pub fn compare(baseline: &QueryPlan, current: &QueryPlan) -> Self {
        let summary = summary_changes(baseline, current);
        let mut node_changes = Vec::new();
        compare_roots(&baseline.root, &current.root, &mut node_changes);
        let verdict = compute_verdict(&summary, &node_changes);
        Self {
            verdict,
            summary,
            node_changes,
        }
    }
}

fn compute_verdict(summary: &[PlanFieldChange], node_changes: &[PlanNodeChange]) -> PlanVerdict {
    let exec_ratio = summary
        .iter()
        .find(|change| change.field == PlanField::Summary(PlanSummaryMetric::ExecutionTime))
        .and_then(PlanFieldChange::ratio);
    if let Some(ratio) = exec_ratio {
        if ratio >= NOISE_RATIO {
            return PlanVerdict::Slower { ratio };
        }
        if ratio > 0.0 && ratio <= 1.0 / NOISE_RATIO {
            let speedup = 1.0 / ratio;
            if speedup.is_finite() {
                return PlanVerdict::Faster { ratio: speedup };
            }
        }
    }
    if node_changes
        .iter()
        .any(|change| change.kind != PlanNodeChangeKind::Changed)
    {
        return PlanVerdict::ShapeChanged;
    }
    if !node_changes.is_empty() || summary.iter().any(is_meaningful) {
        return PlanVerdict::ValuesChanged;
    }
    PlanVerdict::Unchanged
}

fn is_meaningful(change: &PlanFieldChange) -> bool {
    if !change.has_change() {
        return false;
    }
    if change.field.unit() != Some(PlanUnit::Milliseconds) {
        return true;
    }
    match change.ratio() {
        Some(ratio) => ratio >= NOISE_RATIO || ratio <= 1.0 / NOISE_RATIO,
        None => true,
    }
}

fn summary_changes(baseline: &QueryPlan, current: &QueryPlan) -> Vec<PlanFieldChange> {
    let entries = [
        (
            PlanSummaryMetric::TotalCost,
            baseline.root.estimated_total_cost,
            current.root.estimated_total_cost,
        ),
        (
            PlanSummaryMetric::EstimatedRows,
            baseline.root.estimated_rows.map(|v| v as f64),
            current.root.estimated_rows.map(|v| v as f64),
        ),
        (
            PlanSummaryMetric::PlanningTime,
            baseline.planning_time,
            current.planning_time,
        ),
        (
            PlanSummaryMetric::ExecutionTime,
            baseline.execution_time,
            current.execution_time,
        ),
        (
            PlanSummaryMetric::NodeCount,
            Some(node_count(&baseline.root) as f64),
            Some(node_count(&current.root) as f64),
        ),
    ];
    entries
        .into_iter()
        .map(|(metric, before, after)| PlanFieldChange {
            field: PlanField::Summary(metric),
            before: before.map(PlanFieldValue::Number),
            after: after.map(PlanFieldValue::Number),
        })
        .collect()
}

fn node_count(node: &QueryPlanNode) -> usize {
    node.children.iter().fold(1usize, |acc, child| acc + node_count(child))
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct NodeKey {
    operation: String,
    schema: Option<String>,
    relation: Option<String>,
    alias: Option<String>,
    identifiers: Vec<String>,
}

struct KeyedNode<'a> {
    node: &'a QueryPlanNode,
    key: NodeKey,
    occurrence: usize,
}

fn node_key(node: &QueryPlanNode) -> NodeKey {
    let identifiers = node
        .properties
        .iter()
        .filter(|(key, _)| IDENTIFYING_PROPERTY_KEYS.contains(&key.as_str()))
        .map(|(key, value)| format!("{key}={value}"))
        .collect();
    NodeKey {
        operation: node.operation.clone(),
        schema: node.schema.clone(),
        relation: node.relation.clone(),
        alias: node.alias.clone(),
        identifiers,
    }
}

fn keyed(nodes: &[QueryPlanNode]) -> Vec<KeyedNode<'_>> {
    let mut seen: HashMap<NodeKey, usize> = HashMap::new();
    nodes
        .iter()
        .map(|node| {
            let key = node_key(node);
            let occurrence = seen.entry(key.clone()).or_insert(0);
            *occurrence += 1;
            KeyedNode {
                node,
                key,
                occurrence: *occurrence,
            }
        })
        .collect()
}

fn path_component(keyed: &KeyedNode<'_>) -> String {
    let mut part = keyed.node.operation.clone();
    if let Some(relation) = keyed.node.relation.as_deref().filter(|r| !r.is_empty()) {
        part.push('[');
        part.push_str(relation);
        part.push(']');
    }
    if let Some(alias) = keyed
        .node
        .alias
        .as_deref()
        .filter(|a| !a.is_empty() && Some(*a) != keyed.node.relation.as_deref())
    {
        part.push('(');
        part.push_str(alias);
        part.push(')');
    }
    let escaped = part.replace('/', "\u{2215}");
    format!("{escaped}#{}", keyed.occurrence)
}

fn compare_roots(baseline: &QueryPlanNode, current: &QueryPlanNode, changes: &mut Vec<PlanNodeChange>) {
    let base_keyed = KeyedNode {
        node: baseline,
        key: node_key(baseline),
        occurrence: 1,
    };
    let curr_keyed = KeyedNode {
        node: current,
        key: node_key(current),
        occurrence: 1,
    };
    if base_keyed.key != curr_keyed.key {
        append_subtree(
            baseline,
            PlanNodeChangeKind::Removed,
            &path_component(&base_keyed),
            changes,
        );
        append_subtree(
            current,
            PlanNodeChangeKind::Added,
            &path_component(&curr_keyed),
            changes,
        );
        return;
    }
    compare_matched(baseline, current, &path_component(&curr_keyed), changes);
}

fn compare_matched(baseline: &QueryPlanNode, current: &QueryPlanNode, path: &str, changes: &mut Vec<PlanNodeChange>) {
    let field_changes = changed_fields(baseline, current);
    if !field_changes.is_empty() {
        changes.push(PlanNodeChange {
            kind: PlanNodeChangeKind::Changed,
            path: path.to_owned(),
            operation: current.operation.clone(),
            relation: current.relation.clone(),
            schema: current.schema.clone(),
            alias: current.alias.clone(),
            field_changes,
        });
    }

    let base_children = keyed(&baseline.children);
    let curr_children = keyed(&current.children);
    let alignment = align_children(&base_children, &curr_children);

    for offset in alignment.removed {
        let child = &base_children[offset];
        append_subtree(
            child.node,
            PlanNodeChangeKind::Removed,
            &format!("{path}/{}", path_component(child)),
            changes,
        );
    }
    for offset in alignment.inserted {
        let child = &curr_children[offset];
        append_subtree(
            child.node,
            PlanNodeChangeKind::Added,
            &format!("{path}/{}", path_component(child)),
            changes,
        );
    }
    for (base_idx, curr_idx) in alignment.matches {
        let child = &curr_children[curr_idx];
        compare_matched(
            base_children[base_idx].node,
            child.node,
            &format!("{path}/{}", path_component(child)),
            changes,
        );
    }
}

struct Alignment {
    matches: Vec<(usize, usize)>,
    removed: Vec<usize>,
    inserted: Vec<usize>,
}

// Guard against quadratic DP memory on pathological sibling lists.
const MAX_LCS_CELLS: usize = 250_000;

fn align_children(baseline: &[KeyedNode<'_>], current: &[KeyedNode<'_>]) -> Alignment {
    let rows = baseline.len();
    let cols = current.len();
    if rows * cols > MAX_LCS_CELLS {
        return align_prefix(baseline, current);
    }
    let width = cols + 1;
    let mut table = vec![0usize; (rows + 1) * width];
    for r in (0..rows).rev() {
        for c in (0..cols).rev() {
            table[r * width + c] = if baseline[r].key == current[c].key {
                table[(r + 1) * width + (c + 1)] + 1
            } else {
                table[(r + 1) * width + c].max(table[r * width + (c + 1)])
            };
        }
    }

    let mut matches = Vec::new();
    let mut removed = Vec::new();
    let mut inserted = Vec::new();
    let (mut r, mut c) = (0, 0);
    while r < rows && c < cols {
        if baseline[r].key == current[c].key {
            matches.push((r, c));
            r += 1;
            c += 1;
        } else if table[(r + 1) * width + c] >= table[r * width + (c + 1)] {
            removed.push(r);
            r += 1;
        } else {
            inserted.push(c);
            c += 1;
        }
    }
    removed.extend(r..rows);
    inserted.extend(c..cols);
    Alignment {
        matches,
        removed,
        inserted,
    }
}

fn align_prefix(baseline: &[KeyedNode<'_>], current: &[KeyedNode<'_>]) -> Alignment {
    let shared = baseline
        .iter()
        .zip(current.iter())
        .take_while(|(a, b)| a.key == b.key)
        .count();
    Alignment {
        matches: (0..shared).map(|i| (i, i)).collect(),
        removed: (shared..baseline.len()).collect(),
        inserted: (shared..current.len()).collect(),
    }
}

fn append_subtree(node: &QueryPlanNode, kind: PlanNodeChangeKind, path: &str, changes: &mut Vec<PlanNodeChange>) {
    let field_changes = fields_of(node)
        .into_iter()
        .map(|(field, value)| PlanFieldChange {
            field,
            before: (kind == PlanNodeChangeKind::Removed).then(|| value.clone()),
            after: (kind == PlanNodeChangeKind::Added).then_some(value),
        })
        .collect();
    changes.push(PlanNodeChange {
        kind,
        path: path.to_owned(),
        operation: node.operation.clone(),
        relation: node.relation.clone(),
        schema: node.schema.clone(),
        alias: node.alias.clone(),
        field_changes,
    });
    for child in keyed(&node.children) {
        append_subtree(child.node, kind, &format!("{path}/{}", path_component(&child)), changes);
    }
}

fn changed_fields(baseline: &QueryPlanNode, current: &QueryPlanNode) -> Vec<PlanFieldChange> {
    let mut before = fields_of(baseline);
    let mut after = fields_of(current);
    let keys: BTreeSet<PlanField> = before.keys().chain(after.keys()).cloned().collect();
    keys.into_iter()
        .filter_map(|field| {
            let change = PlanFieldChange {
                before: before.remove(&field),
                after: after.remove(&field),
                field,
            };
            change.has_change().then_some(change)
        })
        .collect()
}

// Reads `properties` directly rather than `visible_properties`, which hides "0" and "false".
// `Rows Removed by Filter` dropping from 1000 to 0 is a value change, not a removal.
fn fields_of(node: &QueryPlanNode) -> BTreeMap<PlanField, PlanFieldValue> {
    let mut fields = BTreeMap::new();
    for metric in PlanNodeMetric::ALL {
        if let Some(value) = metric.value_of(node) {
            fields.insert(PlanField::Metric(metric), PlanFieldValue::Number(value));
        }
    }
    for (key, value) in &node.properties {
        if !NOISE.contains(&key.as_str()) {
            fields.insert(PlanField::Property(key.clone()), PlanFieldValue::Text(value.clone()));
        }
    }
    fields
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(operation: &str, relation: Option<&str>, children: Vec<QueryPlanNode>) -> QueryPlanNode {
        QueryPlanNode {
            operation: operation.to_owned(),
            relation: relation.map(str::to_owned),
            children,
            ..Default::default()
        }
    }

    fn plan(root: QueryPlanNode, execution_time: Option<f64>) -> QueryPlan {
        QueryPlan {
            root,
            planning_time: None,
            execution_time,
            raw_text: String::new(),
        }
    }

    #[test]
    fn unchanged_plan_reports_no_change() {
        let p = plan(node("Seq Scan", Some("users"), vec![]), None);
        let diff = QueryPlanDiff::compare(&p, &p);
        assert_eq!(diff.verdict, PlanVerdict::Unchanged);
        assert!(diff.node_changes.is_empty());
        assert!(!diff.has_changes());
        assert_eq!(diff.summary.len(), PlanSummaryMetric::ALL.len());
        assert!(diff.summary.iter().all(|c| !c.has_change()));
    }

    #[test]
    fn small_timing_difference_is_noise() {
        let before = plan(node("Seq Scan", Some("users"), vec![]), Some(100.0));
        let after = plan(node("Seq Scan", Some("users"), vec![]), Some(105.0));
        assert_eq!(QueryPlanDiff::compare(&before, &after).verdict, PlanVerdict::Unchanged);
    }

    #[test]
    fn slowdown_and_speedup_report_ratios() {
        let slow_base = plan(node("Seq Scan", Some("users"), vec![]), Some(100.0));
        let slow_curr = plan(node("Seq Scan", Some("users"), vec![]), Some(400.0));
        match QueryPlanDiff::compare(&slow_base, &slow_curr).verdict {
            PlanVerdict::Slower { ratio } => assert!((ratio - 4.0).abs() < 0.001),
            other => panic!("expected slower, got {other:?}"),
        }

        let fast_curr = plan(node("Index Scan", Some("users"), vec![]), Some(100.0));
        match QueryPlanDiff::compare(&slow_curr, &fast_curr).verdict {
            PlanVerdict::Faster { ratio } => assert!((ratio - 4.0).abs() < 0.001),
            other => panic!("expected faster, got {other:?}"),
        }

        let zero_curr = plan(node("Index Scan", Some("users"), vec![]), Some(0.0));
        assert_eq!(
            QueryPlanDiff::compare(&slow_base, &zero_curr).verdict,
            PlanVerdict::ShapeChanged
        );
    }

    #[test]
    fn replaced_scan_and_inserted_sibling_match_minimally() {
        let before = plan(node("Limit", None, vec![node("Seq Scan", Some("users"), vec![])]), None);
        let after = plan(
            node("Limit", None, vec![node("Index Scan", Some("users"), vec![])]),
            None,
        );
        let diff = QueryPlanDiff::compare(&before, &after);
        assert_eq!(diff.verdict, PlanVerdict::ShapeChanged);
        assert_eq!(diff.node_changes.len(), 2);

        let sib_before = plan(
            node(
                "Append",
                None,
                vec![node("Seq Scan", Some("a"), vec![]), node("Seq Scan", Some("c"), vec![])],
            ),
            None,
        );
        let sib_after = plan(
            node(
                "Append",
                None,
                vec![
                    node("Seq Scan", Some("a"), vec![]),
                    node("Seq Scan", Some("b"), vec![]),
                    node("Seq Scan", Some("c"), vec![]),
                ],
            ),
            None,
        );
        let sib_diff = QueryPlanDiff::compare(&sib_before, &sib_after);
        assert_eq!(sib_diff.node_changes.len(), 1);
        assert_eq!(sib_diff.node_changes[0].kind, PlanNodeChangeKind::Added);
        assert_eq!(sib_diff.node_changes[0].relation.as_deref(), Some("b"));
    }

    #[test]
    fn repeated_siblings_keep_distinct_paths_and_subtrees_report_every_node() {
        let before = plan(
            node(
                "Append",
                None,
                vec![node("Seq Scan", Some("a"), vec![]), node("Seq Scan", Some("a"), vec![])],
            ),
            None,
        );
        let after = plan(node("Append", None, vec![node("Seq Scan", Some("a"), vec![])]), None);
        let diff = QueryPlanDiff::compare(&before, &after);
        assert_eq!(diff.node_changes.len(), 1);
        assert_eq!(diff.node_changes[0].kind, PlanNodeChangeKind::Removed);
        assert!(diff.node_changes[0].path.ends_with("#2"));

        let tree_before = plan(
            node(
                "Append",
                None,
                vec![node(
                    "Hash Join",
                    None,
                    vec![node("Seq Scan", Some("a"), vec![]), node("Seq Scan", Some("b"), vec![])],
                )],
            ),
            None,
        );
        let tree_after = plan(node("Append", None, vec![]), None);
        let tree_diff = QueryPlanDiff::compare(&tree_before, &tree_after);
        assert_eq!(tree_diff.node_changes.len(), 3);
        assert!(
            tree_diff
                .node_changes
                .iter()
                .all(|c| c.kind == PlanNodeChangeKind::Removed)
        );
    }

    #[test]
    fn property_falling_to_zero_is_a_value_change_and_noise_is_ignored() {
        let mut before_node = node("Seq Scan", Some("users"), vec![]);
        before_node
            .properties
            .insert("Rows Removed by Filter".to_owned(), "1000".to_owned());
        before_node
            .properties
            .insert("Parallel Aware".to_owned(), "false".to_owned());
        before_node.estimated_total_cost = Some(52_000_000.0);

        let mut after_node = node("Seq Scan", Some("users"), vec![]);
        after_node
            .properties
            .insert("Rows Removed by Filter".to_owned(), "0".to_owned());
        after_node
            .properties
            .insert("Parallel Aware".to_owned(), "true".to_owned());
        after_node.estimated_total_cost = Some(61_000_000.0);

        let diff = QueryPlanDiff::compare(&plan(before_node, None), &plan(after_node, None));
        assert_eq!(diff.verdict, PlanVerdict::ValuesChanged);
        assert_eq!(diff.node_changes.len(), 1);
        let change = &diff.node_changes[0];
        let cost = change
            .field_changes
            .iter()
            .find(|c| c.field == PlanField::Metric(PlanNodeMetric::EstimatedTotalCost))
            .expect("cost change");
        assert_eq!(cost.delta(), Some(9_000_000.0));
        let filter = change
            .field_changes
            .iter()
            .find(|c| c.field == PlanField::Property("Rows Removed by Filter".to_owned()))
            .expect("filter change");
        assert_eq!(filter.before, Some(PlanFieldValue::Text("1000".to_owned())));
        assert_eq!(filter.after, Some(PlanFieldValue::Text("0".to_owned())));
        assert!(
            !change
                .field_changes
                .iter()
                .any(|c| c.field == PlanField::Property("Parallel Aware".to_owned()))
        );
    }
}
