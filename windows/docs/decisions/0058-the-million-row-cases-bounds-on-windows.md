# 0058: The million-row case's bounds on Windows

- **Status**: Accepted; amends 0007
- **Date**: 2026-12-18

## Context

The core's `large_table` case fills a table of 1,000,000 rows with about 100 MB of text, pages through it, and exports it (`core/crates/test-support/src/conformance/cases/large_table.rs`). Windows needs the same check through its interop API, but two parts differ.

`ReadTablePageAsync` takes the pager's offset. For a SQLite table in key order, the FFI turns offset 0 into `PagePosition::First` and any later offset into `PagePosition::Offset(rows)`. The core builds that as `ORDER BY key LIMIT ... OFFSET`. The core case instead follows the `AfterKey` position of the page before, whose cost stays flat as the table gets deeper. A Windows walk therefore cannot take the core case's 90 second walk bound, and its page bound has to allow for the rows an offset read skips.

Windows also has no `VmHWM` it can reset, as the core case resets Linux's peak through `/proc/self/clear_refs`. `Process.PeakWorkingSet64` is a lifetime high-water mark that nothing here can reset.

DuckDB already runs the core case, on Windows as elsewhere. A probe through the Windows interop on the development machine took 75.16 seconds for its 1,000-page walk and 4.14 seconds for its export. Adding it here would add about 90 seconds to each normal Windows test job for the same interop calls, so this case uses SQLite only.

## Decision

`tests/TablePro.Interop.Tests/LargeTableTests.cs` runs in the `Timing` collection, so no other test runs beside it. It runs only on Windows, since its bounds are Windows bounds.

- It fills SQLite with 1,000,000 rows whose labels are 100 bytes, about 100 MB, and checks the count. The default page size is 1,000 rows.
- It warms the first page and a 1,000-row export. It reads every page through `ReadTablePageAsync`, checks every id and label, and times each read. It checks the first page and the last page, reads the last page again by offset, and times that read.
- It exports the whole table through `ExportTableAsync` with every CSV field quoted, then checks the header and all 1,000,000 lines in key order, and that no line follows them.
- It measures resident memory as the process's working set. A sampler takes `WorkingSet64` every 10 ms, and the test also samples after each page. The baseline is taken after a full garbage collection and the warm-up, so the measured growth is what paging or export adds.

The bounds are:

| Bound | Windows | Core case | Why |
|---|---|---|---|
| Fill | 120 s | 120 s | The same setup work. |
| Whole walk | 240 s | 90 s | Windows reads by offset, not by a key seek. This is the core case's total case limit. |
| Each page, including the last | 5 s | 2 s | A deep offset reads the rows before it. The wider ceiling also covers hosted runner jitter. |
| Export | 90 s | 90 s | The same streamed export. |
| Working-set growth, paging or export | 64 MiB | 64 MiB | A 100 MB table held whole would pass this many times over. |

The early-and-deep page comparison is not applied. An offset read gets slower with depth by design; the page and whole-walk bounds still apply. The 5 second page bound is a regression ceiling, not a target for a deep jump.

### What the development machine showed

On an Intel Core i3-10110U with 8 GB of RAM:

- Fills took 2.22 to 3.56 s, counts 115.2 to 164.3 ms, walks 88.13 to 107.64 s, and exports 7.93 to 8.05 s.
- The slowest page in the two complete runs took 552.5 to 1,202.1 ms. Early 100-page means were 17.5 to 40.3 ms, deep means 135.3 to 136.8 ms, and last pages 137.0 to 138.4 ms.
- Paging raised the working set by 2.0 to 2.1 MiB and export by 9.6 to 10.5 MiB. The file held 111,888,909 bytes.
- An earlier run with a 2 second page ceiling stopped at offset 904,000, where one page took 2,696.6 ms. That is why the Windows ceiling is 5 s.

These numbers come from the development machine, not a hosted runner.

## Consequences

- Each normal Windows test job gains a case of about two minutes. The macOS job skips it.
- The case records the cost of the pager's real offset path. If Windows later resumes a keyset page through `NextPage`, the walk and page bounds can come back to the core's, and the depth comparison can return.
- DuckDB keeps its coverage in the core case. Q-02's normal Windows job tests SQLite.
