use std::sync::Arc;

use tablepro_core::column::{ColumnKind, ColumnType, IntegerKind, IntegerWidth, ReadForm, ResultColumn, TextLength};
use tablepro_core::value::Value;
use tablepro_core::{ResultBatch, ResultEvent, ResultSink, RowLimit, SinkFlow, Truncation};

use crate::protocol::Reply;

/// One reply laid out as a grid: a status line in a cell of its own, the
/// items of a `get` as key, value and flags, and `stats` lines as pairs.
pub(crate) struct ReplyTable {
    pub(crate) columns: Arc<[ResultColumn]>,
    pub(crate) rows: Vec<Vec<Value>>,
    /// The reader stopped before `END`, so the result was cut on the
    /// wire, not only at the row limit.
    pub(crate) server_cut: bool,
}

pub(crate) fn table_of(reply: Reply, with_cas: bool) -> ReplyTable {
    match reply {
        Reply::Status(line) => ReplyTable {
            columns: Arc::from([text_column("result")]),
            rows: vec![vec![Value::Text(line)]],
            server_cut: false,
        },
        Reply::Values(items) => {
            let mut columns = vec![text_column("key"), text_column("value"), integer_column("flags")];
            if with_cas {
                columns.push(integer_column("cas"));
            }
            let rows = items
                .into_iter()
                .map(|item| {
                    let mut row = vec![
                        Value::Text(item.key),
                        bytes_cell(item.data),
                        Value::Int(i64::from(item.flags)),
                    ];
                    if with_cas {
                        row.push(item.unique.map_or(Value::Null, |unique| Value::Int(unique as i64)));
                    }
                    row
                })
                .collect();
            ReplyTable {
                columns: Arc::from(columns.as_slice()),
                rows,
                server_cut: false,
            }
        }
        Reply::Lines { lines, truncated } => {
            let pairs = stat_pairs(&lines);
            match pairs {
                Some(pairs) => ReplyTable {
                    columns: Arc::from([text_column("name"), text_column("value")]),
                    rows: pairs
                        .into_iter()
                        .map(|(name, value)| vec![Value::Text(name), Value::Text(value)])
                        .collect(),
                    server_cut: truncated,
                },
                None => ReplyTable {
                    columns: Arc::from([text_column("line")]),
                    rows: lines.into_iter().map(|line| vec![Value::Text(line)]).collect(),
                    server_cut: truncated,
                },
            }
        }
    }
}

/// `STAT <name> <value>` lines as pairs, or `None` when a line is not one
/// so the reply shows as it is.
fn stat_pairs(lines: &[String]) -> Option<Vec<(String, String)>> {
    if lines.is_empty() {
        return None;
    }
    lines
        .iter()
        .map(|line| {
            let mut parts = line.splitn(3, ' ');
            if parts.next() != Some("STAT") {
                return None;
            }
            let name = parts.next()?.to_owned();
            Some((name, parts.next().unwrap_or("").to_owned()))
        })
        .collect()
}

/// A binary-safe value: text when it is UTF-8, bytes otherwise.
pub(crate) fn bytes_cell(bytes: Vec<u8>) -> Value {
    match String::from_utf8(bytes) {
        Ok(text) => Value::Text(text),
        Err(error) => Value::Bytes(error.into_bytes()),
    }
}

