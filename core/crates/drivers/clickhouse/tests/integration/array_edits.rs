//! Array cells edited as the text the server casts them from.

use tablepro_core::column::ColumnInfo;
use tablepro_core::edit::{CellInput, EditContext, EditText, edit_text_with, parse_edit_text_with};
use tablepro_core::save::{ChangeSet, RowChange, RowUpdate};
use tablepro_core::value::same_value;
use tablepro_core::{Connection, Value};

use crate::support::{CALL, connect, count, planned, quoted, rows, scalar, setup, start, table, unique, within};

const ARRAYS: [(&str, &str); 19] = [
    (
        "Array(Nullable(String))",
        r#"['it\'s', 'back\\slash', 'a,b', '[x]', '\n\r\t\0\x1b\x7f', '\xc2\x85', '`"', '', 'NULL', ' é ', NULL]"#,
    ),
    ("Array(LowCardinality(Nullable(String)))", "['a', NULL, 'a']"),
    ("Array(FixedString(4))", r"['ab', 'abcd', '\0\0\0\0']"),
    ("Array(Array(Int32))", "[[1, -2], [], [3]]"),
    ("Array(Array(Array(Nullable(Bool))))", "[[], [[], [true, NULL, false]]]"),
    ("Array(UInt64)", "[0, 18446744073709551615]"),
    (
        "Array(Int256)",
        "[-57896044618658097711785492504343953926634992332820282019728792003956564819968]",
    ),
    ("Array(UInt128)", "[340282366920938463463374607431768211455]"),
    (
        "Array(Nullable(Decimal(76, 20)))",
        "[-12345678901234567890123456789012345678901234567890123456.12345678901234567890, 1.50, NULL]",
    ),
    (
        "Array(Float64)",
        "[nan, inf, -inf, -0, 0.1, 5e-324, 1.7976931348623157e308]",
    ),
    ("Array(Float32)", "[nan, inf, -inf, 0.1, 1e-45, 3.4028235e38]"),
    ("Array(Date32)", "['1900-01-01', '2299-12-31']"),
    ("Array(DateTime)", "['1970-01-02 00:00:00', '2106-02-07 00:00:00']"),
    (
        "Array(DateTime64(9, 'Asia/Ho_Chi_Minh'))",
        "['2024-06-15 08:30:00.123456789', '2024-06-15 08:30:00.1']",
    ),
    ("Array(Time)", "['-999:59:59', '00:00:01']"),
    ("Array(Time64(3))", "['999:59:59.999', '-00:00:00.001']"),
    ("Array(UUID)", "['61f0c404-5cb3-11e7-907b-a6006ad3dba0']"),
    (
        r"Array(Enum8('it\'s' = -1, 'a, b' = 2, 'NULL' = 3))",
        r"['it\'s', 'a, b', 'NULL']",
    ),
    ("Array(IPv6)", "['::1', '2001:db8::ff00:42:8329', '::ffff:1.2.3.4']"),
];

async fn columns_of(connection: &dyn Connection, name: &str) -> Vec<ColumnInfo> {
    connection
        .fetch_columns(&table(name), within(CALL))
        .await
        .expect("the columns")
}

async fn update(connection: &dyn Connection, name: &str, key: Vec<Value>, assignments: Vec<(usize, CellInput)>) {
    let changes = ChangeSet {
        changes: vec![RowChange::Update(RowUpdate {
            key,
            assignments,
            read: Vec::new(),
        })],
    };
    let batch = planned(connection, &table(name), &changes).await;
    connection
        .write_batch(&batch, within(CALL))
        .await
        .expect("the planned edit");
}

