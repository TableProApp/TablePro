# Apache Kafka

Driver id `kafka`, crate `core/crates/drivers/kafka`. It speaks the Kafka protocol through rskafka, a pure-Rust client, over streams the driver relays from `Transport::open`. Kafka has no SQL and no keys: a topic is an append-only log, so the driver meets the key-value contract, listing topics as keys of kind Stream and reading a topic a window of messages at a time. How a key-value engine meets the contract is in [adding-drivers.md, Engines without SQL](../adding-drivers.md#engines-without-sql).

The default port is 9092. This first pass is read-only: it browses topics and messages. It does not produce, delete topics, read consumer groups, or run editor commands.

## Client library

rskafka over librdkafka (rdkafka):

- rskafka is pure Rust on crates.io, no fork, no git source.
- Its TLS is a `rustls::ClientConfig` the driver supplies, built with aws-lc-rs by `tablepro_net::tls::build_client_config`. rdkafka is a C library that bundles its own TLS and cannot take a stream, which the supply-chain and crypto rules refuse ([Linux ADR 0005](../../../linux/docs/decisions/0005-supply-chain-policy.md), [0009](../../../linux/docs/decisions/0009-crypto-provider-and-sources.md)).
- A fetch has no server-side cancel, so the driver bounds each read and drops it; `StatementStop::Abandon`.

rskafka does not implement consumer-group admin or DeleteTopics, so those features are out of this pass.

## Connecting

The connect form takes a bootstrap broker list (`NetworkOption::HostList`). Encryption and authentication come from the TLS mode and the login:

| TLS | Login | Kafka calls it |
|---|---|---|
| off | none | PLAINTEXT |
| on | none | SSL |
| off | username and password | SASL_PLAINTEXT |
| on | username and password | SASL_SSL |

SASL is PLAIN only. SCRAM-SHA-256 and SCRAM-SHA-512 are not offered yet, so a connection that asks for one is refused before it is dialed (`ConfigError::KafkaScramUnsupported`).

A connection a Mac made names the protocol in `kafkaSecurityProtocol` and its brokers in `kafkaBootstrapServers`. The store opens it by those and writes them when it is edited ([core ADR 0168](../decisions/0168-a-connection-opens-by-the-fields-the-mac-reads.md)).

rskafka connects to broker addresses itself, so each broker goes through a relay on the connection's transport, the way the MongoDB driver relays the mongodb crate. The relay carries the bootstrap connection, with TLS negotiated to the broker past an SSH forward and checked against `tls_server_name()`. rskafka then follows the cluster's metadata to the brokers' advertised listeners and dials those. A cluster whose advertised addresses are not reachable from the client, such as a multi-broker cluster behind one SSH forward, cannot be read past the bootstrap broker. Reach such a cluster directly, or advertise addresses that resolve through the forward.

## Topics

`scan_keys` lists topics from a Metadata read, each as a key of kind Stream. Kafka has no server-side glob over topic names, so the cluster lists them all and the pattern (`*` and `?`) is matched in the driver. The listing stops at its limit (5,000 for the sidebar) and says whether it was complete. Internal topics are listed as they are.

`read_key` reads one window of a topic's messages from one partition, in offset order:

- The window's cursor is `kafka:<partition>:<offset>`. An empty or foreign cursor starts at the first partition's earliest offset.
- A partition's bounds come from ListOffsets (earliest, latest). A read past retention snaps forward to the earliest offset still kept.
- The window fetches up to its limit records with a 1 MiB byte budget, so one fetch never reads a whole partition into memory.
- The next window is the next offset in the partition while it has more, then the next partition's start, then the end. Paging walks the whole topic in partition order.

Each row is partition, offset, timestamp (epoch milliseconds), key, value and headers. A key or value is read as UTF-8 and left lossy when it is not; a binary payload reads as replacement characters in this pass. Headers are a JSON object. The topic's length is the sum of every partition's latest minus earliest, which retention and compaction make a snapshot, not a fact.

## The editor

Kafka has no command language, so this pass opens no editor session: `open_editor_session` is `Unsupported(EditorCommand)`. A console (KafkaQL: SHOW TOPICS, DESCRIBE, CONSUME, PRODUCE) is a follow-up that needs a `SqlGrammar::Kafka` variant and a `sql_syntax::kafka` module in the core.

## Stops and timeouts

A read sends one bounded request at a time (a Metadata read or a Fetch) and stops between them. A Fetch has no server-side cancel, so the stop travels with the work (`StopDelivery::InBand`): the call drops its request, and the broker runs an abandoned fetch to its own max wait, which the driver sets to zero so a bounded read returns what is there without blocking. A call that times out or loses its client checks the cluster with a Metadata read within the cancel grace, and only a cluster that fails it marks the link lost.

## Read-only

Kafka messages are immutable, and there is no read-only session, so a read-only connection rests on the app's own check (`ReadOnlyEnforcement::ClientGuard`). This pass sends no write at all: `write_batch` is `Unsupported(Tables)`, and there is no editor to produce through.

## Writes

The app saves nothing to Kafka. `write_batch` is `Unsupported(Tables)` and `commit_resolution` is `Unavailable`.

## Trust

A new connection starts on `Disable`, as a Kafka client without a security protocol does ([core ADR 0014](../decisions/0014-tls-mode-of-a-new-connection.md)).

TLS is rustls with aws-lc-rs from `tablepro_net::tls::build_client_config`, negotiated by the relay around the transport's stream with tokio-rustls, so an SSH forward carries it too. The certificate is checked against `tls_server_name()`, which the server name override can set on any route. A client certificate is presented when given, for a broker that maps one to a principal (`ssl.principal.mapping.rules`).

## Server codes

A broker's protocol error is mapped by what it means: a SASL or authorization failure is an authentication error; a request that timed out is a timeout; a topic the broker does not know reads as gone, so a missing topic is `None` rather than an error. Other protocol errors keep the broker's message. A broker does not report its Kafka release, only the cluster, so the connection shows the product name without a version.
