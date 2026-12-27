//! Rows an hour apart that read as the same time, in the hour that
//! repeats when daylight saving time ends.

use tablepro_core::browse::{BrowsePage, PageRequest, build_page, split_page};
use tablepro_core::edit::CellInput;
use tablepro_core::edits::pk_identity;
use tablepro_core::meta::PagePosition;
use tablepro_core::save::{ChangeSet, RowChange, RowUpdate, plan_save};
use tablepro_core::{Connection, DriverError, FilterSet, RowLimit, Value, WriteReport};

use crate::support::{CALL, connect, quoted, rows, setup, start, table, unique, within};

const HITS: usize = 1;

/// Five rows an hour apart, whose second and third both read as
/// `2024-11-03 01:00:00` in New York, with `hits` 1 and 2.
async fn hourly(connection: &dyn Connection, prefix: &str, type_name: &str, value: &str) -> String {
    let name = unique(prefix);
    let qualified = quoted(&name);
    setup(
        connection,
        &[
            &format!("CREATE TABLE {qualified} (ts {type_name}, hits UInt32) ENGINE = MergeTree ORDER BY ts"),
            &format!("INSERT INTO {qualified} SELECT {value}, number FROM numbers(5)"),
        ],
    )
    .await;
    name
}

/// The first page, as the apps read it, with the key of each row.
async fn page(connection: &dyn Connection, name: &str) -> BrowsePage {
    let table = table(name);
    let columns = connection
        .fetch_columns(&table, within(CALL))
        .await
        .expect("the columns");
    let identity = connection
        .row_identity(&table, within(CALL))
        .await
        .expect("the identity");
    let spec = build_page(
        connection.dialect().as_ref(),
        &PageRequest {
            table: &table,
            columns: &columns,
            filter: &FilterSet::default(),
            sort: &[],
            identity: &identity,
            position: &PagePosition::First,
            limit: 100,
        },
    )
    .expect("a page");
    let result = connection
        .query_bound(&spec.statement, RowLimit::EDITOR_DEFAULT, within(CALL))
        .await
        .expect("the page");
    split_page(result, &spec).expect("the rows")
}

/// Saves as the apps do, by the columns flagged as the key.
async fn save(connection: &dyn Connection, name: &str, changes: Vec<RowChange>) -> Result<WriteReport, DriverError> {
    let table = table(name);
    let columns = connection
        .fetch_columns(&table, within(CALL))
        .await
        .expect("the columns");
    let plan = plan_save(
        connection.dialect().as_ref(),
        &table,
        &columns,
        &pk_identity(&columns),
        &ChangeSet { changes },
    )
    .expect("a planned save");
    connection.write_batch(&plan.batch, within(CALL)).await
}

fn set_hits(key: Vec<Value>, hits: i64) -> RowChange {
    RowChange::Update(RowUpdate {
        key,
        assignments: vec![(HITS, CellInput::Value(Value::Int(hits)))],
        read: Vec::new(),
    })
}

fn key_of(page: &BrowsePage, hits: i64) -> Vec<Value> {
    let row = page
        .rows
        .iter()
        .position(|row| row[HITS] == Value::Int(hits))
        .expect("the row");
    page.key(row).expect("the row's key").clone()
}

async fn stored(connection: &dyn Connection, name: &str) -> Vec<(i64, i64)> {
    rows(
        connection,
        &format!(
            "SELECT toInt64(toUnixTimestamp(ts)), hits FROM {} ORDER BY ts",
            quoted(name)
        ),
    )
    .await
    .into_iter()
    .map(|row| match row.as_slice() {
        [Value::Int(seconds), Value::Int(hits)] => Some((*seconds, *hits)),
        _ => None,
    })
    .collect::<Option<Vec<_>>>()
    .expect("two integers a row")
}

