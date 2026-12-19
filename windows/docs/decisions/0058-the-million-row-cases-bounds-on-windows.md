# 0058: The million-row case's bounds on Windows

- **Status**: Accepted
- **Date**: 2026-12-18

## Context

The core's `large_table` case fills 1,000,000 rows of about 100 MB, pages through them and exports them (`core/crates/test-support/src/conformance/cases/large_table.rs`). Windows needs the same check through its interop, and two things differ.

- The core case follows each page's `AfterKey`, so a page costs the same at any depth. `ReadTablePageAsync` takes an offset, which the core turns into `LIMIT ... OFFSET` on SQLite, so a deep page reads every row before it.
- The core case resets Linux's peak resident memory through `/proc/self/clear_refs`. Windows has no reset for `Process.PeakWorkingSet64`.

## Decision

`tests/TablePro.Interop.Tests/LargeTableTests.cs` runs on Windows only, in the `Timing` collection so nothing runs beside it, on SQLite.

- It fills 1,000,000 rows with 100-byte labels, warms the first page and a 1,000-row export, then reads all 1,000 pages of 1,000 rows by offset and checks every id and label. It jumps to the last page, then exports the table as CSV with every field quoted and checks every line.
- The working set is sampled every 10 ms and after each page, from a baseline taken after a full collection.
- Each timed step runs under a cancellation deadline, so a stall fails the test at its bound rather than at the job's timeout.

| Bound | Windows | Core case | Why |
|---|---|---|---|
| Fill | 120 s | 120 s | The same work. |
| Whole walk | 240 s | 90 s | An offset walk reads about 500 million rows in all. |
| Each page, the last one included | 5 s | 2 s | A deep offset reads the rows before it, and hosted runners jitter. |
| Export | 90 s | 90 s | The same streamed export. |
| Working-set growth, paging or export | 64 MiB | 64 MiB | A table held whole would pass this many times over. |

The core case's early-against-deep page comparison does not apply: an offset page gets slower with depth by design.

## Rationale

- On an Intel Core i3-10110U with 8 GB, two runs walked in 88 and 108 s, the slowest page took 1.2 s, export took 8 s, and paging and export grew the working set by 2 and 10 MiB. An earlier run with a 2 s page bound failed at offset 904,000 on a 2.7 s page.
- DuckDB stays in the core case only: through the Windows interop its walk took 75 s and its export 4 s, about 80 s more per job for the same calls.

## Consequences

- Each Windows test job runs about two minutes longer; the macOS job skips the case.
- If the pager moves to `NextPage` for SQLite, the walk and page bounds return to the core's and the depth comparison comes back.
