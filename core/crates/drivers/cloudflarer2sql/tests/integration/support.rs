//! The bucket the live tests reach, and one-line calls.

use std::sync::Arc;
use std::time::Duration;

use secrecy::SecretString;
use tablepro_core::statement::{Statement, StatementBuilder};
use tablepro_core::{
    CallOptions, ConnectEnvironment, ConnectOptions, ConnectTarget, Connection, Credentials, DatabaseDriver,
    NetworkEndpoint, NetworkTarget, TlsConfig, Transport, WorkspaceSettings,
};
use tablepro_driver_cloudflarer2sql::CloudflareR2SqlDriver;
use tablepro_net::DirectTcpTransport;
use tablepro_test_support::conformance::test_liveness;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

pub const CALL: Duration = Duration::from_secs(60);

pub fn within(limit: Duration) -> CallOptions {
    CallOptions::new(Some(Instant::now() + limit), CancellationToken::new())
}

pub fn statement(sql: &str) -> Statement {
    let mut builder = StatementBuilder::new();
    builder.push_sql(sql);
    builder.finish()
}

#[derive(Clone)]
pub struct Live {
    account: String,
    bucket: String,
    token: SecretString,
}

pub fn live() -> Option<Live> {
    Some(Live {
        account: std::env::var("TABLEPRO_R2SQL_ACCOUNT").ok()?,
        bucket: std::env::var("TABLEPRO_R2SQL_BUCKET").ok()?,
        token: SecretString::from(std::env::var("TABLEPRO_R2SQL_TOKEN").ok()?),
    })
}

impl Live {
    pub fn with_token(&self, token: &str) -> Self {
        Self {
            token: SecretString::from(token.to_owned()),
            ..self.clone()
        }
    }

    pub fn options(&self) -> ConnectOptions {
        let liveness = test_liveness();
        let endpoint = NetworkEndpoint::new("api.sql.cloudflarestorage.com", 443).expect("a valid endpoint");
        let transport: Arc<dyn Transport> = Arc::new(DirectTcpTransport::new(endpoint, &liveness));
        ConnectOptions {
            target: ConnectTarget::Network(NetworkTarget {
                transport,
                credentials: Credentials::Password {
                    username: self.account.clone(),
                    password: self.token.clone(),
                },
                database: Some(self.bucket.clone()),
                tls: TlsConfig::verify_full(),
                options: Default::default(),
            }),
            workspace_settings: WorkspaceSettings::workspace(true),
            liveness,
            environment: ConnectEnvironment::new("test"),
        }
    }
}

pub async fn connect(live: &Live) -> Arc<dyn Connection> {
    CloudflareR2SqlDriver
        .connect(live.options(), CancellationToken::new())
        .await
        .expect("a connection")
}
