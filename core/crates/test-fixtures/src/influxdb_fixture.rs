use std::time::Duration;

use testcontainers::core::IntoContainerPort;
use testcontainers::{ContainerAsync, ContainerRequest, GenericImage, ImageExt};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::Instant;

use crate::container_file::with_files;
use crate::container_report::{container_state, log_tail};
use crate::container_start::start_container;
use crate::{ContainerFile, ExecOutput, FixtureCredentials, FixtureError, InfluxVersion, ServerVersion};

const PORT: u16 = InfluxFixture::PORT;
const USERNAME: &str = "tablepro";
const ORG: &str = "tablepro";
const BUCKET: &str = "tablepro";
const RETENTION_POLICY: &str = "autogen";
const INIT_SCRIPT: &str = "/docker-entrypoint-initdb.d/tablepro-init.sh";
const SERVICE: &str = "influxdb";
const READY_TIMEOUT: Duration = Duration::from_secs(120);
// `DOCKER_INFLUXDB_INIT_MODE=setup` runs a throwaway server on the same port
// while it writes the org, bucket and the seed, then restarts. The server
// must have answered without a break for this long before it counts as the
// real one, so a reply from the setup server just before it stops is not
// mistaken for readiness.
const READY_STABLE: Duration = Duration::from_secs(3);
const READY_ATTEMPT: Duration = Duration::from_secs(5);
const READY_RETRY: Duration = Duration::from_millis(500);

/// An InfluxDB 2.x server set up with one org, one bucket, an admin token
/// and a seeded measurement, reachable through the 1.x-compatible InfluxQL
/// `/query` the driver reads over.
pub struct InfluxFixture {
    container: ContainerAsync<GenericImage>,
    host: String,
    port: u16,
    token: String,
    version: InfluxVersion,
}

impl InfluxFixture {
    pub const PORT: u16 = 8086;
    pub const DATABASE: &'static str = BUCKET;
    pub const CPU_MEASUREMENT: &'static str = "cpu";
    pub const MEM_MEASUREMENT: &'static str = "mem";
    /// A field value past 2^53, seeded to prove a 64-bit integer survives
    /// the JSON round-trip the driver decodes.
    pub const BIG_INT_FIELD: i64 = 9_007_199_254_740_993;

