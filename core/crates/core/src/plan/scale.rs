use super::{QueryPlan, QueryPlanNode};

/// What the bar beside each step of a plan shows. Both are the step's own: one
/// that counted the steps below it would make the root the largest in every plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PlanMetric {
    SelfCost,
    EstimatedRows,
}

/// The figures of a whole plan that a step is measured against.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PlanScale {
    has_cost: bool,
    largest_rows: Option<i64>,
    // Child indexes from the root down.
    costliest: Option<Vec<usize>>,
}

impl PlanScale {
    pub fn of(plan: &QueryPlan) -> Self {
        let mut scale = Self::default();
        let mut largest_share = 0.0;
        let mut waiting = vec![(&plan.root, Vec::new())];
        while let Some((node, path)) = waiting.pop() {
            for (index, child) in node.children.iter().enumerate().rev() {
                let mut child_path = path.clone();
                child_path.push(index);
                waiting.push((child, child_path));
            }
            scale.largest_rows = scale.largest_rows.max(node.estimated_rows);
            scale.has_cost |= node.cost_fraction.is_some();
            if let Some(share) = node.cost_fraction.filter(|share| *share > largest_share) {
                largest_share = share;
                scale.costliest = Some(path);
            }
        }
        scale
    }

    /// The metrics the plan reports, the default one first.
    pub fn metrics(&self) -> Vec<PlanMetric> {
        [
            (PlanMetric::SelfCost, self.has_cost),
            (PlanMetric::EstimatedRows, self.largest_rows.is_some()),
        ]
        .into_iter()
        .filter_map(|(metric, reported)| reported.then_some(metric))
        .collect()
    }

    /// How large `node` is in `0.0..=1.0`: its part of the plan's whole cost, or
    /// its rows next to the step with the most. Rows add up to no whole, since a
    /// step reports again the rows it got from the one below. `None` when the
    /// step does not report the metric.
    pub fn share(&self, node: &QueryPlanNode, metric: PlanMetric) -> Option<f64> {
        match metric {
            PlanMetric::SelfCost => node.cost_fraction.map(|share| share.clamp(0.0, 1.0)),
            PlanMetric::EstimatedRows => {
                let rows = node.estimated_rows?;
                let largest = self.largest_rows.filter(|largest| *largest > 0);
                Some(largest.map_or(0.0, |largest| (rows as f64 / largest as f64).clamp(0.0, 1.0)))
            }
        }
    }

    /// Whether the step at `path`, child indexes from the root down, costs the
    /// most. The first of several that cost the same.
    pub fn is_costliest(&self, path: &[usize]) -> bool {
        self.costliest.as_deref() == Some(path)
    }
}

/// The text the plan parsers read, from the rows an engine answered with: a tab
/// between two cells, a line break between two rows.
pub fn plan_text(rows: &[Vec<String>]) -> String {
    rows.iter().map(|row| row.join("\t")).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(cost: f64, rows: i64, children: Vec<QueryPlanNode>) -> QueryPlanNode {
        QueryPlanNode {
            operation: "Step".to_owned(),
            estimated_total_cost: Some(cost),
            estimated_rows: Some(rows),
            children,
            ..QueryPlanNode::default()
        }
    }

    fn plan_of(root: QueryPlanNode) -> QueryPlan {
        let mut plan = QueryPlan {
            root,
            planning_time: None,
            execution_time: None,
            raw_text: String::new(),
        };
        plan.compute_cost_fractions();
        plan
    }

    #[test]
    fn each_metric_is_offered_only_when_the_plan_reports_it() {
        let both = plan_of(step(5.0, 10, Vec::new()));
        let rows = plan_of(QueryPlanNode {
            estimated_rows: Some(0),
            ..QueryPlanNode::default()
        });
        let neither = plan_of(QueryPlanNode::default());

        assert_eq!(
            PlanScale::of(&both).metrics(),
            [PlanMetric::SelfCost, PlanMetric::EstimatedRows]
        );
        assert_eq!(PlanScale::of(&rows).metrics(), [PlanMetric::EstimatedRows]);
        assert!(PlanScale::of(&neither).metrics().is_empty());
    }

    #[test]
    fn a_step_is_measured_by_its_own_cost_and_against_the_most_rows() {
        let plan = plan_of(step(
            100.0,
            50,
            vec![step(20.0, 200, Vec::new()), step(60.0, 0, Vec::new())],
        ));
        let scale = PlanScale::of(&plan);
        let shares = |node: &QueryPlanNode| {
            [PlanMetric::SelfCost, PlanMetric::EstimatedRows].map(|metric| scale.share(node, metric))
        };

        assert_eq!(shares(&plan.root), [Some(0.2), Some(0.25)]);
        assert_eq!(shares(&plan.root.children[0]), [Some(0.2), Some(1.0)]);
        assert_eq!(shares(&plan.root.children[1]), [Some(0.6), Some(0.0)]);
        assert_eq!(shares(&QueryPlanNode::default()), [None, None]);
    }

    #[test]
    fn the_costliest_step_is_the_first_of_those_that_cost_the_most() {
        let tied = plan_of(step(
            80.0,
            1,
            vec![step(40.0, 1, vec![step(0.0, 1, Vec::new())]), step(40.0, 1, Vec::new())],
        ));
        let scale = PlanScale::of(&tied);

        assert!(scale.is_costliest(&[0]));
        assert!(!scale.is_costliest(&[1]));
        assert!(!scale.is_costliest(&[]));

        let free = PlanScale::of(&plan_of(QueryPlanNode::default()));
        assert!(!free.is_costliest(&[]));
    }

    #[test]
    fn plan_text_keeps_cells_and_rows_apart() {
        let row = |cells: &[&str]| cells.iter().map(|cell| (*cell).to_owned()).collect::<Vec<_>>();

        assert_eq!(plan_text(&[]), "");
        assert_eq!(
            plan_text(&[row(&["2", "0", "SCAN t"]), row(&["5", "2", "USE TEMP B-TREE"])]),
            "2\t0\tSCAN t\n5\t2\tUSE TEMP B-TREE"
        );
    }
}
