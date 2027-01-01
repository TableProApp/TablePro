// The driver fields a Mac decides a connection's server, TLS and login by, where the core's drivers read the host, the
// TLS mode, the user name and the network options (core ADR 0168).

use tablepro_core::{ConfigError, NetworkEndpoint, NetworkOptions, TlsMode};

use super::recorded_server::{NamedServer, RecordedServer};
use super::{EngineNames, SavedConnection};
use crate::error::StorageError;

const MONGO_SEED_LIST: &str = "mongoUseSrv";
const MONGO_HOSTS: &str = "mongoHosts";
const MONGO_AUTH_DATABASE: &str = "mongoAuthSource";
const MONGO_REPLICA_SET: &str = "mongoReplicaSet";
const MONGO_MECHANISM: &str = "mongoAuthMechanism";
const KAFKA_PROTOCOL: &str = "kafkaSecurityProtocol";
const KAFKA_MECHANISM: &str = "kafkaSaslMechanism";
const KAFKA_SERVERS: &str = "kafkaBootstrapServers";
const ETCD_TLS_MODE: &str = "etcdTlsMode";
const ES_HOSTS: &str = "esHosts";
const ES_AUTH_METHOD: &str = "esAuthMethod";
const AWS_AUTH: &str = "awsAuth";
const REDIS_MODE: &str = "redisMode";
const REDIS_CLUSTER: &str = "redisClusterHosts";
const TRINO_AUTH_METHOD: &str = "trinoAuthMethod";

const ATLAS: &str = ".mongodb.net";

const KAFKA_PORT: u16 = 9092;
const ES_PORT: u16 = 9200;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MacEngine {
    MongoDb,
    Kafka,
    Etcd,
    Elasticsearch,
    RedisCluster,
    // An engine the Mac signs in to with an IAM token.
    Iam,
}

impl MacEngine {
    // None for an engine whose record says it all, and for one under the Mac's own name.
    pub(super) fn of(saved: &SavedConnection, names: EngineNames) -> Option<Self> {
        match saved.driver_id.as_str() {
            "mongodb" => Some(Self::MongoDb),
            "kafka" => Some(Self::Kafka),
            // The Mac names this one as the core does.
            "etcd" if names == EngineNames::Core => Some(Self::Etcd),
            "elasticsearch" => Some(Self::Elasticsearch),
            "redis" if saved.redis_mode() == RedisMode::Cluster => Some(Self::RedisCluster),
            _ if saved.names_iam_sign_in() => Some(Self::Iam),
            _ => None,
        }
    }

    // Whether the Mac reads TLS from a field this record does not have.
    pub(super) fn lacks_tls_field(self, saved: &SavedConnection) -> bool {
        match self {
            Self::Kafka => saved.field(KAFKA_PROTOCOL).is_none(),
            Self::Etcd => saved.field(ETCD_TLS_MODE).is_none(),
            Self::MongoDb | Self::Elasticsearch | Self::RedisCluster | Self::Iam => false,
        }
    }

    pub(super) fn open(self, saved: &mut SavedConnection, tunnelled: bool) {
        match self {
            Self::MongoDb => saved.open_mongodb(tunnelled),
            Self::Kafka => saved.open_kafka(tunnelled),
            Self::Etcd => {
                if let Some(mode) = saved.field(ETCD_TLS_MODE).map(etcd_mode) {
                    saved.tls.mode = mode;
                }
            }
            Self::Elasticsearch => saved.open_elasticsearch(tunnelled),
            Self::RedisCluster => {
                // Without a tunnel the sign-in is refused, and the record's host is none of the cluster's.
                if tunnelled {
                    let servers = listed(saved.field(REDIS_CLUSTER), saved.port);
                    saved.take_first(&servers, tunnelled);
                }
                saved.raise_tls_for_iam();
            }
            Self::Iam => saved.raise_tls_for_iam(),
        }
    }

    // `held` is what was open before the edit, None for a new connection. A tunnel turned on or off in the edit has
    // opened it again (`follow_tunnel`), so its lists are read by the tunnel the connection has now.
    pub(super) fn write(self, saved: &mut SavedConnection, held: Option<&RecordedServer>) {
        let before = held.map(|held| &held.opened);
        match self {
            Self::MongoDb => saved.write_mongodb(before),
            Self::Kafka => saved.write_kafka(before),
            Self::Etcd => {
                let reads = saved.field(ETCD_TLS_MODE).map_or(TlsMode::Disable, etcd_mode);
                if reads != saved.tls.mode {
                    saved.set_field(ETCD_TLS_MODE, etcd_mode_name(saved.tls.mode));
                }
            }
            Self::Elasticsearch => saved.write_elasticsearch(before),
            Self::RedisCluster if saved.is_tunnelled() => saved.move_listed(REDIS_CLUSTER, None, before),
            Self::RedisCluster | Self::Iam => {}
        }
    }
}