    pub async fn start() -> Result<Self, FixtureError> {
        let token = FixtureCredentials::generate_password();
        let password = FixtureCredentials::generate_password();
        let version = InfluxVersion::selected()?;
        let files = vec![ContainerFile::executable(INIT_SCRIPT, init_script())];
        let container = start_container(|| {
            let request: ContainerRequest<GenericImage> = version
                .image()
                .generic()
                .with_exposed_port(PORT.tcp())
                .with_env_var("DOCKER_INFLUXDB_INIT_MODE", "setup")
                .with_env_var("DOCKER_INFLUXDB_INIT_USERNAME", USERNAME)
                .with_env_var("DOCKER_INFLUXDB_INIT_PASSWORD", &password)
                .with_env_var("DOCKER_INFLUXDB_INIT_ORG", ORG)
                .with_env_var("DOCKER_INFLUXDB_INIT_BUCKET", BUCKET)
                .with_env_var("DOCKER_INFLUXDB_INIT_ADMIN_TOKEN", &token);
            with_files(request, files.clone())
        })
        .await?;
        let host = container.get_host().await?.to_string();
        let port = container.get_host_port_ipv4(PORT).await?;
        let fixture = Self {
            container,
            host,
            port,
            token,
            version,
        };
        fixture.wait_ready().await?;
        Ok(fixture)
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn version(&self) -> InfluxVersion {
        self.version
    }

    /// The admin token, given as the password with no user name: the driver
    /// sends it as `Authorization: Token <token>`.
    pub fn credentials(&self) -> FixtureCredentials {
        FixtureCredentials::new("", &self.token)
    }

    pub fn container(&self) -> &ContainerAsync<GenericImage> {
        &self.container
    }

    pub async fn exec(&self, command: &[&str]) -> Result<ExecOutput, FixtureError> {
        ExecOutput::run(&self.container, command).await
    }

    /// Poll the health endpoint and an authenticated `SHOW DATABASES` until
    /// the seeded database shows for `READY_STABLE` without a break, so the
    /// setup server's reply before it restarts is not taken for the real one.
    async fn wait_ready(&self) -> Result<(), FixtureError> {
        let deadline = Instant::now() + READY_TIMEOUT;
        let mut since: Option<Instant> = None;
        loop {
            let last_reply = match self.probe().await {
                Ok(()) => {
                    let first = *since.get_or_insert_with(Instant::now);
                    if first.elapsed() >= READY_STABLE {
                        return Ok(());
                    }
                    "the database is listed".to_owned()
                }
                Err(reply) => {
                    since = None;
                    reply
                }
            };
            if !self.container.is_running().await? {
                return Err(self.not_ready("the container exited".to_owned(), last_reply).await);
            }
            if Instant::now() >= deadline {
                let reason = format!("no answer within {} seconds", READY_TIMEOUT.as_secs());
                return Err(self.not_ready(reason, last_reply).await);
            }
            tokio::time::sleep(READY_RETRY).await;
        }
    }

    /// One readiness check: `/health` reads `pass`, then `SHOW DATABASES`
    /// over the token lists the seeded database. The error carries the reply
    /// that failed, for the report.
    async fn probe(&self) -> Result<(), String> {
        let health = self
            .exchange(&health_request(&self.host))
            .await
            .map_err(|error| error.to_string())?;
        if status_code(&health) != Some(200) || !body_of(&health).contains("\"pass\"") {
            return Err(reply_summary(&health));
        }
        let query = query_request(&self.host, &self.token, "SHOW DATABASES");
        let answer = self.exchange(&query).await.map_err(|error| error.to_string())?;
        let listed = status_code(&answer) == Some(200) && body_of(&answer).contains(&format!("\"{}\"", Self::DATABASE));
        match listed {
            true => Ok(()),
            false => Err(reply_summary(&answer)),
        }
    }

    async fn exchange(&self, request: &str) -> std::io::Result<String> {
        match tokio::time::timeout(READY_ATTEMPT, exchange(&self.host, self.port, request)).await {
            Ok(result) => result,
            Err(_) => Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                format!("no reply within {} seconds", READY_ATTEMPT.as_secs()),
            )),
        }
    }

    async fn not_ready(&self, reason: String, last_reply: String) -> FixtureError {
        FixtureError::ContainerNotReady {
            service: SERVICE,
            reason,
            last_reply,
            state: container_state(&self.container).await,
            logs: log_tail(&self.container).await,
        }
    }
}

/// The seed the init script writes: two measurements, and a 64-bit integer
/// field past 2^53 so the driver's JSON decode is proven against a server.
fn seed_line_protocol() -> String {
    let big = InfluxFixture::BIG_INT_FIELD;
    format!(
        "cpu,host=hostA usage=0.64,count={big}i 1700000000000000000\n\
         cpu,host=hostB usage=0.80,count=42i 1700000000000000001\n\
         mem,host=hostA used=536870912i 1700000000000000000\n"
    )
}

/// The script the image runs after setup. It maps the bucket to an InfluxQL
/// database so `SHOW DATABASES` and `SELECT` reach it, then writes the seed.
/// The image exports `DOCKER_INFLUXDB_INIT_BUCKET_ID`; the `:-` branch looks
/// it up if a release ever drops it.
fn init_script() -> String {
    let database = InfluxFixture::DATABASE;
    let seed = seed_line_protocol();
    format!(
        "#!/bin/bash\n\
         set -euo pipefail\n\
         \n\
         bucket_id=\"${{DOCKER_INFLUXDB_INIT_BUCKET_ID:-$(influx bucket list \
         --name \"${{DOCKER_INFLUXDB_INIT_BUCKET}}\" --org \"${{DOCKER_INFLUXDB_INIT_ORG}}\" \
         --token \"${{DOCKER_INFLUXDB_INIT_ADMIN_TOKEN}}\" --hide-headers | awk '{{print $1}}')}}\"\n\
         \n\
         influx v1 dbrp create --db '{database}' --rp '{RETENTION_POLICY}' --bucket-id \"$bucket_id\" \
         --default --org \"${{DOCKER_INFLUXDB_INIT_ORG}}\" --token \"${{DOCKER_INFLUXDB_INIT_ADMIN_TOKEN}}\"\n\
         \n\
         influx write --bucket \"${{DOCKER_INFLUXDB_INIT_BUCKET}}\" --org \"${{DOCKER_INFLUXDB_INIT_ORG}}\" \
         --token \"${{DOCKER_INFLUXDB_INIT_ADMIN_TOKEN}}\" --precision ns <<'LINEPROTOCOL'\n\
         {seed}LINEPROTOCOL\n"
    )
}

