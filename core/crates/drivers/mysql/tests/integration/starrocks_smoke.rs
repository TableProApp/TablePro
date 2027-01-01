//! THROWAWAY StarRocks validation smoke (ship-4 post-merge, 2027-01-02).
//! Not a fixture. To run: copy into
//! core/crates/drivers/mysql/tests/integration/starrocks_smoke.rs, add
//! `mod starrocks_smoke;` to that dir's main.rs (after `mod server_time_zone;`),
//! start `docker run -d --name starrocks-smoke -p 9030:9030 -p 8030:8030 -p 8040:8040 starrocks/allin1-ubuntu:latest`,
//! wait until `SHOW BACKENDS` shows Alive:true, then
//! `~/.claude/halogen-codex/lane.sh cargo <worktree> test -p tablepro-driver-mysql --test integration starrocks_smoke -- --ignored --nocapture`.
//! Revert both files + `docker rm -f starrocks-smoke && docker image rm starrocks/allin1-ubuntu` after. Needs >=40 GB free (peer).

use std::sync::Arc;

use tablepro_core::meta::ObjectScope;
use tablepro_core::{Connection, Credentials, DatabaseDriver, RowLimit, TableRef, TlsConfig, WorkspaceSettings};
use tablepro_driver_mysql::StarRocksDriver;
use tablepro_test_support::conformance::test_liveness;
use tokio_util::sync::CancellationToken;

use crate::support::{CALL, direct, options_over, run_ok, session, statement, within};

fn host_port() -> (String, u16) {
    let addr = std::env::var("TABLEPRO_TEST_STARROCKS").unwrap_or_else(|_| "127.0.0.1:9030".to_owned());
    let (host, port) = addr.rsplit_once(':').expect("host:port");
    (host.to_owned(), port.parse().expect("a port"))
}

fn creds() -> Credentials {
    Credentials::Password {
        username: "root".to_owned(),
        password: secrecy::SecretString::from(String::new()),
    }
}

async fn connect_tls(tls: TlsConfig) -> Result<Arc<dyn Connection>, tablepro_core::DriverError> {
    let (host, port) = host_port();
    let liveness = test_liveness();
    let options = options_over(
        direct(&host, port, &liveness),
        creds(),
        "information_schema",
        tls,
        WorkspaceSettings::workspace(false),
        liveness,
    );
    StarRocksDriver.connect(options, CancellationToken::new()).await
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires a running starrocks/allin1 on 9030"]
async fn starrocks_connect_catalog_and_read() {
    let connection = connect_tls(TlsConfig::disabled())
        .await
        .expect("a StarRocks connection");

    println!("server: {:?}", connection.server_info());

    let session = session(connection.as_ref()).await;
    run_ok(session.as_ref(), "DROP DATABASE IF EXISTS tablepro_smoke").await;
    run_ok(session.as_ref(), "CREATE DATABASE tablepro_smoke").await;
    run_ok(
        session.as_ref(),
        "CREATE TABLE tablepro_smoke.t (id INT, name VARCHAR(50)) \
         DISTRIBUTED BY HASH(id) BUCKETS 1 PROPERTIES(\"replication_num\" = \"1\")",
    )
    .await;
    run_ok(
        session.as_ref(),
        "INSERT INTO tablepro_smoke.t VALUES (1, 'a'), (2, 'b')",
    )
    .await;

    let schemas = connection.list_schemas(within(CALL)).await.expect("list_schemas");
    println!("schemas: {:?}", schemas.iter().map(|s| &s.name).collect::<Vec<_>>());
    assert!(
        schemas.iter().any(|s| s.name == "tablepro_smoke"),
        "new database not listed"
    );

    let objects = connection
        .list_objects(&ObjectScope::Schema("tablepro_smoke".to_owned()), within(CALL))
        .await
        .expect("list_objects");
    println!(
        "objects: {:?}",
        objects.iter().map(|o| (&o.name, o.kind)).collect::<Vec<_>>()
    );
    assert!(objects.iter().any(|o| o.name == "t"), "table not listed");

    let table = TableRef::new(Some("tablepro_smoke".to_owned()), "t");
    let columns = connection
        .fetch_columns(&table, within(CALL))
        .await
        .expect("fetch_columns");
    println!(
        "columns: {:?}",
        columns
            .iter()
            .map(|c| (&c.name, &c.column_type.name))
            .collect::<Vec<_>>()
    );
    assert!(columns.iter().any(|c| c.name == "id"), "id column missing");
    assert!(columns.iter().any(|c| c.name == "name"), "name column missing");

    let rows = connection
        .query_bound(
            &statement("SELECT id, name FROM tablepro_smoke.t ORDER BY id"),
            RowLimit::EDITOR_DEFAULT,
            within(CALL),
        )
        .await
        .expect("read")
        .rows;
    println!("rows: {rows:?}");
    assert_eq!(rows.len(), 2, "expected two rows");

    // The app runs EXPLAIN through the editor session (text protocol), the way a query tab does.
    let explain = run_ok(session.as_ref(), "EXPLAIN SELECT id, name FROM tablepro_smoke.t").await;
    let explain_rows = explain.rows();
    println!("explain rows: {}", explain_rows.len());
    for row in &explain_rows {
        println!("explain: {row:?}");
    }
    assert!(!explain_rows.is_empty(), "EXPLAIN returned no rows");

    run_ok(session.as_ref(), "DROP DATABASE tablepro_smoke").await;
    connection.close().await.expect("close");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires a running starrocks/allin1 on 9030"]
async fn starrocks_tls_required_against_a_plaintext_server_fails() {
    let result = connect_tls(TlsConfig::verify_full()).await;
    match &result {
        Ok(_) => println!("tls-required result: Ok(connection)"),
        Err(error) => println!("tls-required result: Err({error:?})"),
    }
    assert!(
        result.is_err(),
        "TLS-required connect to a plaintext StarRocks should fail"
    );
}
