use std::time::Duration;

use testcontainers::core::IntoContainerPort;
use testcontainers::{ContainerAsync, ContainerRequest, GenericImage, ImageExt};
use tokio::time::Instant;

use crate::container_report::{container_state, log_tail};
use crate::container_start::start_container;
use crate::{ExecOutput, FixtureError, KafkaVersion, ServerVersion};

const PORT: u16 = KafkaFixture::PORT;
/// The inter-broker listener, which in-container tooling also bootstraps
/// to, so its advertised address stays reachable inside the container.
const BROKER_PORT: u16 = 9094;
const KAFKA_BIN: &str = "/opt/kafka/bin";
/// Where the start command reads the advertised listeners, written after
/// the mapped port is known.
const ADVERTISED_FILE: &str = "/tmp/tp_advertised";
const SERVICE: &str = "kafka";
const READY_TIMEOUT: Duration = Duration::from_secs(120);
const READY_RETRY: Duration = Duration::from_millis(250);
const READY_MARKER: &[u8] = b"Kafka Server started";

/// A single-node KRaft broker, no ZooKeeper, no TLS, no auth, taking plain
/// connections on `PORT`.
///
/// rskafka follows cluster metadata to each broker's advertised listener
/// and dials it, so a client past the bootstrap only works when the
/// advertised address is reachable from the host. testcontainers maps
/// `PORT` to a port it picks at start, which the broker cannot know when
/// it boots, so the container waits for the advertised listeners to be
/// written (`ADVERTISED_FILE`) and this sets them to `host:mapped_port`
/// once the mapping is known.
pub struct KafkaFixture {
    container: ContainerAsync<GenericImage>,
    host: String,
    port: u16,
    version: KafkaVersion,
}

impl KafkaFixture {
    pub const PORT: u16 = 9092;

