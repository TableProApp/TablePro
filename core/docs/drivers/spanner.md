# Spanner

Driver id `spanner`, crate `core/crates/drivers/gcp/spanner`. First-pass scaffold.

Capabilities and credentials (through `tablepro-gcp-auth`, as in [bigquery.md](bigquery.md#connecting)) are in place, so the connect dialog and the registry carry the engine, but running queries is not implemented: `connect` resolves a token and then returns a scaffold error.

- Data model: relational.
- Endpoint: `spanner.googleapis.com:443`, TLS VerifyFull.
- A database is required: Spanner addresses an instance and a database, both named in the connect form.
- Read-only by session default; DML transactional; DDL runs as a long-running operation, one statement at a time.

## Next

The Spanner API is gRPC. Fit a client library to the driver contract, or write the wire over `tablepro-net`, then implement the catalog and the read path. GoogleSQL would share BigQuery's dialect once a `SqlGrammar::GoogleSql` variant lands in core.
