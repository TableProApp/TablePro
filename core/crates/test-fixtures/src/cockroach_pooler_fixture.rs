use testcontainers::core::{IntoContainerPort, WaitFor};
use testcontainers::{ContainerAsync, GenericImage, ImageExt};

use crate::container_file::with_files;
use crate::container_start::start_container;
use crate::{CockroachFixture, ContainerFile, FixtureError, FixtureImage, PoolMode, TestNetwork};

const CONTAINER_PORT: u16 = 5432;
const NETWORK_ROLE: &str = "pgbouncer";

/// PgBouncer with transaction pooling in front of a CockroachDB node. It
/// ignores no startup parameter, so it turns away a login that sends one
/// it does not track, as an unconfigured PgBouncer does.
pub struct CockroachPoolerFixture {
    // Dropped before the node it points at.
    _container: ContainerAsync<GenericImage>,
    upstream: CockroachFixture,
    host: String,
    port: u16,
}

impl CockroachPoolerFixture {
    pub async fn start() -> Result<Self, FixtureError> {
        let network = TestNetwork::new();
        let upstream = CockroachFixture::start_in(&network).await?;
        let files = Self::files(&network.container_name(CockroachFixture::NETWORK_ROLE), &upstream);
        let container = start_container(|| {
            let request = FixtureImage::PGBOUNCER
                .generic()
                .with_exposed_port(CONTAINER_PORT.tcp())
                .with_wait_for(WaitFor::message_on_either_std("process up"))
                .with_network(network.name())
                .with_container_name(network.container_name(NETWORK_ROLE));
            with_files(request, files.clone())
        })
        .await?;
        let host = container.get_host().await?.to_string();
        let port = container.get_host_port_ipv4(CONTAINER_PORT).await?;
        Ok(Self {
            _container: container,
            upstream,
            host,
            port,
        })
    }

    fn files(upstream_host: &str, upstream: &CockroachFixture) -> Vec<ContainerFile> {
        let database = upstream.database();
        let configuration = format!(
            "[databases]\n\
             {database} = host={upstream_host} port={port} dbname={database}\n\
             \n\
             [pgbouncer]\n\
             listen_addr = 0.0.0.0\n\
             listen_port = {CONTAINER_PORT}\n\
             auth_type = trust\n\
             auth_file = /etc/pgbouncer/userlist.txt\n\
             pool_mode = {mode}\n\
             max_prepared_statements = 0\n",
            port = CockroachFixture::PORT,
            mode = PoolMode::Transaction.as_str(),
        );
        let credentials = upstream.password_credentials();
        let userlist = format!("\"{}\" \"{}\"\n", credentials.username, credentials.password);
        vec![
            ContainerFile::readable("/etc/pgbouncer/pgbouncer.ini", configuration),
            ContainerFile::readable("/etc/pgbouncer/userlist.txt", userlist),
        ]
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn upstream(&self) -> &CockroachFixture {
        &self.upstream
    }
}
