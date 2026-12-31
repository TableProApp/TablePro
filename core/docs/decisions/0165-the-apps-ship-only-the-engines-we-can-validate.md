# 0165: The apps ship only the engines we can validate

- **Status**: Accepted
- **Date**: 2026-12-31

## Context

0025 links every driver into Linux and Windows at compile time, and the FFI's `engines` feature turns them all on. Eight cannot be validated for this release. Seven reach a cloud service we have no account to test against: BigQuery, Bigtable, Firestore and Spanner on Google Cloud, Snowflake, and Cloudflare D1 and R2 SQL. The eighth is Neo4j: its crate is a scaffold whose `connect` returns `Unsupported` until the core gains a graph model and a Cypher grammar (`core/docs/drivers/neo4j.md`). Every crate compiles and its unit tests pass, but no one can open a working connection, so a release cannot stand behind them.

## Decision

- **The default `engines` feature leaves the eight out.** Each keeps its own per-engine feature, so a build can still turn it on.
- **`engines-unvalidated` turns the eight back on.** CI builds and tests the FFI with it, so the crates and their registry wiring cannot rot.
- **The Linux app registers the eight only under its own `engines-unvalidated` feature.** Windows builds the FFI with default features, so it drops them too. Android links five engines and never had them. The Apple apps run one engine on the core.
- **A saved or synced connection for one of the eight still lists.** Its driver does not link, so opening it reports `connect.unknown_driver`, which the app words into a message.

## Consequences

- A release offers only engines someone has connected to.
- Turning an engine on is one line: move its feature into `engines`.
- The gated crates stay compiled, clippy'd and tested, ready for when an account exists.

## Alternatives considered

- **Ship them behind a flag the user flips**: a half-working engine in a shipped build is worse than its absence.
- **Delete the crates**: the work is done and reviewed; deleting it would mean redoing it.