    pub async fn start() -> Result<Self, FixtureError> {
        let version = KafkaVersion::selected()?;
        let container = start_container(|| {
            let mut request: ContainerRequest<GenericImage> = version
                .image()
                .generic()
                .with_exposed_port(PORT.tcp())
                .with_entrypoint("sh")
                .with_cmd(["-c".to_owned(), START_COMMAND.to_owned()]);
            for (name, value) in broker_env() {
                request = request.with_env_var(name, value);
            }
            request
        })
        .await?;
        let host = container.get_host().await?.to_string();
        let port = container.get_host_port_ipv4(PORT).await?;
        let fixture = Self {
            container,
            host,
            port,
            version,
        };
        fixture.announce().await?;
        fixture.wait_ready().await?;
        Ok(fixture)
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn version(&self) -> KafkaVersion {
        self.version
    }

    pub fn container(&self) -> &ContainerAsync<GenericImage> {
        &self.container
    }

    pub async fn exec(&self, command: &[&str]) -> Result<ExecOutput, FixtureError> {
        ExecOutput::run(&self.container, command).await
    }

    /// Create a topic with `partitions` partitions, through the broker's
    /// own tooling on the inter-broker listener.
    pub async fn create_topic(&self, name: &str, partitions: u32) -> Result<ExecOutput, FixtureError> {
        let topics = format!("{KAFKA_BIN}/kafka-topics.sh");
        let bootstrap = broker_bootstrap();
        let partitions = partitions.to_string();
        self.exec(&[
            &topics,
            "--bootstrap-server",
            &bootstrap,
            "--create",
            "--topic",
            name,
            "--partitions",
            &partitions,
            "--replication-factor",
            "1",
        ])
        .await
    }

    /// Produce `messages` as `key:value` pairs to `topic`, keyed, so a read
    /// has a key and a value to bring back.
    pub async fn produce(&self, topic: &str, messages: &[(&str, &str)]) -> Result<ExecOutput, FixtureError> {
        let lines: String = messages
            .iter()
            .map(|(key, value)| format!(" '{key}:{value}'"))
            .collect();
        let bootstrap = broker_bootstrap();
        let script = format!(
            "printf '%s\\n'{lines} | {KAFKA_BIN}/kafka-console-producer.sh --bootstrap-server {bootstrap} \
             --topic {topic} --property parse.key=true --property key.separator=:"
        );
        self.exec(&["sh", "-c", &script]).await
    }

    /// Hand the broker its advertised listeners now the mapped port is
    /// known, which releases the waiting start command.
    async fn announce(&self) -> Result<(), FixtureError> {
        let advertised = advertised_listeners(&self.host, self.port);
        let script = format!("printf '%s' '{advertised}' > {ADVERTISED_FILE}");
        let output = self.exec(&["sh", "-c", &script]).await?;
        if !output.succeeded() {
            return Err(self
                .not_ready(&format!(
                    "the advertised listeners could not be written: {}",
                    output.stderr_text()
                ))
                .await);
        }
        Ok(())
    }

    /// The broker is up once it logs that it started; the metadata read a
    /// test's first call makes confirms it serves.
    async fn wait_ready(&self) -> Result<(), FixtureError> {
        let deadline = Instant::now() + READY_TIMEOUT;
        loop {
            if self.started().await {
                return Ok(());
            }
            if !self.container.is_running().await? {
                return Err(self.not_ready("the container exited").await);
            }
            if Instant::now() >= deadline {
                return Err(self.not_ready("the broker did not start").await);
            }
            tokio::time::sleep(READY_RETRY).await;
        }
    }

    async fn started(&self) -> bool {
        let stdout = self.container.stdout_to_vec().await.unwrap_or_default();
        let stderr = self.container.stderr_to_vec().await.unwrap_or_default();
        is_ready(&stdout) || is_ready(&stderr)
    }

    async fn not_ready(&self, reason: &str) -> FixtureError {
        FixtureError::ContainerNotReady {
            service: SERVICE,
            reason: reason.to_owned(),
            last_reply: String::new(),
            state: container_state(&self.container).await,
            logs: log_tail(&self.container).await,
        }
    }
}

/// The external listener advertised to the host, and the inter-broker one
/// advertised inside the container.
fn advertised_listeners(host: &str, port: u16) -> String {
    format!("PLAINTEXT://{host}:{port},BROKER://localhost:{BROKER_PORT}")
}

fn broker_bootstrap() -> String {
    format!("localhost:{BROKER_PORT}")
}

/// The KRaft configuration a single node needs, every value but the
/// advertised listeners, which the mapped port decides. The inter-broker
/// and controller traffic stay on container-local listeners.
fn broker_env() -> [(&'static str, &'static str); 13] {
    [
        // The launcher formats KRaft storage with this when it first boots.
        ("CLUSTER_ID", "5L6g3nShT-eMCtK--X86sw"),
        ("KAFKA_NODE_ID", "1"),
        ("KAFKA_PROCESS_ROLES", "broker,controller"),
        (
            "KAFKA_LISTENERS",
            "PLAINTEXT://0.0.0.0:9092,CONTROLLER://0.0.0.0:9093,BROKER://0.0.0.0:9094",
        ),
        (
            "KAFKA_LISTENER_SECURITY_PROTOCOL_MAP",
            "PLAINTEXT:PLAINTEXT,CONTROLLER:PLAINTEXT,BROKER:PLAINTEXT",
        ),
        ("KAFKA_INTER_BROKER_LISTENER_NAME", "BROKER"),
        ("KAFKA_CONTROLLER_LISTENER_NAMES", "CONTROLLER"),
        ("KAFKA_CONTROLLER_QUORUM_VOTERS", "1@localhost:9093"),
        ("KAFKA_OFFSETS_TOPIC_REPLICATION_FACTOR", "1"),
        ("KAFKA_TRANSACTION_STATE_LOG_REPLICATION_FACTOR", "1"),
        ("KAFKA_TRANSACTION_STATE_LOG_MIN_ISR", "1"),
        ("KAFKA_GROUP_INITIAL_REBALANCE_DELAY_MS", "0"),
        ("KAFKA_AUTO_CREATE_TOPICS_ENABLE", "false"),
    ]
}

/// The container's command. It waits for the advertised listeners the host
/// writes once the mapped port is known, then runs the image's launcher
/// with them in the environment.
const START_COMMAND: &str = "while [ ! -f /tmp/tp_advertised ]; do sleep 0.1; done\n\
     export KAFKA_ADVERTISED_LISTENERS=\"$(cat /tmp/tp_advertised)\"\n\
     exec /etc/kafka/docker/run\n";

fn is_ready(output: &[u8]) -> bool {
    output.windows(READY_MARKER.len()).any(|window| window == READY_MARKER)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_external_listener_is_advertised_to_the_host_and_the_broker_one_inside() {
        let advertised = advertised_listeners("127.0.0.1", 54321);

        assert_eq!(advertised, "PLAINTEXT://127.0.0.1:54321,BROKER://localhost:9094");
    }

    #[test]
    fn the_config_is_a_single_kraft_node() {
        let env = broker_env();
        let get = |key: &str| env.iter().find(|(name, _)| *name == key).map(|(_, value)| *value);

        assert_eq!(get("KAFKA_PROCESS_ROLES"), Some("broker,controller"));
        assert_eq!(get("KAFKA_NODE_ID"), Some("1"));
        assert_eq!(get("KAFKA_CONTROLLER_QUORUM_VOTERS"), Some("1@localhost:9093"));
        assert_eq!(get("KAFKA_INTER_BROKER_LISTENER_NAME"), Some("BROKER"));
        assert_eq!(get("KAFKA_CONTROLLER_LISTENER_NAMES"), Some("CONTROLLER"));
        assert_eq!(get("KAFKA_ADVERTISED_LISTENERS"), None, "the mapped port sets it");
    }

    #[test]
    fn the_start_command_waits_for_the_advertised_listeners_then_runs_the_launcher() {
        let wait = START_COMMAND.find(ADVERTISED_FILE).unwrap();
        let export = START_COMMAND.find("export KAFKA_ADVERTISED_LISTENERS").unwrap();
        let run = START_COMMAND.find("exec /etc/kafka/docker/run").unwrap();

        assert!(wait < export && export < run, "{START_COMMAND}");
    }

    #[test]
    fn the_ready_marker_is_found_in_the_log() {
        assert!(is_ready(
            b"INFO [KafkaRaftServer nodeId=1] Kafka Server started (kafka.server.KafkaRaftServer)"
        ));
        assert!(!is_ready(b"[KafkaServer id=1] starting"));
    }
}
