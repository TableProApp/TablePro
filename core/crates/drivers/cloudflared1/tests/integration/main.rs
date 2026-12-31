//! Cloudflare D1 against a real database.
//!
//! D1 has no local server to run in a container, so there is no Docker
//! conformance fixture yet (see docs/drivers/cloudflared1.md). These
//! tests reach a real D1 database and are ignored unless `TABLEPRO_D1_*`
//! name one.

#![expect(
    clippy::expect_used,
    reason = "a setup helper fails a test the way the test functions themselves do"
)]

use std::sync::Arc;
use std::time::Duration;

use secrecy::SecretString;
use tablepro_core::statement::{Statement, StatementBuilder};
use tablepro_core::{
    CallOptions, ConnectEnvironment, ConnectOptions, ConnectTarget, Credentials, DatabaseDriver, NetworkEndpoint,
    NetworkTarget, RowLimit, TlsConfig, Transport, Value, WorkspaceSettings,
};
use tablepro_driver_cloudflared1::CloudflareD1Driver;
use tablepro_net::DirectTcpTransport;
use tablepro_test_support::conformance::test_liveness;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

const CALL: Duration = Duration::from_secs(30);

fn within(limit: Duration) -> CallOptions {
    CallOptions::new(Some(Instant::now() + limit), CancellationToken::new())
}

fn statement(sql: &str) -> Statement {
    let mut builder = StatementBuilder::new();
    builder.push_sql(sql);
    builder.finish()
}

/// The account, database and token name a real D1 database. The host is
/// the Cloudflare API, overridable for a gateway.
fn live_options() -> Option<ConnectOptions> {
    let account = std::env::var("TABLEPRO_D1_ACCOUNT").ok()?;
    let database = std::env::var("TABLEPRO_D1_DATABASE").ok()?;
    let token = std::env::var("TABLEPRO_D1_TOKEN").ok()?;
    let host = std::env::var("TABLEPRO_D1_HOST").unwrap_or_else(|_| "api.cloudflare.com".to_owned());
    let liveness = test_liveness();
    let endpoint = NetworkEndpoint::new(&host, 443).expect("a valid endpoint");
    let transport: Arc<dyn Transport> = Arc::new(DirectTcpTransport::new(endpoint, &liveness));
    Some(ConnectOptions {
        target: ConnectTarget::Network(NetworkTarget {
            transport,
            credentials: Credentials::Password {
                username: account,
                password: SecretString::from(token),
            },
            database: Some(database),
            tls: TlsConfig::verify_full(),
            options: Default::default(),
        }),
        workspace_settings: WorkspaceSettings::workspace(false),
        liveness,
        environment: ConnectEnvironment::new("test"),
    })
}

#[tokio::test]
#[ignore = "requires Cloudflare D1 credentials in TABLEPRO_D1_*"]
async fn a_live_database_answers_a_round_trip() {
    let Some(options) = live_options() else {
        return;
    };
    let connection = CloudflareD1Driver
        .connect(options, CancellationToken::new())
        .await
        .expect("a connection");

    let result = connection
        .query_bound(&statement("SELECT 1 AS one"), RowLimit::EDITOR_DEFAULT, within(CALL))
        .await
        .expect("a read");
    assert_eq!(result.rows, vec![vec![Value::Int(1)]]);

    connection.close().await.expect("close");
}