/// Stream one reply's rows into `sink`, keeping at most `limit`. The
/// reply is already whole in memory, so rows past the limit are counted
/// and dropped.
pub(crate) async fn emit(sink: &mut dyn ResultSink, table: ReplyTable, limit: Option<RowLimit>) -> SinkFlow {
    let ReplyTable {
        columns,
        mut rows,
        server_cut,
    } = table;
    let total = rows.len() as u64;
    let retained = limit.map_or(total, |limit| limit.get().min(total));
    rows.truncate(usize::try_from(retained).unwrap_or(usize::MAX));
    let mut batch = ResultBatch::new(columns.len());
    if sink.accept(ResultEvent::ResultSetStarted { columns }).await == SinkFlow::ConsumerGone {
        return SinkFlow::ConsumerGone;
    }
    for row in rows {
        if batch.push_row(row) && sink.accept(ResultEvent::Rows(batch.take())).await == SinkFlow::ConsumerGone {
            return SinkFlow::ConsumerGone;
        }
    }
    if !batch.is_empty() && sink.accept(ResultEvent::Rows(batch)).await == SinkFlow::ConsumerGone {
        return SinkFlow::ConsumerGone;
    }
    let cut = retained < total || server_cut;
    if cut && sink.accept(ResultEvent::RowLimitReached { retained }).await == SinkFlow::ConsumerGone {
        return SinkFlow::ConsumerGone;
    }
    sink.accept(ResultEvent::ResultSetFinished {
        retained,
        total_rows: Some(total),
        truncation: if cut {
            Truncation::ReadPastLimit
        } else {
            Truncation::Complete
        },
    })
    .await
}

pub(crate) fn text_column(name: &str) -> ResultColumn {
    ResultColumn::new(
        name,
        ColumnType {
            name: "string".to_owned(),
            kind: ColumnKind::Text {
                length: TextLength::Unbounded,
            },
            catalog: None,
            dynamic_storage: true,
            read_form: ReadForm::Native,
        },
    )
}

pub(crate) fn integer_column(name: &str) -> ResultColumn {
    ResultColumn::new(
        name,
        ColumnType {
            name: "integer".to_owned(),
            kind: ColumnKind::Integer(IntegerKind {
                width: IntegerWidth::W64,
                signed: true,
            }),
            catalog: None,
            dynamic_storage: false,
            read_form: ReadForm::Native,
        },
    )
}

#[cfg(test)]
mod tests {
    use async_trait::async_trait;

    use super::*;
    use crate::protocol::Item;

    struct Recorder(Vec<ResultEvent>);

    #[async_trait]
    impl ResultSink for Recorder {
        async fn accept(&mut self, event: ResultEvent) -> SinkFlow {
            self.0.push(event);
            SinkFlow::Continue
        }
    }

    #[test]
    fn a_status_line_is_one_cell() {
        let table = table_of(Reply::Status("STORED".to_owned()), false);
        assert_eq!(table.rows, vec![vec![Value::Text("STORED".to_owned())]]);
    }

    #[test]
    fn values_carry_the_cas_only_when_asked() {
        let items = vec![Item {
            key: "k".to_owned(),
            flags: 5,
            data: b"v".to_vec(),
            unique: Some(9),
        }];
        let plain = table_of(Reply::Values(items.clone()), false);
        assert_eq!(plain.columns.len(), 3);
        assert_eq!(
            plain.rows[0],
            vec![Value::Text("k".to_owned()), Value::Text("v".to_owned()), Value::Int(5)]
        );
        let with_cas = table_of(Reply::Values(items), true);
        assert_eq!(with_cas.columns.len(), 4);
        assert_eq!(with_cas.rows[0][3], Value::Int(9));
    }

    #[test]
    fn stats_lines_read_as_pairs() {
        let reply = Reply::Lines {
            lines: vec!["STAT curr_items 3".to_owned(), "STAT bytes 1024".to_owned()],
            truncated: false,
        };
        let table = table_of(reply, false);
        assert_eq!(table.columns.len(), 2);
        assert_eq!(
            table.rows[0],
            vec![Value::Text("curr_items".to_owned()), Value::Text("3".to_owned())]
        );
    }

    #[tokio::test]
    async fn rows_past_the_limit_are_counted_and_dropped() {
        let rows = (0..5).map(|n| vec![Value::Int(n)]).collect();
        let table = ReplyTable {
            columns: Arc::from([integer_column("n")]),
            rows,
            server_cut: false,
        };
        let mut sink = Recorder(Vec::new());

        emit(&mut sink, table, RowLimit::new(3)).await;

        assert!(sink.0.contains(&ResultEvent::RowLimitReached { retained: 3 }));
        assert_eq!(
            sink.0.last(),
            Some(&ResultEvent::ResultSetFinished {
                retained: 3,
                total_rows: Some(5),
                truncation: Truncation::ReadPastLimit
            })
        );
    }
}