impl SavedConnection {
    /// The login or kind of server the record asks for where no driver here has it, which would otherwise sign in another
    /// way or reach another server.
    pub fn refused_sign_in(&self) -> Option<ConfigError> {
        match self.driver_id.as_str() {
            "kafka" if self.kafka_protocol().is_some_and(|protocol| protocol.sasl) => self
                .field(KAFKA_MECHANISM)
                .is_some_and(|mechanism| mechanism.starts_with("SCRAM-"))
                .then_some(ConfigError::KafkaScramUnsupported),
            // The password beside this one is an AWS secret key.
            "mongodb" if self.names_mongo_mechanism("MONGODB-AWS") => Some(ConfigError::MongoSignInUnsupported),
            // The servers are in the mode's own list, and the record's host can be none of them. Through a tunnel the Mac
            // opens one node of a cluster as a server of its own.
            "redis" => match self.redis_mode() {
                RedisMode::Sentinel => true,
                RedisMode::Cluster => !self.is_tunnelled(),
                RedisMode::OneServer => false,
            }
            .then_some(ConfigError::RedisModeUnsupported),
            _ => None,
        }
    }

    /// A node of a cluster serves database 0 only, whatever number the record kept from before.
    pub fn opens_a_cluster_node(&self) -> bool {
        self.driver_id == "redis" && self.redis_mode() == RedisMode::Cluster && self.is_tunnelled()
    }

    /// As `refused_sign_in`, for a record a person can still sign in to here with a password of their own.
    pub fn refused_without_password(&self) -> Option<ConfigError> {
        if self.names_iam_sign_in() {
            return Some(ConfigError::IamSignInUnsupported);
        }
        match self.driver_id.as_str() {
            "mongodb" if self.names_mongo_mechanism("MONGODB-X509") => Some(ConfigError::MongoSignInUnsupported),
            "trino" if self.field(TRINO_AUTH_METHOD) == Some("jwt") => Some(ConfigError::TrinoJwtUnsupported),
            _ => None,
        }
    }

    /// A form's TLS mode that the next read would raise again without a word.
    pub fn refuse_iam_without_tls(&self) -> Result<(), StorageError> {
        match self.may_send_an_iam_login_in_the_clear() {
            true => Err(StorageError::IamNeedsTls { id: self.id }),
            false => Ok(()),
        }
    }

    /// Whether the record says its server takes no login, so no password is read or asked for.
    pub fn signs_in_with_nothing(&self) -> bool {
        match self.driver_id.as_str() {
            "kafka" => self.username.trim().is_empty() && self.kafka_protocol().is_some_and(|protocol| !protocol.sasl),
            "elasticsearch" => self.username.trim().is_empty() && self.field(ES_AUTH_METHOD) == Some("none"),
            _ => false,
        }
    }

    // The Mac offers these only on the engines named here; the field on another one means nothing.
    fn names_iam_sign_in(&self) -> bool {
        let Some(method) = self.field(AWS_AUTH) else {
            return false;
        };
        let is_aws = matches!(method, "accessKey" | "profile" | "sso");
        let is_google = matches!(method, "gcpApplicationDefault" | "gcpServiceAccount");
        match self.driver_id.as_str() {
            "postgres" | "mysql" => is_aws || is_google,
            "redis" | "cassandra" => is_aws,
            _ => false,
        }
    }

    // The Cloud SQL proxy's own hop is encrypted and takes no TLS.
    fn may_send_an_iam_login_in_the_clear(&self) -> bool {
        self.names_iam_sign_in()
            && self.device.cloud_sql_proxy.is_none()
            && matches!(self.tls.mode, TlsMode::Disable | TlsMode::Prefer)
    }

    fn raise_tls_for_iam(&mut self) {
        if self.may_send_an_iam_login_in_the_clear() {
            self.tls.mode = TlsMode::Require;
        }
    }

    fn redis_mode(&self) -> RedisMode {
        match self.field(REDIS_MODE).map(|mode| mode.trim().to_ascii_lowercase()) {
            Some(mode) if mode == "sentinel" => RedisMode::Sentinel,
            Some(mode) if mode == "cluster" => RedisMode::Cluster,
            _ => RedisMode::OneServer,
        }
    }

    fn names_mongo_mechanism(&self, name: &str) -> bool {
        self.field(MONGO_MECHANISM)
            .is_some_and(|mechanism| mechanism.eq_ignore_ascii_case(name))
    }

