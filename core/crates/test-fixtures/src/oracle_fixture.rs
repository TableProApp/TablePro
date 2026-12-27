use std::time::Duration;

use testcontainers::core::{IntoContainerPort, WaitFor};
use testcontainers::{ContainerAsync, ContainerRequest, GenericImage, ImageExt};
use uuid::Uuid;

use crate::container_file::with_files;
use crate::container_start::start_container;
use crate::tls_front::TlsFront;
use crate::tls_server::ClientCertificate;
use crate::{
    ContainerFile, ExecOutput, FixtureCredentials, FixtureError, OracleVersion, ServerVersion, TestNetwork, TestPki,
};

const OWNER: &str = "TABLEPRO";
const LIMITED: &str = "TABLEPRO_LIMITED";
const ADMIN: &str = "SYSTEM";
const READY: &str = "DATABASE IS READY TO USE!";
const STARTUP_TIMEOUT: Duration = Duration::from_secs(300);

// The image turns off the breaks a stop is made of, which no server Oracle ships does.
const NETWORK_SCRIPT: &str = "#!/bin/bash\n\
    for file in \"$(readlink -f \"$ORACLE_BASE_HOME/network/admin/sqlnet.ora\")\" \
        \"$(readlink -f \"$ORACLE_HOME/network/admin/sqlnet.ora\")\"; do\n\
    [ -f \"$file\" ] && sed -i '/DISABLE_OOB/d;/BREAK_POLL_SKIP/d' \"$file\"\n\
    done\n\
    true\n";

struct TlsFronts {
    open: TlsFront,
    certificate_only: TlsFront,
}

pub struct OracleFixture {
    container: ContainerAsync<GenericImage>,
    pki: TestPki,
    tls: Option<TlsFronts>,
    password: String,
    host: String,
    port: u16,
    network_alias: Option<String>,
    version: OracleVersion,
}

impl OracleFixture {
    pub const CONTAINER_PORT: u16 = 1521;
    pub const NETWORK_ROLE: &'static str = "oracle";

    pub async fn start() -> Result<Self, FixtureError> {
        Self::launch(TestPki::generate()?, None).await
    }

    pub async fn start_in(network: &TestNetwork) -> Result<Self, FixtureError> {
        Self::launch(TestPki::generate()?, Some(network)).await
    }

    // Behind a port that speaks TLS, as Oracle's own TCPS listener does once its handshake is over.
    pub async fn start_tls() -> Result<Self, FixtureError> {
        Self::launch(TestPki::generate()?, None).await?.behind_tls().await
    }

    pub async fn start_tls_self_signed() -> Result<Self, FixtureError> {
        Self::launch(TestPki::generate_self_signed()?, None)
            .await?
            .behind_tls()
            .await
    }

    async fn behind_tls(mut self) -> Result<Self, FixtureError> {
        let behind = (self.host.clone(), self.port);
        self.tls = Some(TlsFronts {
            open: TlsFront::start(&self.pki, ClientCertificate::Optional, behind.clone()).await?,
            certificate_only: TlsFront::start(&self.pki, ClientCertificate::Required, behind).await?,
        });
        Ok(self)
    }

    async fn launch(pki: TestPki, network: Option<&TestNetwork>) -> Result<Self, FixtureError> {
        // Oracle 18 takes 30 bytes.
        let password: String = format!("Tp1_{}", Uuid::new_v4().simple()).chars().take(28).collect();
        let version = OracleVersion::selected()?;
        let network_alias = network.map(|network| network.container_name(Self::NETWORK_ROLE));
        let files = Self::files(version, &password);
        let container = start_container(|| {
            let mut request: ContainerRequest<GenericImage> = version
                .image()
                .generic()
                .with_exposed_port(Self::CONTAINER_PORT.tcp())
                .with_wait_for(WaitFor::message_on_stdout(READY))
                .with_startup_timeout(STARTUP_TIMEOUT)
                .with_env_var("ORACLE_PASSWORD", &password)
                .with_env_var("APP_USER", OWNER)
                .with_env_var("APP_USER_PASSWORD", &password);
            if let (Some(network), Some(alias)) = (network, &network_alias) {
                request = request.with_network(network.name()).with_container_name(alias);
            }
            with_files(request, files.clone())
        })
        .await?;
        let host = container.get_host().await?.to_string();
        let port = container.get_host_port_ipv4(Self::CONTAINER_PORT).await?;
        Ok(Self {
            container,
            pki,
            tls: None,
            password,
            host,
            port,
            network_alias,
            version,
        })
    }

