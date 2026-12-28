//! The dump round trip on PostgreSQL: the sample out as a SQL file, into
//! an empty database through the SQL file import, and out again the same.

use std::time::Duration;

use async_trait::async_trait;
use tablepro_core::dump::{DumpOutput, DumpOutputClosed, DumpRequest, DumpScope, write_dump};
use tablepro_core::import::{SqlImportEnd, SqlImportErrorPolicy, SqlImportOptions, run_sql_import};
use tablepro_core::{TlsConfig, WorkspaceSettings};
use tablepro_test_support::conformance::test_liveness;
use tokio_util::sync::CancellationToken;

use crate::support::{
    connect, connect_with, direct, options_over, password, rows, run_ok, session, setup, start, within,
};

const STEP: Duration = Duration::from_secs(60);

/// Every column as the server's own text, and `"char"` as its number,
/// so nothing this driver reads wrong twice can look the same.
const KEPT: &str = "SELECT id, c::int, f::\"char\"::int, v::text, o::text, h::text, hs::text, r::text, nr::text, \
                    t::text, n::text, b::text, m::text, x::text, j::text, s::text, z::text FROM kept ORDER BY id";

#[derive(Default)]
struct File(Vec<u8>);

#[async_trait]
impl DumpOutput for File {
    async fn write(&mut self, bytes: Vec<u8>) -> Result<(), DumpOutputClosed> {
        self.0.extend_from_slice(&bytes);
        Ok(())
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn chars_vectors_hstores_ranges_and_arrays_load_back_as_they_were() {
    let fixture = start().await;
    let source = connect(&fixture, false).await;
    setup(
        source.as_ref(),
        &[
            "CREATE EXTENSION hstore",
            "CREATE TYPE mood AS ENUM ('calm', 'very cross')",
            "CREATE DOMAIN flag AS \"char\"",
            "CREATE TABLE kept (id int PRIMARY KEY, c \"char\", f flag, v int2vector, o oidvector, h hstore, \
             hs hstore[], r int4range, nr numrange, t text[], n int[], b bytea[], m mood[], x box[], j jsonb[], s timestamptz[], \
             z int[])",
            r#"INSERT INTO kept VALUES
             (1, '', 'r', '1 2', '23 25', 'color=>red, "a b"=>"say \"hi\"", none=>NULL',
              ARRAY['a=>"x,y"'::hstore, NULL],
              '[10,20)', '(1.5,)', ARRAY['a,b', 'say "hi"', 'back\slash', 'NULL', NULL, '', ' ', '{}', 'it''s'],
              '{{1,NULL},{3,4}}', ARRAY['\x0aff'::bytea], '{calm,"very cross"}', '{(1,1),(0,0);(3,3),(2,2)}',
              ARRAY['{"a": [1, "x"]}'::jsonb], '{2024-06-15 08:30:00.123456+02}', '[2:3]={7,NULL}'),
             (2, (-23)::"char", (-23)::"char", '', '', '', '{}', 'empty', 'empty', '{}', '{}', '{}', '{NULL}', '{}', '{}',
              '{infinity}', '{}'),
             (3, (-128)::"char", '', '-1', '0', 'k=>""', NULL, '(,)', '[1,1]', NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL),
             (4, '\', NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL),
             (5, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL)"#,
        ],
    )
    .await;

    let mut output = File::default();
    let request = DumpRequest {
        scope: DumpScope::Database,
        data: true,
    };
    let report = write_dump(source.as_ref(), &request, &mut output, within(STEP))
        .await
        .expect("the dump");
    let file = String::from_utf8(output.0).expect("the dump is UTF-8");
    assert!(report.omitted.is_empty(), "values left out: {report:?}\n{file}");
    assert!(!file.contains('\0'), "no server reads a NUL in a script:\n{file}");

    let admin = session(source.as_ref()).await;
    run_ok(admin.as_ref(), "CREATE DATABASE loaded").await;
    let liveness = test_liveness();
    let target = connect_with(options_over(
        direct(fixture.host(), fixture.port(), &liveness),
        password(&fixture.password_credentials()),
        "loaded",
        TlsConfig::disabled(),
        WorkspaceSettings::workspace(false),
        liveness,
    ))
    .await;
    let loader = session(target.as_ref()).await;
    let loaded = run_sql_import(
        loader.as_ref(),
        target.dialect().as_ref(),
        Box::new(std::io::Cursor::new(file.clone().into_bytes())),
        SqlImportOptions {
            on_error: SqlImportErrorPolicy::Stop,
            one_transaction: true,
        },
        &mut |_| {},
        &CancellationToken::new(),
    )
    .await;
    assert!(
        loaded.end == SqlImportEnd::Completed && loaded.failed == 0,
        "the dump did not load: {loaded:?}\n{file}"
    );

    let expected = rows(source.as_ref(), KEPT).await;
    assert_eq!(expected.len(), 5);
    assert_eq!(rows(target.as_ref(), KEPT).await, expected, "{file}");
}

mod suite {
    use crate::conformance_engine::PgEngine;

    tablepro_test_support::dump_suite! {
        engine: PgEngine,
        docker: true,
    }
}