    fn open_mongodb(&mut self, tunnelled: bool) {
        let servers = listed(self.field(MONGO_HOSTS), self.port);
        if self.host.trim().is_empty()
            && let Some(first) = servers.first()
        {
            first.host().clone_into(&mut self.host);
            self.port = first.port();
        }
        // The Mac keeps its list and the host in step, so a list without the host is one an app here left behind when
        // it changed the host.
        let lists_the_host = servers.iter().any(|server| self.is_at(server));
        let asked = self.field(MONGO_SEED_LIST) == Some("true");
        let found = servers.len() <= 1 && !tunnelled && self.options.is_default() && is_atlas_seed_list(&self.host);
        // No server of Atlas takes a plain connection, the ones that are not looked up included.
        let atlas = self.host.trim().ends_with(ATLAS);
        if (asked || atlas) && self.tls.mode == TlsMode::Disable {
            self.tls.mode = TlsMode::Require;
        }
        if asked || found {
            self.options.dns_seed_list = true;
            self.options.more_hosts.clear();
        } else if lists_the_host && servers.len() > 1 && !tunnelled && !self.options.dns_seed_list {
            self.options.more_hosts = servers[1..].iter().map(ToString::to_string).collect();
            servers[0].host().clone_into(&mut self.host);
            self.port = servers[0].port();
        }
        if let Some(database) = self.field(MONGO_AUTH_DATABASE).map(str::to_owned) {
            self.options.auth_database = Some(database);
        }
        if let Some(name) = self.field(MONGO_REPLICA_SET).filter(|_| !tunnelled).map(str::to_owned) {
            self.options.replica_set = Some(name);
        }
    }

    fn write_mongodb(&mut self, before: Option<&NamedServer>) {
        let blank = NetworkOptions::default();
        let was = before.map_or(&blank, |before| &before.options).clone();
        // The Mac looked the servers up for the name alone, so another host is not looked up unless it is one too.
        let by_name = before.is_some_and(|before| before.host != self.host && is_atlas_seed_list(&before.host))
            && self.field(MONGO_SEED_LIST) != Some("true");
        if by_name && self.options == was {
            self.options.dns_seed_list = is_atlas_seed_list(&self.host);
        }
        let now = self.options.clone();
        let asked = self.field(MONGO_SEED_LIST) == Some("true");
        // The Mac never looks a seed list up in the clear, so one without TLS stays out of its field.
        match now.dns_seed_list && self.tls.mode != TlsMode::Disable {
            true if !asked && !self.host.trim().ends_with(ATLAS) => self.set_field(MONGO_SEED_LIST, "true"),
            false if asked => self.set_field(MONGO_SEED_LIST, "false"),
            _ => {}
        }
        if now.more_hosts != was.more_hosts && !now.dns_seed_list {
            let servers: Vec<String> = [self.address()]
                .into_iter()
                .chain(now.more_hosts.iter().cloned())
                .collect();
            self.set_field(MONGO_HOSTS, &servers.join(","));
        } else {
            self.move_listed(MONGO_HOSTS, None, before);
        }
        if now.auth_database() != was.auth_database() {
            self.set_or_remove(MONGO_AUTH_DATABASE, now.auth_database());
        }
        if now.replica_set() != was.replica_set() {
            self.set_or_remove(MONGO_REPLICA_SET, now.replica_set());
        }
    }

    // A record without the field was not made by a Mac, whose form always writes it, so its own TLS mode stands.
    fn open_kafka(&mut self, tunnelled: bool) {
        if let Some(protocol) = self.kafka_protocol() {
            self.tls.mode = match (protocol.tls, self.tls.mode) {
                (false, _) => TlsMode::Disable,
                (true, TlsMode::Disable) => TlsMode::VerifyFull,
                (true, TlsMode::Prefer) => TlsMode::Require,
                (true, mode) => mode,
            };
            if !protocol.sasl {
                self.username.clear();
            }
        }
        let servers = listed(self.field(KAFKA_SERVERS), self.bare_entry_port(KAFKA_PORT, tunnelled));
        self.take_first(&servers, tunnelled);
    }