    fn files(version: OracleVersion, password: &str) -> Vec<ContainerFile> {
        let service = version.service();
        let entered = match version.is_container() {
            true => format!("ALTER SESSION SET CONTAINER = {service};\n"),
            false => String::new(),
        };
        let grants = format!(
            "{entered}\
             GRANT CREATE VIEW, CREATE MATERIALIZED VIEW, CREATE SYNONYM, CREATE SEQUENCE, CREATE TRIGGER, \
             CREATE PROCEDURE, CREATE TYPE TO {OWNER};\n\
             GRANT SELECT ON sys.v_$session TO {OWNER};\n\
             GRANT SELECT ON sys.v_$sql TO {OWNER};\n\
             GRANT SELECT ON sys.v_$parameter TO {OWNER};\n\
             GRANT SELECT ON sys.v_$sql_plan_statistics_all TO {OWNER};\n\
             CREATE FUNCTION {OWNER}.WORK_FOR(seconds NUMBER) RETURN NUMBER IS\n\
             finish TIMESTAMP WITH TIME ZONE := SYSTIMESTAMP + NUMTODSINTERVAL(seconds, 'SECOND');\n\
             BEGIN WHILE SYSTIMESTAMP < finish LOOP NULL; END LOOP; RETURN 1; END;\n/\n\
             CREATE USER {LIMITED} IDENTIFIED BY \"{password}\";\n\
             GRANT CREATE SESSION TO {LIMITED};\n"
        );
        vec![
            ContainerFile::executable("/container-entrypoint-initdb.d/1-network.sh", NETWORK_SCRIPT),
            ContainerFile::readable("/container-entrypoint-initdb.d/2-users.sql", grants),
        ]
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn tls_port(&self) -> Option<u16> {
        self.tls.as_ref().map(|fronts| fronts.open.port())
    }

    pub fn certificate_port(&self) -> Option<u16> {
        self.tls.as_ref().map(|fronts| fronts.certificate_only.port())
    }

    pub fn network_alias(&self) -> Option<&str> {
        self.network_alias.as_deref()
    }

    pub fn service(&self) -> &'static str {
        self.version.service()
    }

    pub fn sid(&self) -> &'static str {
        self.version.sid()
    }

    pub fn version(&self) -> OracleVersion {
        self.version
    }

    pub fn pki(&self) -> &TestPki {
        &self.pki
    }

    pub fn password_credentials(&self) -> FixtureCredentials {
        FixtureCredentials::new(OWNER, &self.password)
    }

    // A login that may connect and nothing else.
    pub fn limited_credentials(&self) -> FixtureCredentials {
        FixtureCredentials::new(LIMITED, &self.password)
    }

    pub fn admin_credentials(&self) -> FixtureCredentials {
        FixtureCredentials::new(ADMIN, &self.password)
    }

    pub fn container(&self) -> &ContainerAsync<GenericImage> {
        &self.container
    }

    // The server's own names for network encryption and checksum levels and algorithms. Each login after this reads them.
    pub async fn set_network_encryption(&self, settings: &[(&str, &str)]) -> Result<ExecOutput, FixtureError> {
        let lines: String = settings
            .iter()
            .map(|(name, value)| format!("SQLNET.{name}={value}\n"))
            .collect();
        self.edit_network_file(&format!(
            "sed -i '/^SQLNET\\./d' \"$file\" && printf '\\n%s' '{lines}' >> \"$file\""
        ))
        .await
    }

    // Runs `edit` with `$file` naming the server's sqlnet.ora, which 21c keeps outside its home.
    pub async fn edit_network_file(&self, edit: &str) -> Result<ExecOutput, FixtureError> {
        let script = format!(
            "for home in \"$ORACLE_HOME\" \"$ORACLE_BASE_HOME\"; do \
             file=\"$(readlink -f \"$home/network/admin/sqlnet.ora\")\"; [ -f \"$file\" ] && break; done; \
             [ -f \"$file\" ] && {edit}"
        );
        self.exec(&["bash", "-c", &script]).await
    }

    pub async fn exec(&self, command: &[&str]) -> Result<ExecOutput, FixtureError> {
        ExecOutput::run(&self.container, command).await
    }
}