fn health_request(host: &str) -> String {
    format!("GET /health HTTP/1.0\r\nHost: {host}\r\n\r\n")
}

fn query_request(host: &str, token: &str, influxql: &str) -> String {
    let body = format!("q={}&epoch=ns", form_encode(influxql));
    format!(
        "POST /query HTTP/1.0\r\n\
         Host: {host}\r\n\
         Authorization: Token {token}\r\n\
         Content-Type: application/x-www-form-urlencoded\r\n\
         Content-Length: {}\r\n\
         \r\n\
         {body}",
        body.len()
    )
}

async fn exchange(host: &str, port: u16, request: &str) -> std::io::Result<String> {
    let mut stream = TcpStream::connect((host, port)).await?;
    stream.write_all(request.as_bytes()).await?;
    let mut reply = Vec::new();
    stream.read_to_end(&mut reply).await?;
    Ok(String::from_utf8_lossy(&reply).into_owned())
}

fn status_code(reply: &str) -> Option<u16> {
    let status_line = reply.lines().next()?;
    let mut parts = status_line.split_whitespace();
    parts.next().filter(|version| version.starts_with("HTTP/"))?;
    parts.next()?.parse().ok()
}

fn body_of(reply: &str) -> &str {
    reply.split_once("\r\n\r\n").map(|(_, body)| body).unwrap_or("")
}

fn reply_summary(reply: &str) -> String {
    let status = reply.lines().next().unwrap_or_default();
    let body = body_of(reply)
        .lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or_default();
    match (status.is_empty(), body.is_empty()) {
        (true, _) => "an empty reply".to_owned(),
        (false, true) => status.to_owned(),
        (false, false) => format!("{status}: {body}"),
    }
}

/// Percent-encode one `application/x-www-form-urlencoded` value, keeping the
/// unreserved set, so InfluxQL with a space rides in `q`.
fn form_encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(byte as char),
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_init_script_maps_the_bucket_and_writes_the_seed() {
        let script = init_script();

        assert!(script.starts_with("#!/bin/bash\nset -euo pipefail\n"), "{script}");
        assert!(
            script.contains("influx v1 dbrp create --db 'tablepro' --rp 'autogen'"),
            "{script}"
        );
        assert!(script.contains("--default"), "{script}");
        assert!(
            script.contains("influx write --bucket \"${DOCKER_INFLUXDB_INIT_BUCKET}\""),
            "{script}"
        );
        // The seed carries the 64-bit integer as an InfluxDB integer field.
        assert!(script.contains("count=9007199254740993i"), "{script}");
        assert!(script.contains("<<'LINEPROTOCOL'\n"), "{script}");
        assert!(script.ends_with("LINEPROTOCOL\n"), "{script}");
    }

    #[test]
    fn the_query_request_carries_the_token_and_the_encoded_statement() {
        let request = query_request("localhost", "tok3n", "SHOW DATABASES");

        assert!(request.starts_with("POST /query HTTP/1.0\r\nHost: localhost\r\n"));
        assert!(request.contains("\r\nAuthorization: Token tok3n\r\n"));
        assert!(request.ends_with("\r\nContent-Length: 27\r\n\r\nq=SHOW%20DATABASES&epoch=ns"));
    }

    #[test]
    fn a_status_line_yields_its_code_and_the_body_follows_the_blank_line() {
        let reply = "HTTP/1.0 200 OK\r\nContent-Type: application/json\r\n\r\n{\"results\":[]}";
        assert_eq!(status_code(reply), Some(200));
        assert_eq!(body_of(reply), "{\"results\":[]}");
        assert_eq!(status_code("not http"), None);
        assert_eq!(reply_summary(""), "an empty reply");
    }
}
