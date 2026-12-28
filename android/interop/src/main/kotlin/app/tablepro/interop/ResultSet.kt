package app.tablepro.interop

import app.tablepro.ffi.CellTextHead
import app.tablepro.ffi.GridCopy
import app.tablepro.ffi.GridCopyFormat
import app.tablepro.ffi.ResultColumnInfo
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.withContext
import app.tablepro.ffi.ResultSet as CoreResultSet

/** The rows one statement returned, which the core holds. The [QueryRun] it came from closes it. */
public class ResultSet internal constructor(
    set: CoreResultSet,
) : AutoCloseable {
    internal val handle = Handle(set)
    private val reading = Any()
    private var cursor = 0L
    private var closed = false

    public val index: Int = set.index().toInt()

    /** Again after `RunEvent.ColumnsResolved`, for an engine that knows its types only once rows arrive. */
    public fun columns(): List<ResultColumnInfo> = handle.borrow { it.columns() }

    public fun rowCount(): Long = handle.borrow { it.rowCount().toLong() }

    /** Reads the part of [rows] and [columns] the set holds, each text cut at [maxChars]. */
    public suspend fun window(
        rows: LongRange,
        columns: IntRange,
        maxChars: Int,
    ): ResultWindow =
        withContext(Dispatchers.Default) {
            val rowCount = Math.toIntExact(rows.last - rows.first + 1)
            val columnCount = columns.last - columns.first + 1
            // The core allows one thread at a time on a cursor, and none after it is freed.
            synchronized(reading) {
                // A screen that goes away closes the set while its last read is under way.
                if (closed) ensureActive()
                check(!closed) { "used after close" }
                if (cursor == 0L) cursor = handle.borrow { it.openCursor().toLong() }
                WindowAbi.fetch(cursor, rows.first, rowCount, columns.first, columnCount, maxChars)
            } ?: throw IllegalArgumentException("a window of $rowCount rows, $columnCount columns is too large")
        }

    /** One cell's whole value, for a page of its own. Null for the database's NULL. */
    public suspend fun cellText(
        row: Long,
        column: Int,
    ): String? =
        withContext(Dispatchers.Default) {
            translated { handle.borrow { it.cellText(row.toULong(), column.toUInt()) } }
        }

    /** The beginning of a value that may be too long to show whole. Null for the database's NULL. */
    public suspend fun cellTextHead(
        row: Long,
        column: Int,
        maxChars: Int,
    ): CellTextHead? =
        withContext(Dispatchers.Default) {
            translated { handle.borrow { it.cellTextHead(row.toULong(), column.toUInt(), maxChars.toUInt()) } }
        }

    /** Writes [columns] of [rows], in the order given, as text for the clipboard. A cell is never cut. */
    public suspend fun copy(
        rows: List<Int>,
        columns: List<Int>,
        format: GridCopyFormat,
    ): GridCopy =
        withContext(Dispatchers.Default) {
            translated { handle.borrow { it.copy(rows.map(Int::toULong), columns.map(Int::toUInt), format) } }
        }

    override fun close() {
        synchronized(reading) {
            if (closed) return
            closed = true
            if (cursor != 0L) WindowAbi.free(cursor)
        }
        handle.close()
    }
}