    fn write_kafka(&mut self, before: Option<&NamedServer>) {
        let wanted = KafkaProtocol {
            tls: self.tls.mode != TlsMode::Disable,
            sasl: !self.username.trim().is_empty(),
        };
        let was = self.kafka_protocol().unwrap_or_default();
        // A SASL listener with no user name yet stays one.
        let wanted = KafkaProtocol {
            sasl: wanted.sasl || (was.sasl && before.is_some_and(|before| before.username == self.username)),
            ..wanted
        };
        if was != wanted {
            self.set_field(KAFKA_PROTOCOL, wanted.name());
        }
        // The driver here signs in with PLAIN, and a mechanism the listener never used says nothing.
        if wanted.sasl && !was.sasl && self.field(KAFKA_MECHANISM).is_some_and(|name| name != "PLAIN") {
            self.set_field(KAFKA_MECHANISM, "PLAIN");
        }
        self.move_listed(KAFKA_SERVERS, Some(KAFKA_PORT), before);
    }

    fn kafka_protocol(&self) -> Option<KafkaProtocol> {
        self.field(KAFKA_PROTOCOL).map(|name| KafkaProtocol {
            tls: matches!(name, "SSL" | "SASL_SSL"),
            sasl: matches!(name, "SASL_PLAINTEXT" | "SASL_SSL"),
        })
    }

    fn open_elasticsearch(&mut self, tunnelled: bool) {
        if self.tls.mode == TlsMode::Prefer {
            self.tls.mode = TlsMode::Require;
        }
        let nodes = es_nodes(self.field(ES_HOSTS), self.bare_entry_port(ES_PORT, tunnelled));
        let servers: Vec<NetworkEndpoint> = nodes.iter().map(|(server, _)| server.clone()).collect();
        self.take_first(&servers, tunnelled);
        let asks_for_tls = nodes.iter().any(|(server, https)| *https && self.is_at(server));
        if asks_for_tls && self.tls.mode == TlsMode::Disable {
            self.tls.mode = TlsMode::VerifyFull;
        }
        // The driver sends a password without a user name as an API key, and nothing at all without either.
        if matches!(self.field(ES_AUTH_METHOD), Some("apiKey" | "none")) {
            self.username.clear();
        }
    }

    fn write_elasticsearch(&mut self, before: Option<&NamedServer>) {
        let moved = before.is_none_or(|before| (&before.host, before.port) != (&self.host, self.port));
        let bare = before
            .filter(|_| self.is_tunnelled())
            .map_or(ES_PORT, |before| before.port);
        let https = es_nodes(self.field(ES_HOSTS), bare)
            .iter()
            .any(|(server, https)| *https && before.is_some_and(|before| before.is_at(server)));
        // An https:// entry is TLS whatever the mode says.
        if moved || (https && self.tls.mode == TlsMode::Disable) {
            let (host, port) = before.map_or((self.host.clone(), self.port), |before| {
                (before.host.clone(), before.port)
            });
            let mut replaced = false;
            let entries: Vec<String> = self
                .field(ES_HOSTS)
                .unwrap_or_default()
                .split(',')
                .map(str::trim)
                .filter(|entry| !entry.is_empty())
                .map(|entry| match es_node(entry, bare) {
                    Some((server, _))
                        if !replaced && server.port() == port && server.host().eq_ignore_ascii_case(&host) =>
                    {
                        replaced = true;
                        self.address()
                    }
                    _ => entry.to_owned(),
                })
                .collect();
            if replaced {
                self.set_field(ES_HOSTS, &entries.join(","));
            } else if !entries.is_empty() {
                self.set_field(ES_HOSTS, &self.address());
            }
        }
        if !self.username.trim().is_empty() && matches!(self.field(ES_AUTH_METHOD), Some("apiKey" | "none")) {
            self.set_field(ES_AUTH_METHOD, "basic");
        }
    }

    // The Mac dials the list, which a record written before the list was part of the form does not repeat in its host. Its
    // tunnel forwards to the list's first server.
    fn take_first(&mut self, servers: &[NetworkEndpoint], tunnelled: bool) {
        if !tunnelled && servers.iter().any(|server| self.is_at(server)) {
            return;
        }
        if let Some(first) = servers.first() {
            first.host().clone_into(&mut self.host);
            self.port = first.port();
        }
    }

    // An entry without a port: the driver's own, and the record's where the Mac's tunnel reads the list.
    fn bare_entry_port(&self, driver_port: u16, tunnelled: bool) -> u16 {
        match tunnelled {
            true => self.port,
            false => driver_port,
        }
    }

