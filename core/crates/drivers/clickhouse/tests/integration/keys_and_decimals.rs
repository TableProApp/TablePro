//! Values that only survive a round trip when every digit and byte is
//! kept: wide numbers, sub-second keys and keys that are not UTF-8.

use tablepro_core::column::ColumnType;
use tablepro_core::edit::CellInput;
use tablepro_core::save::{ChangeSet, RowChange, RowUpdate};
use tablepro_core::value::{SqlDecimal, Temporal};
use tablepro_core::{Connection, RowLimit, Value};

use crate::support::{CALL, connect, count, planned, quoted, rows, setup, start, statement, table, unique, within};

async fn edit(connection: &dyn Connection, name: &str, key: Vec<Value>, column: usize, value: Value) {
    let update = RowChange::Update(RowUpdate {
        key,
        assignments: vec![(column, CellInput::Value(value))],
        read: Vec::new(),
    });
    save(connection, name, vec![update]).await;
}

async fn save(connection: &dyn Connection, name: &str, changes: Vec<RowChange>) {
    let batch = planned(connection, &table(name), &ChangeSet { changes }).await;
    connection
        .write_batch(&batch, within(CALL))
        .await
        .expect("the planned save");
}

#[tokio::test]
#[ignore = "requires docker"]
async fn datetime64_3_utc_sorting_key_edit_affects_exactly_one_row() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let name = unique("stamps");
    let qualified = quoted(&name);
    setup(
        connection.as_ref(),
        &[
            &format!("CREATE TABLE {qualified} (ts DateTime64(3, 'UTC'), v String) ENGINE = MergeTree ORDER BY ts"),
            &format!(
                "INSERT INTO {qualified} VALUES ('2024-06-15 08:30:00.000', 'c'), \
                 ('2024-06-15 08:30:00.123', 'a'), ('2024-06-15 08:30:00.124', 'b')"
            ),
        ],
    )
    .await;

    let read = rows(
        connection.as_ref(),
        &format!("SELECT ts, v FROM {qualified} ORDER BY ts"),
    )
    .await;
    let key = read[1][0].clone();
    let expected = chrono::NaiveDate::from_ymd_opt(2024, 6, 15)
        .and_then(|date| date.and_hms_milli_opt(8, 30, 0, 123))
        .expect("a timestamp");
    assert_eq!(key, Value::Timestamp(Temporal::Finite(expected)));
    edit(
        connection.as_ref(),
        &name,
        vec![key],
        1,
        Value::Text("changed".to_owned()),
    )
    .await;

    let changed = rows(
        connection.as_ref(),
        &format!("SELECT toString(ts) FROM {qualified} WHERE v = 'changed'"),
    )
    .await;
    assert_eq!(changed, vec![vec![Value::Text("2024-06-15 08:30:00.123".to_owned())]]);
    connection.close().await.expect("a close");
}

#[tokio::test]
#[ignore = "requires docker"]
async fn decimal_76_20_exact() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let name = unique("decimals");
    let qualified = quoted(&name);
    let widest = "12345678901234567890123456789012345678901234567890123456.12345678901234567890";
    setup(
        connection.as_ref(),
        &[
            &format!("CREATE TABLE {qualified} (id Int32, d Decimal(76, 20)) ENGINE = MergeTree ORDER BY id"),
            &format!("INSERT INTO {qualified} VALUES (1, toDecimal256('{widest}', 20))"),
        ],
    )
    .await;

    let read = rows(connection.as_ref(), &format!("SELECT d FROM {qualified}")).await;
    assert_eq!(read[0][0], Value::Decimal(widest.parse().expect("a decimal")));

    let replacement: SqlDecimal = "-99999999999999999999999999999999999999999999999999999999.00000000000000000001"
        .parse()
        .expect("a decimal");
    edit(
        connection.as_ref(),
        &name,
        vec![Value::Int(1)],
        1,
        Value::Decimal(replacement.clone()),
    )
    .await;

    let read = rows(connection.as_ref(), &format!("SELECT d FROM {qualified}")).await;
    assert_eq!(read[0][0], Value::Decimal(replacement));
    connection.close().await.expect("a close");
}

