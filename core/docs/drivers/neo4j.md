# Neo4j

Driver id `neo4j`, crate `core/crates/drivers/neo4j`. It speaks Bolt through neo4rs, reached over a stream the target's transport opens. The default port is 7687.

Neo4j is a property graph read and written in Cypher. It fits none of the three data models the core has today, so the crate is written but not yet registered. The driver's own traits are in place; what the core still needs is below.

## What the core needs first

| Prerequisite | Why |
|---|---|
| `DataModel::Graph` and `EngineCategory::Graph` | The sidebar lists node labels and relationship types, a label opens in a table tab. `Relational`, `KeyValue` and `Document` each describe a different shape. `capabilities.rs` names `Document` as the nearest existing one so that file builds against the core as it is. |
| `SqlGrammar::Cypher` with a `sql_syntax::cypher` module | The editor splits a Cypher script, tells a read from a write for the read-only guard, and finds the statements that carry a password for the history. `dialect().grammar()` returns this variant. |
| `ServerCode::Neo4j { status }` | A Neo4j status string such as `Neo.ClientError.Security.Unauthorized` survives as a typed code the way every other engine's does. Until it lands the status is kept in the message. |
| A graph catalog model, or a decision to render nodes as documents | `tablepro_core::document` builds MongoDB shell statements, so it cannot serve Neo4j. The label listing, a label's page, filters and saves are Cypher the driver builds. |

These are shared-core changes. Each one touches the exhaustive matches on its enum across the core and the apps, so they are the lead's to land, not an additive driver's.

## Links

neo4rs owns its own Bolt connection pool. The driver holds one `Graph` for the workspace and opens a session of its own for each editor tab, so a long run holds up nothing else. A login signs in with the username and password over Bolt's basic scheme, the connection's database when one is named, and the app's name and version as the Bolt user agent. The first connection opens at connect, so a wrong password fails there.

## Transport and TLS

neo4rs dials a URI and runs its own TLS; it does not take a stream handed in. On a direct route it dials the target's address. On an SSH forward the stream comes from `Transport::open` with no address to dial, so the driver runs a loopback relay whose every accepted stream is a transport stream, the same way the MongoDB driver does. neo4rs then dials `bolt://127.0.0.1:<relay>` in the clear and the relay negotiates TLS on the transport stream with rustls on aws-lc-rs, checked against `tls_server_name()`. Letting neo4rs do TLS would check the certificate against the loopback address, which is wrong behind a forward. A new connection starts on `Disable`, as cypher-shell does without `+s` ([core ADR 0014](../decisions/0014-tls-mode-of-a-new-connection.md)).

## The editor

The editor runs one Cypher statement per round trip and stops at the first that fails. A statement with records streams `ResultSetStarted` with its columns, then `Rows` in batches, then `ResultSetFinished`; one without records reports the counters Neo4j gives. `BEGIN`, `COMMIT` and `ROLLBACK` move the tab's explicit transaction, tracked so the banner is right. The run's row limit keeps at most the limit and reads one more record to know the set was cut. A history entry is withheld when a statement carries a password: `CREATE USER ... SET PASSWORD`, `ALTER USER ... SET PASSWORD`, `ALTER CURRENT USER SET PASSWORD`, and the `dbms.security.createUser` and `dbms.security.changePassword` procedures.

## Stops and timeouts

Neo4j runs one query at a time on a session. A stop terminates the running transaction over Bolt RESET, which the server acknowledges, so `statement_stop` is `Server`. A call that times out or loses its link checks the route with `RETURN 1` on a connection of its own within the cancel grace; only a route that fails it marks the link lost.

## Read-only

Cypher has no read-only session the driver can rely on across versions, so a read-only connection rests on the app's own check (`ReadOnlyEnforcement::ClientGuard`): the classifier in `sql_syntax::cypher` tells a read from a write, and a write is refused before it is sent. An unknown clause counts as a write. On a cluster, a reader routing role and Bolt access mode tighten this; neither is a per-statement guarantee.

## Writes

A write runs inside an explicit Bolt transaction and commits as a unit, so `dml_writes` and `ddl_writes` are `Transactional`. A Cypher write reports the nodes, relationships and properties it changed, which a save's row guard reads. `commit_resolution` is `Unavailable`: Neo4j keeps no record a later call could ask about.

## Client library

neo4rs is on crates.io and is the community Bolt driver. The concerns to settle before it ships are its TLS crypto provider (it has to be rustls on aws-lc-rs, not ring) and that it dials by itself, which the relay above works around. If neither can be met, the Bolt wire is small enough to write over `tablepro-net`.
