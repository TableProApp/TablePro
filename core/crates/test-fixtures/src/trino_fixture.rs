use std::time::Duration;

use testcontainers::core::IntoContainerPort;
use testcontainers::{ContainerAsync, ContainerRequest, GenericImage};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::Instant;

use crate::container_file::with_files;
use crate::container_report::{container_state, log_tail};
use crate::container_start::start_container;
use crate::{ContainerFile, ExecOutput, FixtureCredentials, FixtureError, ServerVersion, TrinoVersion};

const HTTP_PORT: u16 = TrinoFixture::HTTP_PORT;
const USER: &str = "tablepro";
const CATALOG_DIR: &str = "/etc/trino/catalog";
const SERVICE: &str = "trino";
// A cold JVM plus catalog load is slow on a loaded runner.
const READY_TIMEOUT: Duration = Duration::from_secs(120);
const READY_ATTEMPT: Duration = Duration::from_secs(5);
const READY_RETRY: Duration = Duration::from_millis(500);

/// A single-node Trino coordinator with no authentication: the login
/// travels in `X-Trino-User`, backed by no password. Beside the stock
/// read-only `tpch` catalog it runs a writable `memory` one.
pub struct TrinoFixture {
    container: ContainerAsync<GenericImage>,
    host: String,
    http_port: u16,
    version: TrinoVersion,
}

impl TrinoFixture {
    pub const HTTP_PORT: u16 = 8080;
    /// The stock catalog of generated, read-only TPC-H data.
    pub const TPCH_CATALOG: &'static str = "tpch";
    /// The catalog `files` adds, which takes writes.
    pub const MEMORY_CATALOG: &'static str = "memory";

    pub async fn start() -> Result<Self, FixtureError> {
        Self::launch(READY_TIMEOUT).await
    }

    async fn launch(ready_timeout: Duration) -> Result<Self, FixtureError> {
        let version = TrinoVersion::selected()?;
        let files = Self::files();
        let container = start_container(|| {
            let request: ContainerRequest<GenericImage> =
                version.image().generic().with_exposed_port(HTTP_PORT.tcp()).into();
            with_files(request, files.clone())
        })
        .await?;
        let host = container.get_host().await?.to_string();
        let http_port = container.get_host_port_ipv4(HTTP_PORT).await?;
        let fixture = Self {
            container,
            host,
            http_port,
            version,
        };
        fixture.wait_ready(ready_timeout).await?;
        Ok(fixture)
    }

