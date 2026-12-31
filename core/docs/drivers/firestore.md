# Firestore

Driver id `firestore`, crate `core/crates/drivers/gcp/firestore`. First-pass scaffold.

Capabilities and credentials (through `tablepro-gcp-auth`, as in [bigquery.md](bigquery.md#connecting)) are in place, so the connect dialog and the registry carry the engine, but reading documents is not implemented: `connect` resolves a token and then returns a scaffold error.

- Data model: document, listed under the Document family. A collection would open in the table tab ([Linux ADR 0026](../../../linux/docs/decisions/0026-documents-in-the-table-tab.md)).
- Endpoint: `firestore.googleapis.com:443`, TLS VerifyFull.
- Read-only by client guard; no row count estimate.
- `statement_stop` is `Abandon`: the REST read is dropped and the server runs it to its own deadline.

## Next

Fit a Firestore client library to the driver contract, or write the gRPC/REST wire over `tablepro-net`, then implement `fetch_columns` from a sampled set of documents and the document read path per [Engines without SQL](../adding-drivers.md#document-engines).
