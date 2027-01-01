# 0165: The apps ship only the engines we can validate

- **Status**: Accepted
- **Date**: 2026-12-31, amended 2027-01-01

## Context

0025 links every driver into Linux and Windows at compile time, and the FFI's `engines` feature turns them all on. An engine no one has opened against a real server can't ship: the driver may compile and pass its unit tests, but a release can't stand behind a connection no one has made. Twelve were in that state when this was written; the 2027-01-01 amendment ships four of them on the maintainer's call.

Seven reach a cloud service we have no account to test against: BigQuery, Bigtable, Firestore and Spanner on Google Cloud, Snowflake, and Cloudflare D1 and R2 SQL. Neo4j is a scaffold whose `connect` returns `Unsupported` until the core gains a graph model and a Cypher grammar (`core/docs/drivers/neo4j.md`). Elasticsearch, SAP HANA, KingbaseES and StarRocks have drivers that build and pass their unit tests, but no one here has run them against a live server yet.

## Decision

- **The default `engines` feature leaves the gated engines out.** Each keeps its own per-engine feature, so a build can still turn it on. KingbaseES and StarRocks ride the postgres and mysql crates; their feature gates only the registry entry, not the crate.
- **`engines-unvalidated` turns the gated engines back on.** CI builds and tests the FFI with it, so the crates and their registry wiring cannot rot.
- **The Linux app registers the gated engines only under its own `engines-unvalidated` feature.** Windows builds the FFI with default features, so it drops them too. Android links five engines. The Apple apps run on the core; SAP HANA keeps its own Mac plugin (HanaBridge), which this decision leaves untouched.
- **A saved or synced connection for a gated engine still lists.** Its driver does not link, so opening it reports `connect.unknown_driver`, which the app words into a message.

## Consequences

- A release offers engines someone has connected to, and any the maintainer clears by name (see the amendment).
- Turning an engine on is one line: run it against a server, then move its feature into `engines`.
- The gated crates stay compiled, clippy'd and tested, ready for when a server or an account exists.

## Alternatives considered

- **Ship them behind a flag the user flips**: a half-working engine in a shipped build is worse than its absence.
- **Delete the crates**: the work is done and reviewed; deleting it would mean redoing it.

## Amendment (2027-01-01)

The maintainer cleared Cloudflare D1, Cloudflare R2 SQL, KingbaseES and StarRocks to ship on Windows and Linux without a run against a real server; their features move into the default `engines` set. Eight stay gated: BigQuery, Bigtable, Firestore and Spanner on Google Cloud, Snowflake, Neo4j, Elasticsearch and SAP HANA.