#[tokio::test]
#[ignore = "requires docker"]
async fn uint64_max_int256_float32_nan() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let name = unique("wide");
    let qualified = quoted(&name);
    let lowest = "-57896044618658097711785492504343953926634992332820282019728792003956564819968";
    setup(
        connection.as_ref(),
        &[
            &format!(
                "CREATE TABLE {qualified} (id Int32, u UInt64, w Int256, f Float32) ENGINE = MergeTree ORDER BY id"
            ),
            &format!("INSERT INTO {qualified} VALUES (1, 18446744073709551615, {lowest}, nan)"),
        ],
    )
    .await;

    let read = rows(connection.as_ref(), &format!("SELECT u, w, f FROM {qualified}")).await;
    assert_eq!(read[0][0], Value::UInt(u64::MAX));
    assert_eq!(read[0][1], Value::WideInt(lowest.parse().expect("an Int256")));
    assert!(
        matches!(read[0][2], Value::Float32(nan) if nan.is_nan()),
        "{:?}",
        read[0][2]
    );

    edit(
        connection.as_ref(),
        &name,
        vec![Value::Int(1)],
        1,
        Value::UInt(u64::MAX - 1),
    )
    .await;
    edit(
        connection.as_ref(),
        &name,
        vec![Value::Int(1)],
        3,
        Value::Float32(f32::INFINITY),
    )
    .await;

    let read = rows(connection.as_ref(), &format!("SELECT u, f FROM {qualified}")).await;
    assert_eq!(read[0][0], Value::UInt(u64::MAX - 1));
    assert_eq!(read[0][1], Value::Float32(f32::INFINITY));
    connection.close().await.expect("a close");
}

#[tokio::test]
#[ignore = "requires docker"]
async fn invalid_utf8_string_key_row_editable_via_unhex() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let name = unique("bytes");
    let qualified = quoted(&name);
    setup(
        connection.as_ref(),
        &[
            &format!("CREATE TABLE {qualified} (k String, v String) ENGINE = MergeTree ORDER BY k"),
            &format!("INSERT INTO {qualified} VALUES (unhex('ff41'), 'old'), ('A', 'other')"),
        ],
    )
    .await;

    let read = rows(connection.as_ref(), &format!("SELECT k, v FROM {qualified} ORDER BY k")).await;
    let key = read
        .iter()
        .map(|row| row[0].clone())
        .find(|key| matches!(key, Value::Bytes(_)))
        .expect("the key that is not UTF-8");
    assert_eq!(key, Value::Bytes(vec![0xff, 0x41]));
    edit(connection.as_ref(), &name, vec![key], 1, Value::Text("new".to_owned())).await;

    let edited = count(
        connection.as_ref(),
        &format!("SELECT count() FROM {qualified} WHERE k = unhex('ff41') AND v = 'new'"),
    )
    .await;
    let untouched = count(
        connection.as_ref(),
        &format!("SELECT count() FROM {qualified} WHERE k = 'A' AND v = 'other'"),
    )
    .await;
    assert_eq!((edited, untouched), (1, 1));
    connection.close().await.expect("a close");
}

/// Whether `text` holds the JSON key `b` before the key `a`.
fn b_before_a(text: &str) -> bool {
    match (text.find("\"b\""), text.find("\"a\"")) {
        (Some(b), Some(a)) => b < a,
        _ => false,
    }
}

/// A map and a named tuple keep the order the server wrote their keys
/// in, through the driver and through a JSON export, which a sorted
/// JSON map would lose.
#[tokio::test]
#[ignore = "requires docker"]
async fn map_and_tuple_keep_server_key_order() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;

    let result = connection
        .query_bound(
            &statement("SELECT map('b', 1, 'a', 2) AS m, CAST((1, 2) AS Tuple(b UInt8, a UInt8)) AS t"),
            RowLimit::EDITOR_DEFAULT,
            within(CALL),
        )
        .await
        .expect("a read");

    let row = result.rows.first().expect("one row");
    assert_eq!(row.len(), 2);
    for value in row {
        let text = tablepro_core::export::value_to_text(value).expect("the value's text");
        assert!(b_before_a(&text), "the keys were reordered: {text}");
    }
    let json = tablepro_core::export::render_json(&result.columns, &result.rows).expect("the export");
    let exported: serde_json::Value = serde_json::from_str(&json).expect("the export is JSON");
    for column in ["m", "t"] {
        let text = exported[0][column].as_str().unwrap_or_default();
        assert!(b_before_a(text), "the export reordered {column}: {json}");
    }
    connection.close().await.expect("a close");
}

