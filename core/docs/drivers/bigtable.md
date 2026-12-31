# Bigtable

Driver id `bigtable`, crate `core/crates/drivers/gcp/bigtable`. First-pass scaffold.

Capabilities and credentials (through `tablepro-gcp-auth`, as in [bigquery.md](bigquery.md#connecting)) are in place, so the connect dialog and the registry carry the engine, but reading rows is not implemented: `connect` resolves a token and then returns a scaffold error.

- Data model: key-value, listed under the Wide-column family. Bigtable's real shape is wide rows of column families and qualifiers, which may warrant a data model of its own; key-value is the closest the first pass models.
- Endpoint: `bigtable.googleapis.com:443`, TLS VerifyFull.
- Read-only by client guard; no row count estimate.
- `statement_stop` is `Abandon`: the data API is gRPC, and a dropped call leaves the server to its own deadline.

## Next

The Bigtable data API is gRPC. The client libraries on crates.io bundle their own transport and TLS, so the next step is to fit one to the driver contract, or to write the wire over `tablepro-net`, then implement `scan_keys` and `read_key`.