#[tokio::test]
#[ignore = "requires docker"]
async fn every_element_type_is_stored_as_the_editor_showed_it() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let name = unique("arrays");
    let qualified = quoted(&name);
    let declared: Vec<String> = ARRAYS
        .iter()
        .enumerate()
        .map(|(index, (type_name, _))| format!("c{index} {type_name}"))
        .collect();
    let casts: Vec<String> = ARRAYS
        .iter()
        .map(|(type_name, text)| {
            let literal = |text: &str| format!("'{}'", text.replace('\\', r"\\").replace('\'', r"\'"));
            format!("CAST({}, {})", literal(text), literal(type_name))
        })
        .collect();
    setup(
        connection.as_ref(),
        &[
            &format!(
                "CREATE TABLE {qualified} (id Int32, {}) ENGINE = MergeTree ORDER BY id",
                declared.join(", ")
            ),
            &format!("INSERT INTO {qualified} SELECT 1, {}", casts.join(", ")),
            &format!("INSERT INTO {qualified} (id) VALUES (2), (3)"),
        ],
    )
    .await;
    let columns = columns_of(connection.as_ref(), &name).await;
    let dialect = connection.dialect();
    let read = rows(connection.as_ref(), &format!("SELECT * FROM {qualified} WHERE id = 1"))
        .await
        .swap_remove(0);

    let mut assignments = Vec::new();
    for index in 1..columns.len() {
        let (column, value) = (&columns[index], &read[index]);
        let type_name = &column.column_type.name;
        let EditText::Editable(text) = edit_text_with(value, &column.column_type, Some(dialect.as_ref())) else {
            panic!("{type_name} is read-only");
        };
        assert!(!text.contains(char::is_control), "{type_name}: {text:?}");
        let typed = text.replacen('[', "[ ", 1);
        let input = parse_edit_text_with(
            &typed,
            column,
            EditContext::UpdateRow,
            Some(value),
            Some(dialect.as_ref()),
        );
        let Ok(CellInput::Value(kept)) = input else {
            panic!("{type_name} {typed}: {input:?}");
        };
        assert!(same_value(&kept, value), "{type_name} {typed}: {kept:?}");
        assignments.push((index, CellInput::Value(kept)));
    }
    update(connection.as_ref(), &name, vec![Value::Int(2)], assignments).await;

    for (index, (type_name, _)) in ARRAYS.iter().enumerate() {
        let stored = |id: i32| format!("SELECT toString(c{index}) FROM {qualified} WHERE id = {id}");
        assert_eq!(
            scalar(connection.as_ref(), &stored(2)).await,
            scalar(connection.as_ref(), &stored(1)).await,
            "{type_name}"
        );
        assert_eq!(
            scalar(connection.as_ref(), &stored(3)).await,
            Value::Text("[]".to_owned()),
            "{type_name} changed in another row"
        );
    }
    connection.close().await.expect("a close");
}

#[tokio::test]
#[ignore = "requires docker"]
async fn an_array_in_the_sorting_key_names_one_row() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let name = unique("array_keys");
    let qualified = quoted(&name);
    setup(
        connection.as_ref(),
        &[
            &format!(
                "CREATE TABLE {qualified} (k Array(String), d Array(Decimal(38, 18)), tags Array(String)) \
                 ENGINE = MergeTree ORDER BY (k, d)"
            ),
            &format!(
                "INSERT INTO {qualified} VALUES (['it\\'s', 'a\\nb\\\\'], [12345678901234567.123456789012345678], []), \
                 (['it\\'s', 'a\\nb\\\\'], [12345678901234567.123456789012345679], []), \
                 (['it\\'s, a\\nb\\\\'], [12345678901234567.123456789012345678], [])"
            ),
        ],
    )
    .await;
    let columns = columns_of(connection.as_ref(), &name).await;
    let dialect = connection.dialect();
    let read = rows(
        connection.as_ref(),
        &format!("SELECT k, d FROM {qualified} WHERE length(k) = 2 ORDER BY d"),
    )
    .await
    .swap_remove(0);

    let typed = "['x\\'), (1', 'NULL']";
    let input = parse_edit_text_with(typed, &columns[2], EditContext::UpdateRow, None, Some(dialect.as_ref()))
        .expect("an array");
    update(connection.as_ref(), &name, read, vec![(2, input)]).await;

    assert_eq!(
        rows(
            connection.as_ref(),
            &format!("SELECT tags FROM {qualified} WHERE length(k) = 2 ORDER BY d")
        )
        .await,
        [
            vec![Value::Array(vec![
                Value::Text("x'), (1".to_owned()),
                Value::Text("NULL".to_owned())
            ])],
            vec![Value::Array(Vec::new())],
        ]
    );
    let edited = format!("SELECT count() FROM {qualified} WHERE notEmpty(tags)");
    assert_eq!(count(connection.as_ref(), &edited).await, 1);
    connection.close().await.expect("a close");
}