    /// The writable `memory` catalog. Copied in before start, so the
    /// coordinator loads it with the stock catalogs.
    pub fn files() -> Vec<ContainerFile> {
        vec![ContainerFile::readable(
            format!("{CATALOG_DIR}/memory.properties"),
            "connector.name=memory\n",
        )]
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    pub fn http_port(&self) -> u16 {
        self.http_port
    }

    pub fn version(&self) -> TrinoVersion {
        self.version
    }

    /// The login the `X-Trino-User` header carries, with no password.
    pub fn credentials(&self) -> FixtureCredentials {
        FixtureCredentials::new(USER, "")
    }

    pub fn container(&self) -> &ContainerAsync<GenericImage> {
        &self.container
    }

    pub async fn exec(&self, command: &[&str]) -> Result<ExecOutput, FixtureError> {
        ExecOutput::run(&self.container, command).await
    }

    /// Poll `/v1/info` until the coordinator reports it has finished
    /// starting.
    async fn wait_ready(&self, ready_timeout: Duration) -> Result<(), FixtureError> {
        let deadline = Instant::now() + ready_timeout;
        loop {
            let attempt = info(&self.host, self.http_port);
            let last_reply = match tokio::time::timeout(READY_ATTEMPT, attempt).await {
                Ok(Ok(reply)) if started(&reply) => {
                    // A started coordinator is not enough: a catalog query fails
                    // with "No nodes available" until a worker has registered.
                    match tokio::time::timeout(READY_ATTEMPT, query_runs(&self.host, self.http_port)).await {
                        Ok(true) => return Ok(()),
                        Ok(false) => "the coordinator started, but no worker runs a query yet".to_owned(),
                        Err(_) => format!("no query answer within {} seconds", READY_ATTEMPT.as_secs()),
                    }
                }
                Ok(Ok(reply)) => reply_summary(&reply),
                Ok(Err(error)) => error.to_string(),
                Err(_) => format!("no reply within {} seconds", READY_ATTEMPT.as_secs()),
            };
            if !self.container.is_running().await? {
                return Err(not_ready(&self.container, "the container exited".to_owned(), last_reply).await);
            }
            if Instant::now() >= deadline {
                let reason = format!("no answer within {} seconds", ready_timeout.as_secs());
                return Err(not_ready(&self.container, reason, last_reply).await);
            }
            tokio::time::sleep(READY_RETRY).await;
        }
    }
}

async fn not_ready(container: &ContainerAsync<GenericImage>, reason: String, last_reply: String) -> FixtureError {
    FixtureError::ContainerNotReady {
        service: SERVICE,
        reason,
        last_reply,
        state: container_state(container).await,
        logs: log_tail(container).await,
    }
}

async fn info(host: &str, port: u16) -> std::io::Result<String> {
    let request = format!("GET /v1/info HTTP/1.0\r\nHost: {host}\r\nConnection: close\r\n\r\n");
    round_trip(host, port, &request).await
}

/// A query that needs a worker: count over a tpch catalog, which a
/// coordinator cannot answer alone. The table is tiny and always there.
const READY_QUERY: &str = "SELECT count(*) FROM tpch.tiny.nation";
/// A cap on statement polls, so a stuck query never loops forever.
const READY_QUERY_POLLS: usize = 60;

/// Whether `READY_QUERY` runs to the end without an error, over the
/// Trino statement protocol. The coordinator builds each `nextUri` from
/// the `Host` header below, so every follow-up is reached on the same
/// port the fixture mapped.
async fn query_runs(host: &str, port: u16) -> bool {
    let post = format!(
        "POST /v1/statement HTTP/1.0\r\nHost: {host}:{port}\r\nX-Trino-User: {USER}\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{READY_QUERY}",
        READY_QUERY.len()
    );
    let Ok(mut reply) = round_trip(host, port, &post).await else {
        return false;
    };
    for _ in 0..READY_QUERY_POLLS {
        if has_error(&reply) {
            return false;
        }
        let Some(path) = next_uri_path(&reply) else {
            return true;
        };
        let get =
            format!("GET {path} HTTP/1.0\r\nHost: {host}:{port}\r\nX-Trino-User: {USER}\r\nConnection: close\r\n\r\n");
        reply = match round_trip(host, port, &get).await {
            Ok(reply) => reply,
            Err(_) => return false,
        };
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    false
}

async fn round_trip(host: &str, port: u16, request: &str) -> std::io::Result<String> {
    let mut stream = TcpStream::connect((host, port)).await?;
    stream.write_all(request.as_bytes()).await?;
    let mut reply = Vec::new();
    stream.read_to_end(&mut reply).await?;
    Ok(String::from_utf8_lossy(&reply).into_owned())
}

/// The path of a reply's `nextUri`, without scheme or host, so it is
/// fetched on the port the fixture reached rather than the address the
/// coordinator advertises. `None` once the query has no next step.
fn next_uri_path(reply: &str) -> Option<String> {
    let after_key = &reply[reply.find("\"nextUri\"")? + "\"nextUri\"".len()..];
    let after_colon = after_key[after_key.find(':')? + 1..].trim_start();
    if after_colon.starts_with("null") {
        return None;
    }
    let value = &after_colon[after_colon.find('"')? + 1..];
    let url = &value[..value.find('"')?];
    let authority = &url[url.find("://")? + 3..];
    Some(authority[authority.find('/')?..].to_owned())
}

/// Whether a statement reply carries a query error, such as "No nodes
/// available to run query".
fn has_error(reply: &str) -> bool {
    reply.contains("\"error\"")
}

/// `/v1/info` carries `"starting":false` once the coordinator takes
/// queries. Whitespace is dropped so the field matches however the JSON
/// is spaced.
fn started(reply: &str) -> bool {
    let compact: String = reply.split_whitespace().collect();
    compact.contains("\"starting\":false")
}

fn reply_summary(reply: &str) -> String {
    let status = reply.lines().next().unwrap_or_default();
    let body = reply
        .split_once("\r\n\r\n")
        .and_then(|(_, body)| body.lines().find(|line| !line.trim().is_empty()))
        .unwrap_or_default();
    match (status.is_empty(), body.is_empty()) {
        (true, _) => "an empty reply".to_owned(),
        (false, true) => status.to_owned(),
        (false, false) => format!("{status}: {body}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_memory_catalog_is_written_for_writes() {
        let files = TrinoFixture::files();

        let memory = files
            .iter()
            .find(|file| file.target() == "/etc/trino/catalog/memory.properties")
            .expect("the memory catalog file");
        assert_eq!(String::from_utf8_lossy(memory.contents()), "connector.name=memory\n");
    }

    #[test]
    fn a_started_coordinator_is_recognised() {
        assert!(started(
            "HTTP/1.0 200 OK\r\n\r\n{\"coordinator\":true,\"starting\":false}"
        ));
        assert!(started("HTTP/1.0 200 OK\r\n\r\n{\"starting\": false}"));
        assert!(!started("HTTP/1.0 200 OK\r\n\r\n{\"starting\":true}"));
        assert!(!started("HTTP/1.0 503 Service Unavailable\r\n\r\n"));
    }

    #[test]
    fn the_next_uri_path_drops_scheme_and_host() {
        let reply =
            "HTTP/1.1 200 OK\r\n\r\n{\"id\":\"q\",\"nextUri\":\"http://127.0.0.1:8080/v1/statement/queued/q/1\"}";
        assert_eq!(next_uri_path(reply).as_deref(), Some("/v1/statement/queued/q/1"));
        assert_eq!(next_uri_path("{\"stats\":{\"state\":\"FINISHED\"}}"), None);
        assert_eq!(next_uri_path("{\"nextUri\":null}"), None);
    }

    #[test]
    fn an_error_reply_is_seen() {
        assert!(has_error(
            "{\"error\":{\"message\":\"No nodes available to run query\"}}"
        ));
        assert!(!has_error("{\"stats\":{\"state\":\"FINISHED\"},\"data\":[[25]]}"));
    }

    #[test]
    fn a_refused_reply_is_summarised_with_the_server_message() {
        let reply = "HTTP/1.0 503 Service Unavailable\r\n\r\nSERVER STARTING UP\n";

        assert_eq!(
            reply_summary(reply),
            "HTTP/1.0 503 Service Unavailable: SERVER STARTING UP"
        );
        assert_eq!(reply_summary(""), "an empty reply");
    }
}
