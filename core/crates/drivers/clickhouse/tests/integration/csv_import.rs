//! The CSV import against ClickHouse, through the same plan the app
//! runs.

use tablepro_core::Value;
use tablepro_core::edit::{EditContext, EditParseError, parse_edit_text_with};
use tablepro_core::import::CsvImportOptions;
use tablepro_test_support::{CsvImportFailure, import_csv};

use crate::support::{CALL, connect, count, quoted, rows, setup, start, table, unique, within};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_large_file_lands_in_a_few_parts_rather_than_one_per_row() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let name = unique("readings");
    setup(
        connection.as_ref(),
        &[&format!(
            "CREATE TABLE {} (id UInt32, label String, taken Date) ENGINE = MergeTree ORDER BY id",
            quoted(&name)
        )],
    )
    .await;
    let mut csv = String::from("id,label,taken\n");
    for id in 1..=2_500 {
        csv.push_str(&format!("{id},reading {id},2024-01-02\n"));
    }

    let report = import_csv(
        connection.as_ref(),
        &table(&name),
        csv.as_bytes(),
        &CsvImportOptions::default(),
        within(CALL),
    )
    .await
    .expect("the import");

    let statements = report.rows_affected.len() as u64;
    assert!(statements <= 25, "{statements} statements for 2,500 rows");
    assert_eq!(
        count(connection.as_ref(), &format!("SELECT count() FROM {}", quoted(&name))).await,
        2_500
    );
    let parts = count(
        connection.as_ref(),
        &format!("SELECT count() FROM system.parts WHERE database = currentDatabase() AND table = '{name}' AND active"),
    )
    .await;
    assert!(
        parts <= statements,
        "{parts} parts from {statements} statements: the rows went one part each"
    );
}

// A DateTime64(9) counts nanoseconds in 64 bits: 1677-09-21 to 2262-04-11. The driver lets these through from 26.7.
#[tokio::test]
#[ignore = "requires docker"]
async fn a_time_past_the_nanoseconds_fails_and_stores_nothing() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let name = unique("nanoseconds");
    let qualified = quoted(&name);
    let create = format!("CREATE TABLE {qualified} (v DateTime64(9, 'UTC')) ENGINE = MergeTree ORDER BY v");
    setup(connection.as_ref(), &[&create]).await;
    for date in ["1500-01-01 00:00:00", "2262-04-11 23:47:17", "2299-12-31 23:59:59"] {
        let csv = format!("v\n{date}\n");
        let imported = import_csv(
            connection.as_ref(),
            &table(&name),
            csv.as_bytes(),
            &CsvImportOptions::default(),
            within(CALL),
        )
        .await;
        assert!(imported.is_err(), "{date}");
    }
    let stored = format!("SELECT count() FROM {qualified}");
    assert_eq!(count(connection.as_ref(), &stored).await, 0);
}

#[tokio::test]
#[ignore = "requires docker"]
async fn a_date_is_stored_as_the_file_wrote_it_or_refused() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let dialect = connection.dialect();
    for (type_name, dates) in [
        ("Date", ["1960-01-01", "1970-01-01", "2149-06-06", "2150-01-01"]),
        ("Date32", ["1700-01-01", "1900-01-01", "2299-12-31", "2400-01-01"]),
        (
            "DateTime('UTC')",
            [
                "1969-12-31 23:59:59",
                "1970-01-01 00:00:00",
                "2106-02-07 06:28:15",
                "2106-02-07 06:28:16",
            ],
        ),
        (
            "DateTime('America/New_York')",
            [
                "1969-12-31 18:59:59",
                "1969-12-31 19:00:00",
                "2106-02-07 01:28:15",
                "2106-02-07 01:28:16",
            ],
        ),
        (
            "DateTime('Asia/Tokyo')",
            [
                "1970-01-01 08:59:59",
                "1970-01-01 09:00:00",
                "2106-02-07 15:28:15",
                "2106-02-07 15:28:16",
            ],
        ),
        (
            "DateTime64(3, 'UTC')",
            [
                "0000-06-15 10:00:00.000",
                "1900-01-01 00:00:00.000",
                "2299-12-31 23:59:59.999",
                "300000-01-01 00:00:00.000",
            ],
        ),
        (
            "DateTime64(3, 'America/New_York')",
            [
                "1899-12-31 23:59:59.000",
                "1900-01-01 00:00:00.000",
                "2299-12-31 23:59:59.000",
                "9999-12-31 23:59:59.000",
            ],
        ),
        (
            "DateTime64(0, 'America/New_York')",
            [
                "1899-12-31 23:59:59",
                "1900-01-01 00:00:00",
                "2299-12-31 23:59:59",
                "2300-01-01 00:00:00",
            ],
        ),
        (
            "DateTime64(0, 'UTC')",
            [
                "1700-01-01 00:00:00",
                "1900-01-01 00:00:00",
                "2299-12-31 23:59:59",
                "2400-01-01 00:00:00",
            ],
        ),
    ] {
        let name = unique("dates");
        let qualified = quoted(&name);
        let create = format!("CREATE TABLE {qualified} (id Int32, v {type_name}) ENGINE = MergeTree ORDER BY id");
        setup(connection.as_ref(), &[&create]).await;
        let columns = connection
            .fetch_columns(&table(&name), within(CALL))
            .await
            .expect("the columns");
        for (index, date) in dates.into_iter().enumerate() {
            let csv = format!("id,v\n{index},{date}\n");
            let imported = import_csv(
                connection.as_ref(),
                &table(&name),
                csv.as_bytes(),
                &CsvImportOptions::default(),
                within(CALL),
            )
            .await;
            let typed = parse_edit_text_with(date, &columns[1], EditContext::UpdateRow, None, Some(dialect.as_ref()));
            match imported {
                Ok(_) => {
                    let sql = format!("SELECT toString(v) FROM {qualified} WHERE id = {index}");
                    assert_eq!(
                        rows(connection.as_ref(), &sql).await,
                        [[Value::Text(date.to_owned())]],
                        "{type_name}"
                    );
                    assert!(typed.is_ok(), "{type_name} {date}");
                }
                Err(CsvImportFailure::Row(error)) => {
                    assert_eq!(error.reason, EditParseError::DateOutOfRange, "{type_name} {date}");
                    assert_eq!(typed, Err(EditParseError::DateOutOfRange), "{type_name} {date}");
                    assert!(![1, 2].contains(&index), "{type_name} holds {date}");
                }
                Err(error) => panic!("{type_name} {date}: {error:?}"),
            }
        }
    }
}