#[tokio::test]
#[ignore = "requires docker"]
async fn an_edit_and_a_delete_in_the_repeated_hour_reach_the_row_picked() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let connection = connection.as_ref();
    for (prefix, type_name, value) in [
        (
            "seconds",
            "DateTime('America/New_York')",
            "toDateTime(1730606400 + number * 3600)",
        ),
        (
            "millis",
            "DateTime64(3, 'America/New_York')",
            "toDateTime64(1730606400 + number * 3600, 3)",
        ),
    ] {
        let name = hourly(connection, prefix, type_name, value).await;
        let shown = page(connection, &name).await;
        assert_eq!(shown.columns.len(), 2, "the hidden key reached the grid");
        assert_eq!(
            shown.rows[1][0], shown.rows[2][0],
            "{type_name}: the two rows read apart"
        );

        save(connection, &name, vec![set_hits(key_of(&shown, 2), 999)])
            .await
            .expect("the edit");
        assert_eq!(
            stored(connection, &name).await,
            [
                (1_730_606_400, 0),
                (1_730_610_000, 1),
                (1_730_613_600, 999),
                (1_730_617_200, 3),
                (1_730_620_800, 4)
            ],
            "{type_name}"
        );

        let delete = RowChange::Delete {
            key: key_of(&page(connection, &name).await, 999),
        };
        save(connection, &name, vec![delete]).await.expect("the delete");
        assert_eq!(
            stored(connection, &name).await,
            [
                (1_730_606_400, 0),
                (1_730_610_000, 1),
                (1_730_617_200, 3),
                (1_730_620_800, 4)
            ],
            "{type_name}"
        );
    }
    connection.close().await.expect("a close");
}

/// A query's result has only the time's text, so a row of the repeated
/// hour is refused while both are there, and found once it is alone.
#[tokio::test]
#[ignore = "requires docker"]
async fn a_row_known_only_by_the_time_s_text_is_refused_when_two_read_alike() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let connection = connection.as_ref();
    let name = hourly(
        connection,
        "text",
        "DateTime('America/New_York')",
        "toDateTime(1730606400 + number * 3600)",
    )
    .await;
    let shown = page(connection, &name).await;
    let text = |row: usize| vec![shown.rows[row][0].clone()];

    assert_eq!(
        save(connection, &name, vec![set_hits(text(2), 999)]).await,
        Err(DriverError::RowGuardFailed {
            statement_index: 0,
            expected: 1,
            actual: 2
        })
    );
    save(connection, &name, vec![set_hits(text(3), 30)])
        .await
        .expect("a time that reads as one row");
    let first = RowChange::Delete { key: key_of(&shown, 1) };
    save(connection, &name, vec![first]).await.expect("the delete");
    save(connection, &name, vec![set_hits(text(2), 999)])
        .await
        .expect("the one row left that reads so");

    assert_eq!(
        stored(connection, &name).await,
        [
            (1_730_606_400, 0),
            (1_730_613_600, 999),
            (1_730_617_200, 30),
            (1_730_620_800, 4)
        ]
    );
    connection.close().await.expect("a close");
}

/// Each row has a granule of its own here. Up to 26.3 the server skips the
/// first of the two for a bare `toString(ts)`, and the save would change the
/// second.
#[tokio::test]
#[ignore = "requires docker"]
async fn two_rows_that_read_alike_are_found_in_granules_apart() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let connection = connection.as_ref();
    let name = unique("granules");
    let qualified = quoted(&name);
    setup(
        connection,
        &[
            &format!(
                "CREATE TABLE {qualified} (ts DateTime('America/New_York'), hits UInt32) \
                 ENGINE = MergeTree ORDER BY ts SETTINGS index_granularity = 1"
            ),
            &format!("INSERT INTO {qualified} SELECT toDateTime(1730608200 + number * 600), number FROM numbers(18)"),
        ],
    )
    .await;
    let shown = page(connection, &name).await;
    assert_eq!(shown.rows[6][0], shown.rows[12][0], "the two rows read apart");

    assert_eq!(
        save(connection, &name, vec![set_hits(vec![shown.rows[6][0].clone()], 999)]).await,
        Err(DriverError::RowGuardFailed {
            statement_index: 0,
            expected: 1,
            actual: 2
        })
    );
    connection.close().await.expect("a close");
}
