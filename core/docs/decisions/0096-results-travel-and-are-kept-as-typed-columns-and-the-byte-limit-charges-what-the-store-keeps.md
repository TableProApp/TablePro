# 0096: Results travel and are kept as typed columns, and the byte limit charges what the store keeps

- **Status**: Accepted; amends 0020, 0003 and 0007
- **Date**: 2026-11-29

## Context

[0063](0063-the-macos-app-holds-its-results-in-the-core-before-its-engines-move.md) makes the core's `ResultStore` the one result store and has it land as #4522 leaves it. As 0020 left it:

- **Rows of enums.** Every driver sent `ResultEvent::Rows(Vec<Vec<Value>>)`: a heap `Vec` per row and one more buffer per text, JSON or bytes cell. `RowBatch`, `ByteLimitSink` and the script collector each walked every row to measure it.
- **Three copies on append.** `ResultStore::append` formatted every cell to text into a staged column, then copied bytes, kinds, `raw` and ends again into its chunk under the write lock. Each cell kept 17 bytes of overhead, and integers and timestamps were kept twice, as text and as `raw`.
- **A measure the store never keeps.** 0020's limit counts `Value::retained_bytes`, 32 bytes a slot plus the heap. A million rows of ten short values measure about 1.5 times what the store holds.
- **Pages held whole.** 0020 exempts table pages, and every driver collected a page before the first event.
- **PostgreSQL as text.** The editor read through the simple protocol, so every column was untyped text: numbers sorted as text, -5 before -10 and 1.5 before 1.25.
- **A sort under the lock.** `row_order` built a `Value` per row while it held the store's read lock, so a sort stalled a streaming append and could not be cancelled.
- 0003 left open how 7 of the 22 `Value` variants are held in columns.

