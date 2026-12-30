# DynamoDB

Driver id `dynamodb`, crate `core/crates/drivers/dynamodb`. It speaks the
DynamoDB JSON protocol (`application/x-amz-json-1.0`) through
aws-sdk-dynamodb, which signs each request with SigV4 and sends it over
HTTPS to a regional endpoint. There is no SQL: a table is a collection of
items, so the data model is `Document`, as in
[adding-drivers.md, Engines without SQL](../adding-drivers.md#engines-without-sql).

There is no single port. A real account is reached by region: the host
follows the partition, so `us-east-1` is `dynamodb.us-east-1.amazonaws.com`
and `cn-north-1` is `dynamodb.cn-north-1.amazonaws.com.cn`. A custom
endpoint (DynamoDB Local, or a gateway) overrides it; the connect dialog
offers 8000 as the default port for that case. Plain HTTP is allowed only
when the endpoint host is this machine, because the request it signs
carries a session token.

## Status

This is a first implementation pass. These modules stand on
`tablepro-core` alone and are complete and tested:

- `capabilities` - what the engine does.
- `endpoint` - region validation, the partition host, and resolving a
  custom endpoint, ported from the shipped macOS plugin's
  `DynamoDBEndpoint`.
- `errors` - classifying a service error by its `__type`.
- `operations` - the operation set, the read set, and the PartiQL
  read/write test for the client guard.

The SDK-facing modules (`driver`, `connection`, `dialect`,
`editor_session`) are not wired yet. They wait on core changes an additive
lane must not make:

- `SqlGrammar::DynamoDb` and a `sql_syntax::dynamodb` module for PartiQL.
  `SqlDialect::grammar` cannot return without the variant.
- A connection-parameter model for DynamoDB. `Credentials` carries only a
  username and password; `NetworkTarget` and `NetworkOption` have no field
  for the region, an AWS profile, SSO, a session token or a custom
  endpoint URL. The macOS plugin stores six fields (`awsAuthMethod`,
  `awsRegion`, `awsProfileName`, `awsAccessKeyId`, `awsSecretAccessKey`,
  `awsEndpointUrl`); core has no equivalent.
- `ServerCode::DynamoDb`, to keep the service's error code typed through
  `DriverError`. Until then the mapping classifies by category only.

The sections below are the contract these modules meet once wired.

## Reaching the service

aws-sdk-dynamodb connects to the endpoint itself over its own HTTP client,
so it does not take a `TransportStream`. A direct TCP route hands the SDK
the resolved endpoint URL and the region. An SSH route needs a custom HTTP
connector that dials the endpoint through `Transport::open`, the way the
MongoDB driver relays streams; without it an SSH route to DynamoDB Local
is unsupported.

The credential chain resolves from the fields: static keys, a named
profile, SSO, or the local placeholder for DynamoDB Local. Resolving a
profile or SSO can take a round trip, which the connect deadline bounds.
The first request is a `ListTables` so a wrong key or an unreachable
endpoint fails the connect, not the first sidebar read.

## Catalogue

| Sidebar | Operation |
|---|---|
| Tables | `ListTables`, paged by `LastEvaluatedTableName` |
| A table's columns | `DescribeTable` for the key schema, then a bounded `Scan` sample for the other top-level attributes |
| Item count and size | `DescribeTable`'s `ItemCount` and `TableSizeBytes`, refreshed by the service about every six hours, so an estimate |

A table's key schema (partition key, optional sort key) is the row
identity. DynamoDB has no foreign keys, no views and no structure editing
in this pass, so those reads return empty or `Unsupported`.

## Pages, filters and saves

An item opens in the table tab. Pages, filters and saves are the
engine's own calls through `tablepro_core::document`, every value bound:

- A page is a `Scan`, or a `Query` when the filter pins the partition key,
  reading one more item than the limit to know the page was cut and
  carrying `LastEvaluatedKey` forward.
- A save is a `PutItem`, `UpdateItem` or `DeleteItem` on the item's key,
  one request each, with a condition expression on the key so a write that
  does not match the row the person saw fails with
  `ConditionalCheckFailedException`.

## The editor

Each editor tab runs PartiQL through `ExecuteStatement`, one statement at
a time, reading the next page with `NextToken` up to the row and byte
limits. A `SELECT` is a read; any other statement is a write, and an
unknown first word counts as a write. The driver never adds a `LIMIT`.

## Stops and timeouts

DynamoDB is request and response over HTTP with no server-side cancel, so
`statement_stop` is `Abandon`. A stop, a deadline or a dropped caller
drops the in-flight HTTP request; the service finishes the one request it
already has but sends nothing more. A multi-page read stops between pages.
Each request carries the call's remaining deadline as its HTTP timeout.

## Read-only

DynamoDB has no read-only session, so the connection is held read-only by
`ClientGuard`: the driver refuses any operation outside the read set
(`ListTables`, `DescribeTable`, `Scan`, `Query`, `GetItem`) and any
PartiQL statement that is not a `SELECT`, before it is sent.

## Writes

Each item write is its own request, so `dml_writes` is
`StatementByStatement`. There is no editor transaction and no commit to
resolve, so `commit_resolution` is `Unavailable` and `resolve_commit`
answers `Unresolvable`. DynamoDB reports whether a conditional write
matched, so a save proves it touched the item it meant to;
`BatchWriteItem` reports unprocessed items, which the driver resends after
a back-off.

## Trust

The SDK holds its own HTTPS, so the core TLS layer is not used and the
connection form offers no TLS options. The SDK must be built on rustls
with aws-lc-rs, to match the crypto policy
([Linux ADR 0009](../../../linux/docs/decisions/0009-crypto-provider-and-sources.md));
this needs checking against the SDK's default HTTP client. A custom
endpoint on this machine may be plain HTTP.

## Server codes

Errors arrive as a JSON body whose `__type` names the failure. A wrong
key or a bad signature (`UnrecognizedClientException`,
`InvalidSignatureException`, `ExpiredTokenException`) is the login being
refused. `ResourceNotFoundException`, `ValidationException` and
`ConditionalCheckFailedException` keep the service's message.
`ThrottlingException`, `ProvisionedThroughputExceededException` and
`RequestLimitExceeded` ask the caller to back off and retry.

## Limits

A page and an editor run keep at most the row limit, reading one more item
to know the result was cut, and a run keeps the byte limit of rows. A
single request returns at most 1 MB of data, so a page or export reads as
many requests as it needs, each paged by the service's own token.
