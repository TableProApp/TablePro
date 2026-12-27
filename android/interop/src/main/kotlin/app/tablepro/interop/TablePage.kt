package app.tablepro.interop

import app.tablepro.ffi.TablePageRead

/** One page of a table being read. Its rows are the [run]'s only result set. */
public class TablePage internal constructor(
    read: TablePageRead,
    pending: PendingEvents,
) : AutoCloseable {
    public val run: QueryRun = QueryRun(read.run(), pending)

    /** Columns that address a row may follow these. They are not shown. */
    public val visibleColumns: Int = read.visibleColumns().toInt()

    init {
        read.close()
    }

    override fun close(): Unit = run.close()
}