/// Duplicate Rows inserts the values the grid read.
#[tokio::test]
#[ignore = "requires docker"]
async fn a_copied_row_keeps_its_arrays() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let name = unique("lists");
    let qualified = quoted(&name);
    setup(
        connection.as_ref(),
        &[
            &format!(
                "CREATE TABLE {qualified} (id Int32, t Array(Nullable(String)), n Array(Array(Int32)), \
                 d Array(Decimal(38, 18)), f Array(Float64), m Map(String, Int32), u Tuple(String, Int8), \
                 md Map(UInt64, Decimal(38, 18)), mm Map(Date, Map(FixedString(2), Array(Nullable(String)))), \
                 ud Tuple(a Decimal(38, 18), `b c` Int128, z DateTime64(3, 'UTC')), \
                 am Array(Map(UInt8, UInt256)), p Point) \
                 ENGINE = MergeTree ORDER BY id"
            ),
            &format!(
                "INSERT INTO {qualified} VALUES (1, ['a,b', 'it''s', 'back\\\\slash', NULL], [[1, 2], [3]], \
                 [toDecimal128('12345678901234567.123456789012345678', 18)], [1.5, -2], map('a', 1), ('x', -1), \
                 map(7, toDecimal128('12345678901234567.123456789012345678', 18)), \
                 map(toDate('2020-01-01'), map('ab', ['it''s', NULL, 'tab\\t'])), \
                 (toDecimal128('12345678901234567.123456789012345678', 18), \
                  toInt128('170141183460469231731687303715884105727'), '2020-01-01 01:02:03.123'), \
                 [map(1, toUInt256('115792089237316195423570985008687907853269984665640564039457584007913129639935'))], \
                 (1.5, -2))"
            ),
        ],
    )
    .await;
    let read = rows(connection.as_ref(), &format!("SELECT * EXCEPT id FROM {qualified}")).await;
    assert!(matches!(read[0][0], Value::Array(_)), "{:?}", read[0][0]);

    let cells = std::iter::once(Value::Int(2)).chain(read[0].iter().cloned());
    let changes = ChangeSet {
        changes: vec![RowChange::Insert {
            cells: cells.map(CellInput::Value).collect(),
        }],
    };
    let batch = planned(connection.as_ref(), &table(&name), &changes).await;
    connection
        .write_batch(&batch, within(CALL))
        .await
        .expect("the planned insert");

    let copied = rows(
        connection.as_ref(),
        &format!("SELECT * EXCEPT id FROM {qualified} WHERE id = 2"),
    )
    .await;
    assert_eq!(copied, read);

    // A SQL export writes the same values as literals.
    let dialect = connection.dialect();
    let untyped = ColumnType::untyped_text("String");
    let literals: Vec<String> = read[0]
        .iter()
        .map(|value| dialect.literal(value, &untyped).expect("a literal"))
        .collect();
    let insert = format!("INSERT INTO {qualified} VALUES (3, {})", literals.join(", "));
    setup(connection.as_ref(), &[&insert]).await;
    let exported = rows(
        connection.as_ref(),
        &format!("SELECT * EXCEPT id FROM {qualified} WHERE id = 3"),
    )
    .await;
    assert_eq!(exported, read);
    connection.close().await.expect("a close");
}