The maintainer decided on 2026-11-26 that the row limit is a user setting and no app imposes one (#4559, D3).

## Decision

### The batch

`tablepro_core::ResultBatch` carries a set's rows column by column, and `ResultEvent::Rows` carries one. A driver decodes each cell straight into it, typed (`ValueRef`: integers, floats, booleans, dates, times, timestamps with their offset, UUIDs, intervals, and text, JSON and bytes borrowed from the wire), or as a `Value` for the rest. `Value` stays for keys, edits and parameters.

- **A column's lane follows its values, not its declared type.** Every engine sends other variants in a typed column (an `Other` or `Undecodable` beside the main kind, ClickHouse's `Int`, `UInt` and `WideInt` in one column, MongoDB's mixed fields), so the first non-null value picks the lane. A second kind turns the column mixed: a kind byte and a slot per cell, one lane per kind. A column of one kind keeps no kind byte.
- **Fixed-width lanes with a validity bitmap**: bool, i32, i64, u64, f32, f64, UUID, date (days as an i32), time and time with offset (`SqlTime`, nanoseconds kept), timestamp (microseconds as an i64, with a lane of nanoseconds below a microsecond only once a value has them), timestamp with offset (the same plus the offset in seconds), interval.
- **Variable-width lanes** keep u32 offsets and the bytes: text, JSON, bytes, and a decimal's or wide integer's exact text as `Display` writes it. A value no lane holds exactly (bits, arrays, `Other`, `Undecodable`, a leap second, text past 4 GiB) is kept whole.
- **Every value reads back equal to the one pushed**, so the Linux app, which holds rows, sees what it saw.
- **Batches grow.** The first of a set is full at 256 rows, so its first rows show at once; each next one holds twice as many up to 65,536 rows. Every batch is full at 4 MiB, and after the first, at 100 ms.

### The store

- **A batch is kept as it came**, a chunk of its own, with the columns as they were when its rows arrived. A small batch joins the last chunk while that holds fewer than 4,096 rows. Nothing is formatted on append.
- **Text is made when it is read.** A window, a copy, an export and an edit read each cell through a view that writes the kind byte, `raw` and text `ColumnCells` wrote before: `value_text` under the chunk's column type, digits for integers. So the window ABI, the Windows app and every export read byte for byte as before. The one change is `raw` for a time with nanoseconds that are not whole microseconds: its truncated microseconds instead of 0.
- **A sort reads the store's own cells.** It snapshots the chunks under the read lock and lets go of it, orders keys taken from the lanes (text by its head as `value::order` reads it, decimals parsed once), one chunk at a time and then merged, and checks a cancel token between steps. `ResultSet::sorted` is async and takes a `CancelToken`. Values sort as they were read, so typed PostgreSQL numbers sort as numbers, an array by its elements, and a time below a microsecond no longer reads as midnight. This replaces 0007's rebuilding of each value from its display text.

0003's first open point is settled: every variant has a columnar form, and none falls back to a text column.

### The byte limit

0020's limit now charges the bytes the store keeps for each row, read from the batch by length: a fixed lane's slot (1 byte for a bool, 4 for a date, 8 for an i64, a double or a timestamp, 12 with an offset, 2 more for a timestamp lane that keeps nanoseconds), 4 bytes of offset plus the length for text, `Value::retained_bytes` for a value kept whole, and 5 more for a cell of a mixed column. A cell's cost follows its lane, so one row can measure a few bytes apart in two batches, and the row a run is cut at can move by a few rows between two runs of one statement; 0020's "the same rows measure the same" now holds per batch. Its other rules stand: whole rows, never a stop, once in the session.

### PostgreSQL

The editor keeps `DECLARE` on the simple protocol and sends the `FETCH` through the extended protocol as an unnamed statement, which PgBouncer's transaction pooling allows. The rows come in binary with their type OIDs and decode through `codec/`; only a type with no native decoder stays exact text. An editor result then shows its values as a table page does: a timestamp with time zone at `+00:00`, a boolean as `true` or `false`, a `bytea` as its bytes, an array and an interval as `value_text` writes them. A statement that cannot be a cursor (a data-modifying `WITH`, `SELECT INTO`, `INSERT ... RETURNING`) still runs on the simple protocol and comes back as text.

### Table pages

`Connection::stream_bound` reads a generated statement a batch at a time, and `query_bound` collects it; `bridged_sink` carries the batches back from the task a connection runs the read on. `browse::stream_page` streams a page read forward from the first row or an offset through `ByteLimitSink` into the store, walking a keyless PostgreSQL table's heap into one set. A page read backward is held as before and sent whole, since its order is known only at its end. A page the server pages (Cassandra) is sent whole and not cut: its next page resumes past the whole page, so a cut would lose the rows between. A page the limit cut finishes `ByteLimit`, and the Windows pager reads it as having more rows, the next page starting at the first row it did not keep.

### The row limit

The editor row limit is a user setting with no app-imposed maximum (D3). It keeps its default of 10,000: the byte limit, not the row count, bounds memory, and the default is what a run reads unless the user asks for more. The largest limit is `RowLimit::LARGEST`, since PostgreSQL reads its FETCH count as a 32-bit integer; the Windows app drops its clamp to 1,000,000 and accepts up to that.

## Rationale

- **One shape from the wire to the store.** The store keeps what the driver built, so a cell is copied once, and the byte count is known as the batch fills instead of measured again by each sink.
- **The value picks the lane.** A lane chosen from the declared type would drop or reinterpret every cell an engine sends in another variant; the mixed form costs only the columns that need it.
- **Text at read time, under the type the rows came with.** A window is a few thousand cells, so formatting them per fetch costs nothing a user sees, and a `ColumnsResolved` after rows cannot change text already shown.
- **Charge what is kept.** A limit on a shape nobody holds stops runs early and says nothing about memory.
- **Pages under the same bound.** A page of large values was the one read nothing bounded.
- **No app-imposed row limit.** A cap moves the point where data is lost; the byte limit and the store's cost per cell bound memory.

## Consequences

- `RowBatch` is gone. A driver builds a `ResultBatch`, a sink reads it with `cell`, `rows` or `into_rows`, and `ReadEmitter` takes typed cells with `push` and `end_row`.
- Every driver implements `stream_bound`; Cassandra and Redis decode a page whole and send it with `send_query_result`.
- A run's byte limit keeps more rows than before for the same bytes; the 256 MB default stands.
- The Linux app reads pages through `read_page` and holds its rows, so its pages stay bounded by their row count alone, and its editor keeps its fixed limits of 10,000 rows a statement and 100,000 a run until it has a row-limit setting of its own.
- Rows a driver decoded before a server error or a stop reach the sink before the error, and such a set does not finish `Complete`.

## Verification

- `cargo test -p tablepro-core result_batch`: every `Value` variant reads back equal, lanes join across bitmap words, the byte count equals the sum of its rows.
- `cargo test -p tablepro-ffi results`: every variant under each column kind packs the kind, `raw` and text it packed before; typed integers and decimals sort numerically; a sort can be cancelled.
- `cargo bench -p tablepro-ffi --bench result_store`: `RunSink` and `ResultStore` at 1M x 20 and 1M x 200.
- The PostgreSQL integration tests: an editor result of `(-5), (-10), (1.5), (1.25)` has a numeric column and sorts -10, -5, 1.25, 1.5.

## Alternatives considered

- **Lanes by the declared type.** Every engine mixes variants within a typed column.
- **Arrow arrays as the batch.** 0003 measured Arrow's 27 crates and its doubling builders, and the window call would still format each cell; DuckDB's Arrow chunks are copied into the lanes instead.
- **Format on append, as before.** It keeps the three copies and the text of every integer.
- **Keep pages exempt.** A page of wide rows stays unbounded, and the store holds it three times while it appends.
