use std::sync::Arc;

use async_trait::async_trait;
use tablepro_core::column::{ColumnKind, ColumnType, ReadForm, ResultColumn};
use tablepro_core::plan::{ExplainPlanFormat, ExplainVariant};
use tablepro_core::{
    ByteLimit, DriverError, ResultBatch, ResultEvent, ResultSink, SinkFlow, Truncation, UnsupportedFeature, Value,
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
    pub(crate) fn documents(sets: &[PlanSet]) -> Result<Vec<String>, DriverError> {
        let candidates: Vec<&PlanSet> = sets
            .iter()
            .filter(|set| set.single_column && set.rows.iter().any(|row| row.starts_with(DOCUMENT_START)))
            .collect();
        let named: Vec<&PlanSet> = candidates.iter().copied().filter(|set| set.named()).collect();
        let chosen = match named.is_empty() {
            true => candidates,
            false => named,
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

impl PlanSet {
    fn named(&self) -> bool {
        self.single_column && self.column.eq_ignore_ascii_case(PLAN_COLUMN)
    }
}

// What the planned batch sends, kept for the plan rather than shown. Only plan documents are kept, up to the run's
// byte limit, the one that crosses it whole; the default keeps nothing. The rest is read and dropped, so the batch ends.
#[derive(Debug, Default)]
pub(crate) struct PlanCollector {
    pub(crate) sets: Vec<PlanSet>,
    budget: u64,
    kept: u64,
    pub(crate) dropped: u64,
    named_seen: bool,
}

impl PlanCollector {
    pub(crate) fn new(limit: ByteLimit) -> Self {
        Self {
            budget: limit.get(),
            ..Self::default()
        }
    }

    // Once the server's own plan column shows, XML the statement read is no plan of it, so it gives its bytes back.
    fn start_set(&mut self, set: PlanSet) {
        if set.named() && !self.named_seen {
            self.named_seen = true;
            self.kept = 0;
            self.dropped = 0;
            for other in &mut self.sets {
                other.rows = Vec::new();
            }
        }
        self.sets.push(set);
    }
}

#[async_trait]
impl ResultSink for PlanCollector {
    async fn accept(&mut self, event: ResultEvent) -> SinkFlow {
        match event {
            ResultEvent::ResultSetStarted { columns } => self.start_set(PlanSet {
                column: columns.first().map(|column| column.name.clone()).unwrap_or_default(),
                single_column: columns.len() == 1,
                rows: Vec::new(),
            }),
            ResultEvent::Rows(batch) => {
                let named_seen = self.named_seen;
                let Some(set) = self
                    .sets
                    .last_mut()
                    .filter(|set| set.single_column && (set.named() || !named_seen))
                else {
                    return SinkFlow::Continue;
                };
                for row in batch.rows() {
                    let Some(Value::Text(text)) = row.first() else {
                        continue;
                    };
                    if !text.starts_with(DOCUMENT_START) {
                        continue;
                    }
                    if self.kept >= self.budget {
                        self.dropped += 1;
                        continue;
                    }
                    self.kept = self.kept.saturating_add(u64::try_from(text.len()).unwrap_or(u64::MAX));
                    set.rows.push(text.clone());
                }
            }
            _ => {}
        }
        SinkFlow::Continue
    }
}

// The plan as one result set of documents, one per row, which the showplan parser reads joined. Documents the byte
// limit left out end the set as the limit ends any other.
pub(crate) async fn send(sink: &mut dyn ResultSink, documents: Vec<String>, dropped: u64) -> SinkFlow {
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
    let truncation = match dropped {
        0 => Truncation::Complete,
        _ => {
            if sink.accept(ResultEvent::ByteLimitReached { retained: count }).await == SinkFlow::ConsumerGone {
                return SinkFlow::ConsumerGone;
            }
            Truncation::ByteLimit
        }
    };
    sink.accept(ResultEvent::ResultSetFinished {
        retained: count,
        total_rows: Some(count.saturating_add(dropped)),
        truncation,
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

        assert_eq!(Showplan::documents(&sets), Ok(vec!["<ShowPlanXML ran/>".to_owned()]));
        assert_eq!(
            Showplan::documents(&sets[..1]),
            Ok(vec!["<ShowPlanXML cached/>".to_owned()]),
            "a set named otherwise stands in when the server names none"
        );
    }

    #[test]
    fn a_set_of_several_columns_or_no_plan_text_is_not_a_plan() {
        let wide = PlanSet {
            single_column: false,
            ..set(PLAN_COLUMN, &["<ShowPlanXML/>"])
        };
        let sets = [wide, set("x", &["SELECT 1"])];

        assert_eq!(
            Showplan::documents(&sets),
            Err(DriverError::Unsupported {
                feature: UnsupportedFeature::QueryPlan
            })
        );
    }

    async fn collect(collector: &mut PlanCollector, texts: &[&str]) {
        collect_under(collector, PLAN_COLUMN, texts).await;
    }

    async fn collect_under(collector: &mut PlanCollector, name: &str, texts: &[&str]) {
        let column = ResultColumn::new(name, ColumnType::untyped_text("ntext"));
        let started = ResultEvent::ResultSetStarted {
            columns: Arc::from([column]),
        };
        assert_eq!(collector.accept(started).await, SinkFlow::Continue);
        let rows = texts.iter().map(|text| vec![Value::Text((*text).to_owned())]).collect();
        let batch = ResultEvent::Rows(ResultBatch::with_rows(1, rows));
        assert_eq!(collector.accept(batch).await, SinkFlow::Continue);
    }

    #[tokio::test]
    async fn a_collector_keeps_only_plan_documents_up_to_the_byte_limit() {
        let limit = ByteLimit::new(30).expect("a limit");
        let mut collector = PlanCollector::new(limit);
        collect(&mut collector, &["a row the statement read"]).await;
        collect(&mut collector, &["<ShowPlanXML first one/>", "<ShowPlanXML second/>"]).await;
        collect(&mut collector, &["<ShowPlanXML past the limit/>"]).await;
        let mut discard = PlanCollector::default();
        collect(&mut discard, &["<ShowPlanXML/>"]).await;

        let kept: Vec<usize> = collector.sets.iter().map(|set| set.rows.len()).collect();
        assert_eq!(kept, [0, 2, 0], "the document that crosses the limit is kept whole");
        assert_eq!(collector.dropped, 1);
        assert!(discard.sets.iter().all(|set| set.rows.is_empty()));
    }

    #[tokio::test]
    async fn plan_xml_the_statement_read_gives_its_bytes_back_to_the_servers_plan() {
        let mut collector = PlanCollector::new(ByteLimit::new(30).expect("a limit"));
        collect_under(&mut collector, "query_plan", &["<ShowPlanXML cached and long/>"]).await;
        collect_under(&mut collector, "query_plan", &["<ShowPlanXML cached again/>"]).await;
        collect(&mut collector, &["<ShowPlanXML ran/>"]).await;
        collect_under(&mut collector, "query_plan", &["<ShowPlanXML cached later/>"]).await;

        assert_eq!(collector.dropped, 0);
        assert_eq!(
            Showplan::documents(&collector.sets),
            Ok(vec!["<ShowPlanXML ran/>".to_owned()])
        );
        assert!(collector.sets[3].rows.is_empty());
    }

    #[derive(Default)]
    struct Seen(Vec<ResultEvent>);

    #[async_trait]
    impl ResultSink for Seen {
        async fn accept(&mut self, event: ResultEvent) -> SinkFlow {
            self.0.push(event);
            SinkFlow::Continue
        }
    }

    #[tokio::test]
    async fn a_plan_the_byte_limit_cut_says_so() {
        let mut whole = Seen::default();
        let mut cut = Seen::default();

        send(&mut whole, vec!["<ShowPlanXML/>".to_owned()], 0).await;
        send(&mut cut, vec!["<ShowPlanXML/>".to_owned()], 2).await;

        assert!(matches!(
            whole.0.last(),
            Some(ResultEvent::ResultSetFinished {
                truncation: Truncation::Complete,
                ..
            })
        ));
        assert_eq!(cut.0[2], ResultEvent::ByteLimitReached { retained: 1 });
        assert_eq!(
            cut.0[3],
            ResultEvent::ResultSetFinished {
                retained: 1,
                total_rows: Some(3),
                truncation: Truncation::ByteLimit
            }
        );
    }
}
