use tablepro_core::export::value_text;

use crate::support::{columns, connect, owned, rows, setup, start, text};

const ZONED: &str = r#"CASE WHEN TO_CHAR("ZONED", 'TZR') LIKE '%:%' THEN TO_CHAR("ZONED", 'YYYY-MM-DD HH24:MI:SS.FFTZH:TZM') ELSE REGEXP_REPLACE(TO_CHAR("ZONED", 'YYYY-MM-DD HH24:MI:SS.FF9'), '([.]0{9}|(000){1,2})$') || TO_CHAR("ZONED", ' TZR') END"#;

// The SQL the Mac and iPhone filters write for a date, copied from OracleTemporalText.swift: a change there changes this.
const SHOWN: [(&str, &str); 4] = [
    ("DAY", r#"TO_CHAR("DAY", 'YYYY-MM-DD HH24:MI:SS')"#),
    ("MOMENT", r#"TO_CHAR("MOMENT", 'YYYY-MM-DD HH24:MI:SS.FF')"#),
    ("ZONED", ZONED),
    (
        "HERE",
        r#"TO_CHAR(CAST("HERE" AS TIMESTAMP(3) WITH TIME ZONE), 'YYYY-MM-DD HH24:MI:SS.FFTZH:TZM')"#,
    ),
];

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_date_is_found_by_a_part_of_the_text_the_grid_shows() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let connection = connection.as_ref();
    setup(
        connection,
        &[
            "CREATE TABLE shown_dates (id NUMBER(5) PRIMARY KEY, day DATE, moment TIMESTAMP(3), \
             zoned TIMESTAMP(6) WITH TIME ZONE, here TIMESTAMP(3) WITH LOCAL TIME ZONE)",
            "INSERT INTO shown_dates VALUES (1, TIMESTAMP '2024-07-02 13:14:15', TIMESTAMP '2024-07-02 13:14:15.12', \
             TIMESTAMP '2024-07-02 13:14:15.5 +07:00', TIMESTAMP '2024-07-02 13:14:15.5 +00:00')",
            "INSERT INTO shown_dates VALUES (2, DATE '2023-12-09', TIMESTAMP '2023-12-09 23:59:01', \
             TIMESTAMP '2023-12-09 23:59:01 Europe/Paris', TIMESTAMP '2023-12-09 23:59:01 +00:00')",
            "INSERT INTO shown_dates (id, zoned) VALUES (3, TIMESTAMP '1999-03-04 05:06:07.25 Asia/Tokyo')",
            "INSERT INTO shown_dates (id, zoned) VALUES (4, TIMESTAMP '1999-03-04 05:06:08.123456 Asia/Tokyo')",
        ],
    )
    .await;
    let columns = columns(connection, &owned("SHOWN_DATES")).await;

    for (name, shown) in SHOWN {
        let column = columns
            .iter()
            .find(|column| column.name == name)
            .expect("the date's column");
        let read = format!(r#"SELECT "{name}", {shown} FROM shown_dates WHERE "{name}" IS NOT NULL ORDER BY id"#);
        for row in rows(connection, &read).await {
            let cell = value_text(&row[0], &column.column_type).expect("a cell's text");
            let written = text(&row[1]);
            // Oracle writes a region in capitals, so the apps ignore case when they match this text.
            if name == "ZONED" {
                assert_eq!(written.to_lowercase(), cell.to_lowercase(), "{name}");
            } else {
                assert_eq!(written, cell, "{name}");
            }
        }
    }

    for (name, part, found) in [
        ("DAY", "%24-07-02 13:14%", &["1"][..]),
        ("DAY", "2023-12-09 00:00:00", &["2"]),
        ("MOMENT", "%15.120", &["1"]),
        ("MOMENT", "2023-12-09%", &["2"]),
        ("ZONED", "%15.500000+07:00", &["1"]),
        ("ZONED", "%59:01 europe/par%", &["2"]),
        ("ZONED", "1999-03-04%tokyo", &["3", "4"]),
        ("ZONED", "%07.250 asia%", &["3"]),
        ("HERE", "%15.500%", &["1"]),
    ] {
        let (_, shown) = SHOWN
            .iter()
            .find(|(column, _)| *column == name)
            .expect("the column's text");
        let search =
            format!("SELECT id FROM shown_dates WHERE LOWER({shown}) LIKE LOWER('{part}') ESCAPE '!' ORDER BY id");
        let ids: Vec<String> = rows(connection, &search)
            .await
            .iter()
            .map(|row| text(&row[0]))
            .collect();
        assert_eq!(ids, found, "{name} {part}");
    }
}