    // The list names the host again, so a host that moved takes its entry with it. Any entry besides it stays.
    fn move_listed(&mut self, key: &str, driver_port: Option<u16>, before: Option<&NamedServer>) {
        let Some(before) = before.filter(|before| (&before.host, before.port) != (&self.host, self.port)) else {
            return;
        };
        let Some(list) = self.field(key) else {
            return;
        };
        let default_port = driver_port.filter(|_| !self.is_tunnelled()).unwrap_or(before.port);
        let now = self.address();
        let mut entries: Vec<&str> = list
            .split(',')
            .map(str::trim)
            .filter(|entry| !entry.is_empty())
            .collect();
        let held = entries
            .iter_mut()
            .find(|entry| NetworkEndpoint::parse(entry, default_port).is_ok_and(|server| before.is_at(&server)));
        match held {
            Some(entry) => *entry = &now,
            None => entries = vec![&now],
        }
        let text = entries.join(",");
        self.set_field(key, &text);
    }

    fn is_at(&self, server: &NetworkEndpoint) -> bool {
        is_at(&self.host, self.port, server)
    }

    fn address(&self) -> String {
        NetworkEndpoint::new(&self.host, self.port).map_or_else(|_| self.host.clone(), |server| server.to_string())
    }

    // Blank as none, as the Mac reads each of these.
    fn field(&self, key: &str) -> Option<&str> {
        self.details
            .additional_fields
            .get(key)
            .map(String::as_str)
            .filter(|value| !value.trim().is_empty())
    }

    fn set_field(&mut self, key: &str, value: &str) {
        self.details.additional_fields.insert(key.to_owned(), value.to_owned());
    }

    fn set_or_remove(&mut self, key: &str, value: Option<&str>) {
        match value {
            Some(value) => self.set_field(key, value),
            None => {
                self.details.additional_fields.remove(key);
            }
        }
    }
}

impl NamedServer {
    fn is_at(&self, server: &NetworkEndpoint) -> bool {
        is_at(&self.host, self.port, server)
    }
}

fn is_at(host: &str, port: u16, server: &NetworkEndpoint) -> bool {
    server.port() == port && server.host().eq_ignore_ascii_case(host.trim())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RedisMode {
    OneServer,
    Sentinel,
    Cluster,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct KafkaProtocol {
    tls: bool,
    sasl: bool,
}

impl KafkaProtocol {
    fn name(self) -> &'static str {
        match (self.sasl, self.tls) {
            (false, false) => "PLAINTEXT",
            (false, true) => "SSL",
            (true, false) => "SASL_PLAINTEXT",
            (true, true) => "SASL_SSL",
        }
    }
}

fn etcd_mode(name: &str) -> TlsMode {
    match name {
        "Disabled" => TlsMode::Disable,
        "Required" => TlsMode::Require,
        "VerifyCA" => TlsMode::VerifyCa,
        // A name the Mac does not know is https with the system's own checks there.
        _ => TlsMode::VerifyFull,
    }
}

fn etcd_mode_name(mode: TlsMode) -> &'static str {
    match mode {
        TlsMode::Disable => "Disabled",
        TlsMode::Prefer | TlsMode::Require => "Required",
        TlsMode::VerifyCa => "VerifyCA",
        TlsMode::VerifyFull | TlsMode::Strict => "VerifyIdentity",
    }
}

// An entry that names no server is left out, as the Mac's reader leaves it.
fn listed(list: Option<&str>, default_port: u16) -> Vec<NetworkEndpoint> {
    list.unwrap_or_default()
        .split(',')
        .filter_map(|entry| NetworkEndpoint::parse(entry, default_port).ok())
        .collect()
}

fn es_nodes(list: Option<&str>, default_port: u16) -> Vec<(NetworkEndpoint, bool)> {
    list.unwrap_or_default()
        .split(',')
        .filter_map(|entry| es_node(entry, default_port))
        .collect()
}

// A node as the Mac's `esHosts` names one, and whether its scheme asks for TLS.
fn es_node(entry: &str, default_port: u16) -> Option<(NetworkEndpoint, bool)> {
    let entry = entry.trim();
    let (scheme, rest) = entry
        .split_once("://")
        .map_or((None, entry), |(scheme, rest)| (Some(scheme), rest));
    let (https, port) = match scheme.map(str::to_ascii_lowercase).as_deref() {
        None => (false, default_port),
        Some("http") => (false, 80),
        Some("https") => (true, 443),
        Some(_) => return None,
    };
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    if rest.contains(['/', '@']) {
        return None;
    }
    Some((NetworkEndpoint::parse(rest, port).ok()?, https))
}

// An Atlas cluster's name is a seed list. A shard's and a federated database's are servers of their own.
fn is_atlas_seed_list(host: &str) -> bool {
    let host = host.trim();
    let first = host.split('.').next().unwrap_or_default();
    host.ends_with(ATLAS) && !host.ends_with(".query.mongodb.net") && !first.contains("-shard-")
}

#[cfg(test)]
#[path = "mac_fields_tests.rs"]
mod tests;
