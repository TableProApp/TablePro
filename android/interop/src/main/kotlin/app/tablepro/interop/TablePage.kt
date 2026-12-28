package app.tablepro.interop

import app.tablepro.ffi.PageResume
import app.tablepro.ffi.TablePageRead

/** One page of a table being read. Its rows are the [run]'s only result set. */
public class TablePage internal constructor(
    read: TablePageRead,
    pending: PendingEvents,
) : AutoCloseable {
    private val handle = Handle(read)
    public val run: QueryRun = QueryRun(read.run(), pending)

    /** Columns that address a row may follow these. They are not shown. */
    public val visibleColumns: Int = read.visibleColumns().toInt()

    /** False when the engine only reaches a page through the ones before it, so there is no going to any page. */
    public val canSeek: Boolean = read.canSeek()

    internal fun resume(): PageResume? = handle.borrow { it.nextPage() }

    override fun close() {
        run.close()
        handle.close()
    }
}
