use std::sync::Arc;

use async_trait::async_trait;
use tablepro_core::column::{ColumnKind, ColumnType, ReadForm, ResultColumn};
use tablepro_core::plan::{ExplainPlanFormat, ExplainVariant};
use tablepro_core::{
    DriverError, ResultBatch, ResultEvent, ResultSink, SinkFlow, Truncation, UnsupportedFeature, Value,
};

pub(crate) const VARIANTS: &[ExplainVariant] = &[
    ExplainVariant::driver(
        Showplan::Estimated.id(),
        "Estimated Plan",
        ExplainPlanFormat::SQL_SERVER_SHOWPLAN_XML,
        false,
    ),
    ExplainVariant::driver(
        Showplan::Actual.id(),
        "Actual Plan",
        ExplainPlanFormat::SQL_SERVER_SHOWPLAN_XML,
        true,
    ),
];

// The column SQL Server names a plan's result set, which the plan carries as its own.
pub(crate) const PLAN_COLUMN: &str = "Microsoft SQL Server 2005 XML Showplan";
const DOCUMENT_START: &str = "<ShowPlanXML";

// Each SET must be the only statement in its batch, and stays on the session until turned off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Showplan {
    Estimated,
    Actual,
}

impl Showplan {
    pub(crate) const fn id(self) -> &'static str {
        match self {
            Self::Estimated => "estimated",
            Self::Actual => "actual",
        }
    }

    pub(crate) fn of(variant: &ExplainVariant) -> Option<Self> {
        [Self::Estimated, Self::Actual]
            .into_iter()
            .find(|showplan| showplan.id() == variant.id)
    }

    pub(crate) fn on(self) -> &'static str {
        match self {
            Self::Estimated => "SET SHOWPLAN_XML ON",
            Self::Actual => "SET STATISTICS XML ON",
        }
    }

    pub(crate) fn off(self) -> &'static str {
        match self {
            Self::Estimated => "SET SHOWPLAN_XML OFF",
            Self::Actual => "SET STATISTICS XML OFF",
        }
    }

    // An actual plan also carries the statement's own results, which can be plan XML read from the plan cache, so
    // the server's plan column wins; a set named otherwise counts only when none carries that name.
    pub(crate) fn documents(self, sets: &[PlanSet]) -> Result<Vec<String>, DriverError> {
        let candidates: Vec<&PlanSet> = sets
            .iter()
            .filter(|set| set.single_column && set.rows.iter().any(|row| row.starts_with(DOCUMENT_START)))
            .collect();
        let named: Vec<&PlanSet> = candidates
            .iter()
            .copied()
            .filter(|set| set.column.eq_ignore_ascii_case(PLAN_COLUMN))
            .collect();
        let chosen = match self {
            Self::Actual if !named.is_empty() => named,
            _ => candidates,
        };
        let documents: Vec<String> = chosen
            .into_iter()
            .flat_map(|set| set.rows.iter())
            .filter(|row| row.starts_with(DOCUMENT_START))
            .cloned()
            .collect();
        if documents.is_empty() {
            return Err(DriverError::Unsupported {
                feature: UnsupportedFeature::QueryPlan,
            });
        }
        Ok(documents)
    }
}

// One result set the planned statement returned: its first column's name and the text of that column per row kept.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct PlanSet {
    pub(crate) column: String,
    pub(crate) single_column: bool,
    pub(crate) rows: Vec<String>,
}

// What the planned batch sends, kept for the plan rather than shown.
#[derive(Debug, Default)]
pub(crate) struct PlanCollector {
    pub(crate) sets: Vec<PlanSet>,
}

#[async_trait]
impl ResultSink for PlanCollector {
    async fn accept(&mut self, event: ResultEvent) -> SinkFlow {
        match event {
            ResultEvent::ResultSetStarted { columns } => self.sets.push(PlanSet {
                column: columns.first().map(|column| column.name.clone()).unwrap_or_default(),
                single_column: columns.len() == 1,
                rows: Vec::new(),
            }),
            ResultEvent::Rows(batch) => {
                if let Some(set) = self.sets.last_mut() {
                    set.rows.extend(batch.rows().filter_map(|row| match row.first() {
                        Some(Value::Text(text)) => Some(text.clone()),
                        _ => None,
                    }));
                }
            }
            _ => {}
        }
        SinkFlow::Continue
    }
}

// The plan as one result set of documents, one per row, which the showplan parser reads joined.
pub(crate) async fn send(sink: &mut dyn ResultSink, documents: Vec<String>) -> SinkFlow {
    let column = ResultColumn::new(
        PLAN_COLUMN,
        ColumnType {
            name: "xml".to_owned(),
            kind: ColumnKind::Xml,
            catalog: None,
            dynamic_storage: false,
            read_form: ReadForm::Native,
        },
    );
    let started = ResultEvent::ResultSetStarted {
        columns: Arc::from([column]),
    };
    if sink.accept(started).await == SinkFlow::ConsumerGone {
        return SinkFlow::ConsumerGone;
    }
    let count = u64::try_from(documents.len()).unwrap_or(u64::MAX);
    let rows = documents
        .into_iter()
        .map(|document| vec![Value::Text(document)])
        .collect();
    if sink.accept(ResultEvent::Rows(ResultBatch::with_rows(1, rows))).await == SinkFlow::ConsumerGone {
        return SinkFlow::ConsumerGone;
    }
    sink.accept(ResultEvent::ResultSetFinished {
        retained: count,
        total_rows: Some(count),
        truncation: Truncation::Complete,
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(column: &str, rows: &[&str]) -> PlanSet {
        PlanSet {
            column: column.to_owned(),
            single_column: true,
            rows: rows.iter().map(|row| (*row).to_owned()).collect(),
        }
    }

    #[test]
    fn the_variants_are_the_two_showplan_modes() {
        let found: Vec<Option<Showplan>> = VARIANTS.iter().map(Showplan::of).collect();
        assert_eq!(found, [Some(Showplan::Estimated), Some(Showplan::Actual)]);
        assert!(!VARIANTS[0].runs_statement());
        assert!(VARIANTS[1].runs_statement());
    }

    #[test]
    fn an_actual_plan_prefers_the_servers_plan_column_over_plan_xml_the_statement_read() {
        let sets = [
            set("query_plan", &["<ShowPlanXML cached/>"]),
            set(PLAN_COLUMN, &["<ShowPlanXML ran/>"]),
        ];

        assert_eq!(
            Showplan::Actual.documents(&sets),
            Ok(vec!["<ShowPlanXML ran/>".to_owned()])
        );
        assert_eq!(Showplan::Estimated.documents(&sets).map(|found| found.len()), Ok(2));
    }

    #[test]
    fn a_set_of_several_columns_or_no_plan_text_is_not_a_plan() {
        let wide = PlanSet {
            single_column: false,
            ..set(PLAN_COLUMN, &["<ShowPlanXML/>"])
        };
        let sets = [wide, set("x", &["SELECT 1"])];

        assert_eq!(
            Showplan::Estimated.documents(&sets),
            Err(DriverError::Unsupported {
                feature: UnsupportedFeature::QueryPlan
            })
        );
    }
}
