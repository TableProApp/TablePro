// A million rows of 20 and of 200 columns (integer, text, timestamp, numeric), built as a driver builds them and
// appended to a set's store directly and through a run's sink. The throughput is in cells; the bytes a cell is held
// in are checked in `results::store`'s tests.

use std::fmt::Write;
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, NaiveDateTime};
use criterion::{BatchSize, Criterion, SamplingMode, Throughput, criterion_group, criterion_main};
use tablepro_core::column::{
    ColumnKind, ColumnType, IntegerKind, IntegerWidth, ReadForm, ResultColumn, TemporalZone, TextLength,
};
use tablepro_core::value::{Temporal, ValueRef};
use tablepro_core::{ResultBatch, ResultEvent, Truncation};
use tablepro_ffi::bench::{SinkBench, StoreBench};

const ROWS: usize = 1_000_000;

fn column_type(column: usize) -> ColumnType {
    let kind = match column % 4 {
        0 => ColumnKind::Integer(IntegerKind {
            width: IntegerWidth::W64,
            signed: true,
        }),
        1 => ColumnKind::Text {
            length: TextLength::Unbounded,
        },
        2 => ColumnKind::Timestamp {
            fractional_digits: Some(6),
            zone: TemporalZone::Naive,
        },
        _ => ColumnKind::Decimal {
            precision: Some(12),
            scale: Some(2),
        },
    };
    ColumnType {
        name: String::new(),
        kind,
        catalog: None,
        dynamic_storage: false,
        read_form: ReadForm::Native,
    }
}

fn columns(width: usize) -> Arc<[ResultColumn]> {
    (0..width)
        .map(|column| ResultColumn::new(format!("c{column}"), column_type(column)))
        .collect()
}

fn stamp(seconds: i64) -> Temporal<NaiveDateTime> {
    DateTime::from_timestamp(1_700_000_000 + seconds, 0)
        .map_or(Temporal::Infinity, |stamp| Temporal::Finite(stamp.naive_utc()))
}

// As a driver sends them: the first batch small, then each as large as `ResultBatch::take` lets the next grow.
fn batches(width: usize) -> Vec<ResultBatch> {
    let mut batches = Vec::new();
    let mut batch = ResultBatch::new(width);
    let (mut text, mut decimal) = (String::new(), String::new());
    for row in 0..ROWS {
        let number = i64::try_from(row).unwrap_or(i64::MAX);
        text.clear();
        let _ = write!(text, "name {row:06}");
        decimal.clear();
        let _ = write!(decimal, "{}.25", 1_000 + row % 100_000);
        let at = stamp(number);
        for column in 0..width {
            let value = match column % 4 {
                0 => ValueRef::Int(number),
                1 => ValueRef::Text(&text),
                2 => ValueRef::Timestamp(at),
                _ => ValueRef::Decimal(&decimal),
            };
            batch.push(column, value);
        }
        if batch.end_row() {
            batches.push(batch.take());
        }
    }
    if !batch.is_empty() {
        batches.push(batch);
    }
    batches
}

fn append(criterion: &mut Criterion) {
    for width in [20, 200] {
        let columns = columns(width);
        let mut group = criterion.benchmark_group(format!("1M rows x {width} columns"));
        // A sample is seconds long and holds the rows once; flat sampling never holds more than one sample's.
        group
            .sampling_mode(SamplingMode::Flat)
            .sample_size(10)
            .warm_up_time(Duration::from_secs(1))
            .throughput(Throughput::Elements((ROWS * width) as u64));
        group.bench_function("ResultBatch push", |bencher| {
            bencher.iter_batched(|| (), |()| batches(width), BatchSize::PerIteration);
        });
        group.bench_function("ResultStore append", |bencher| {
            bencher.iter_batched(
                || batches(width),
                |batches| {
                    let store = StoreBench::new(columns.clone());
                    for batch in batches {
                        store.append(batch);
                    }
                    store
                },
                BatchSize::PerIteration,
            );
        });
        group.bench_function("RunSink accept", |bencher| {
            bencher.iter_batched(
                || batches(width),
                |batches| {
                    let mut sink = SinkBench::default();
                    sink.accept(ResultEvent::ResultSetStarted {
                        columns: columns.clone(),
                    });
                    for batch in batches {
                        sink.accept(ResultEvent::Rows(batch));
                    }
                    sink.accept(ResultEvent::ResultSetFinished {
                        retained: ROWS as u64,
                        total_rows: Some(ROWS as u64),
                        truncation: Truncation::Complete,
                    });
                    sink
                },
                BatchSize::PerIteration,
            );
        });
        group.finish();
    }
}

criterion_group!(benches, append);
criterion_main!(benches);