// 26.3 reads some of these as a neighbouring float where a parameter or a cast names the type.
#[tokio::test]
#[ignore = "requires docker"]
async fn a_float_keeps_every_bit_and_finds_its_row() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let name = unique("floats");
    let qualified = quoted(&name);
    setup(
        connection.as_ref(),
        &[&format!(
            "CREATE TABLE {qualified} (f Float64, n Nullable(Float32), v Int32) ENGINE = MergeTree ORDER BY f"
        )],
    )
    .await;
    let floats: Vec<(f64, f32)> = (-37_i32..=37)
        .map(|step| {
            let leading = 1.0 + (f64::from(step) * 0.618_033_988_749_894_9).rem_euclid(1.0) * 8.0;
            let wide = format!("{leading:.16}e{}", step * 8);
            let narrow = format!("{leading:.7}e{step}");
            (wide.parse().expect("a float"), narrow.parse().expect("a float"))
        })
        .chain([
            (9.006184501867081e127, 9.561441e17),
            (7.626102389080044e-21, 8.106354e-24),
            (f64::MAX, f32::MAX),
            (1.66, 6.97),
            (0.5, -0.0),
        ])
        .collect();
    let mut sorted = floats.clone();
    sorted.sort_by(|left, right| left.0.total_cmp(&right.0));
    let expected = |v: i64| -> Vec<Vec<Value>> {
        let bytes = |(wide, narrow): &(f64, f32)| {
            let bytes = [wide.to_le_bytes().as_slice(), narrow.to_le_bytes().as_slice()].concat();
            tablepro_core::hex::encode_lower(&bytes)
        };
        sorted
            .iter()
            .map(|pair| vec![Value::Text(bytes(pair)), Value::Int(v)])
            .collect()
    };
    let stored = format!("SELECT lower(concat(hex(f), hex(n))), v FROM {qualified} ORDER BY f");

    let inserts = floats
        .iter()
        .map(|(wide, narrow)| RowChange::Insert {
            cells: [Value::Float64(*wide), Value::Float32(*narrow), Value::Int(0)]
                .map(CellInput::Value)
                .to_vec(),
        })
        .collect();
    save(connection.as_ref(), &name, inserts).await;
    assert_eq!(rows(connection.as_ref(), &stored).await, expected(0));

    let updates = floats
        .iter()
        .map(|(wide, narrow)| {
            RowChange::Update(RowUpdate {
                key: vec![Value::Float64(*wide)],
                assignments: vec![
                    (1, CellInput::Value(Value::Float32(*narrow))),
                    (2, CellInput::Value(Value::Int(1))),
                ],
                read: Vec::new(),
            })
        })
        .collect();
    save(connection.as_ref(), &name, updates).await;
    assert_eq!(rows(connection.as_ref(), &stored).await, expected(1));

    let dialect = connection.dialect();
    let float = ColumnType::untyped_text("Float64");
    let literal = |value: Value| dialect.literal(&value, &float).expect("a literal");
    let literals: Vec<String> = floats
        .iter()
        .map(|(wide, narrow)| {
            let (wide, narrow) = (literal(Value::Float64(*wide)), literal(Value::Float32(*narrow)));
            format!("({wide}, {narrow}, 2)")
        })
        .collect();
    setup(
        connection.as_ref(),
        &[
            &format!("TRUNCATE TABLE {qualified}"),
            &format!("INSERT INTO {qualified} VALUES {}", literals.join(", ")),
        ],
    )
    .await;
    assert_eq!(rows(connection.as_ref(), &stored).await, expected(2));
    connection.close().await.expect("a close");
}

#[tokio::test]
#[ignore = "requires docker"]
async fn an_exported_float_array_keeps_every_bit() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let name = unique("float_arrays");
    let qualified = quoted(&name);
    setup(
        connection.as_ref(),
        &[&format!(
            "CREATE TABLE {qualified} (i Int32, v Array(Nullable(Float64)), n Array(Array(Float32))) ENGINE = MergeTree ORDER BY i"
        )],
    )
    .await;
    let columns = connection
        .fetch_columns(&table(&name), within(CALL))
        .await
        .expect("the columns");
    let wide = [
        Some(1.66),
        Some(5e9),
        None,
        Some(-0.0),
        Some(f64::NAN),
        Some(f64::NEG_INFINITY),
    ];
    let narrow = [6.97_f32, 5e9, -0.0];
    let literal = |value: Value, column: usize| {
        connection
            .dialect()
            .literal(&value, &columns[column].column_type)
            .expect("a literal")
    };
    let wides = literal(
        Value::Array(
            wide.iter()
                .map(|float| float.map_or(Value::Null, Value::Float64))
                .collect(),
        ),
        1,
    );
    let narrows = literal(
        Value::Array(vec![
            Value::Array(narrow.iter().copied().map(Value::Float32).collect()),
            Value::Array(Vec::new()),
        ]),
        2,
    );
    setup(
        connection.as_ref(),
        &[&format!(
            "INSERT INTO {qualified} VALUES (1, [], []), (2, {wides}, {narrows})"
        )],
    )
    .await;
    let bits = |float: f64| tablepro_core::hex::encode_lower(&float.to_le_bytes());
    let stored = format!(
        "SELECT arrayStringConcat(arrayMap(x -> if(isNull(x), 'NULL', if(isNaN(x), 'nan', lower(hex(assumeNotNull(x))))), v), ' '), \
         arrayStringConcat(arrayMap(x -> lower(hex(x)), n[1]), ' '), toString(length(n)) \
         FROM {qualified} WHERE i = 2"
    );
    let words: Vec<String> = wide
        .iter()
        .map(|float| match float {
            None => "NULL".to_owned(),
            Some(float) if float.is_nan() => "nan".to_owned(),
            Some(float) => bits(*float),
        })
        .collect();
    let narrow_words: Vec<String> = narrow
        .iter()
        .map(|float| tablepro_core::hex::encode_lower(&float.to_le_bytes()))
        .collect();
    assert_eq!(
        rows(connection.as_ref(), &stored).await,
        [[words.join(" "), narrow_words.join(" "), "2".to_owned()].map(Value::Text)]
    );
    connection.close().await.expect("a close");
}
