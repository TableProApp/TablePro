//! Basin SQL, formerly R2 SQL, against a real bucket.
//!
//! It has no local server, so these tests reach a real bucket and are
//! ignored unless `TABLEPRO_R2SQL_*` name one
//! (see docs/drivers/cloudflarer2sql.md). They only read.

#![expect(
    clippy::expect_used,
    reason = "a setup helper fails a test the way the test functions themselves do"
)]

mod support;

use tablepro_core::meta::ObjectScope;
use tablepro_core::{DatabaseDriver, DriverError, ErrorCategory, RowLimit, TableRef};
use tablepro_driver_cloudflarer2sql::CloudflareR2SqlDriver;
use tokio_util::sync::CancellationToken;

use support::{CALL, connect, live, statement, within};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a Cloudflare bucket and token in TABLEPRO_R2SQL_*"]
async fn a_wrong_token_is_a_failed_login_that_names_the_permissions() {
    let Some(live) = live() else {
        return;
    };
    let error = CloudflareR2SqlDriver
        .connect(live.with_token("not-a-token").options(), CancellationToken::new())
        .await
        .err()
        .expect("a wrong token was accepted");

    assert_eq!(error.category(), ErrorCategory::Authentication, "{error:?}");
    assert!(
        matches!(&error, DriverError::Auth { diagnostics: Some(diagnostics) } if diagnostics.hint.is_some()),
        "{error:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a Cloudflare bucket and token in TABLEPRO_R2SQL_*"]
async fn the_catalog_lists_namespaces_their_tables_and_columns() {
    let Some(live) = live() else {
        return;
    };
    let connection = connect(&live).await;
    let schemas = connection.list_schemas(within(CALL)).await.expect("the namespaces");
    assert!(!schemas.is_empty(), "the bucket's catalog has no namespace");

    for schema in &schemas {
        let scope = ObjectScope::Schema(schema.name.clone());
        let tables = connection
            .list_objects(&scope, within(CALL))
            .await
            .expect("the tables of a namespace");
        for table in tables {
            let columns = connection
                .fetch_columns(&TableRef::new(table.schema.clone(), table.name.as_str()), within(CALL))
                .await
                .expect("the columns of a table");
            assert!(!columns.is_empty(), "{table:?}");
        }
    }
    connection.close().await.expect("a close");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a Cloudflare bucket and token in TABLEPRO_R2SQL_*"]
async fn a_refused_statement_keeps_the_servers_reason() {
    let Some(live) = live() else {
        return;
    };
    let connection = connect(&live).await;
    for (sql, reason) in [
        ("SELECT 1", "must reference at least one table"),
        ("DROP TABLE nope.nope", "DDL and DML statements are disabled"),
        ("SELECT * FROM nope.nope LIMIT 1", "not found"),
    ] {
        let refused = connection
            .query_bound(&statement(sql), RowLimit::EDITOR_DEFAULT, within(CALL))
            .await;
        let Err(DriverError::Server(diagnostics)) = &refused else {
            panic!("{sql}: {refused:?}");
        };
        assert!(diagnostics.message.contains(reason), "{sql}: {diagnostics:?}");
    }
    connection.close().await.expect("a close");
}
