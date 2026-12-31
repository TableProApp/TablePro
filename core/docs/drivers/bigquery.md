# BigQuery

Driver id `bigquery`, crate `core/crates/drivers/gcp/bigquery`. It speaks the BigQuery REST v2 API over hyper with rustls on aws-lc-rs, through `tablepro-gcp-auth` for credentials. BigQuery is a cloud warehouse at a fixed Google host (`bigquery.googleapis.com:443`), so the driver dials Google directly rather than through the connection's transport, and it is listed under the Analytical family.

This is a first implementation pass. Reads and the catalog work; writes, structure changes, result pagination and query plans do not yet.

## Connecting

There is no server to name. The connect form's Database field is the Google Cloud project id; left empty, the project is read from the credentials. Credentials are a service-account JSON key or Application Default Credentials:

- First pass: the password field holds the path to a service-account JSON file. An empty field falls back to Application Default Credentials (`GOOGLE_APPLICATION_CREDENTIALS`, then the gcloud well-known file). A dedicated auth mode for picking a key file or ADC is a core change still to land.
- `tablepro-gcp-auth` signs a JWT bearer assertion with the key (RS256, aws-lc-rs) and exchanges it at `https://oauth2.googleapis.com/token` for an access token, cached per scope and refreshed a minute before expiry. The driver sends it as `Authorization: Bearer`.

The first request after connect lists datasets, which proves the token and the project. A cancel there abandons the connect.

TLS is always VerifyFull: the endpoint answers only over HTTPS, so there is nothing to turn off, and no CA file or client certificate.

## The sidebar

| Shown | From |
|---|---|
| Schemas | `datasets.list` for the project |
| Tables and views | `tables.list` for a dataset; `TABLE`, `VIEW` and `MATERIALIZED_VIEW` map to their kinds |
| Columns | `tables.get`, each field's name, type and mode |

A field's type is kept as the engine's own spelling (`STRING`, `INT64`, `ARRAY<...>`) and read as server text. BigQuery has no foreign keys or indexes, so those lists are empty, and no row is named uniquely, so the grid is read-only.

## Reads

A page or a count runs through `jobs.query` with `useLegacySql: false`. A bounded read asks for one row past its limit to learn whether the result was cut, keeps the limit, and finishes `ReadPastLimit` when there were more. The server-side `timeoutMs` comes from the call's deadline; a query that does not finish within it is reported as a timeout rather than polled as a job (first-pass gap). `count_rows` wraps the read in `SELECT COUNT(*) FROM (...)`.

Values decode to text in this pass: every scalar arrives as a JSON string and is kept as it is, and a REPEATED or RECORD field keeps its JSON. Typed decoding and query parameters (values are inlined as GoogleSQL literals for now) are later steps.

## The editor

An editor tab runs one statement per run through `jobs.query`. A SQL error the server reports ends the run as Failed; the session stays open. There is no multi-statement script, transaction tracking (it always reports Idle) or `COPY`. The run's row limit applies as for a page.

## Writes

Not implemented in this pass. `write_batch` refuses. BigQuery's DML is not transactional per statement, so a save path will record each statement in a `WriteLedger` as `StatementByStatement`.

## Stops and timeouts

`jobs.query` is one synchronous request. A stop drops the request, which stops the client from waiting; the server-side job runs to its own timeout, so `statement_stop` is `Server` by intent but cancelling the job (`jobs.cancel`, which needs the job id) is a gap, and the delivery is in-band for now. A workspace call's deadline bounds the request; a lost link marks the connection lost.

## Gaps

- No `ServerCode::Gcp` variant: a server error carries its reason in the message with no typed code.
- GoogleSQL borrows MySQL's grammar for lexing and backtick quoting. A `SqlGrammar::GoogleSql` variant (a core change) would carry its own keywords, types and credential statements.
- No result pagination (`pageToken`), so a read returns only the first page; an export past one page is cut.
- No writes, structure changes, query plans, or typed value decoding.
