package app.tablepro.interop

import app.tablepro.ffi.ValueKind

/**
 * The cells of a result set that a screen shows, copied out of the core. It never changes, so any thread may read it.
 * [totalRows] is from the same moment as the cells. Rows and columns are the result set's, not the window's.
 */
public class ResultWindow internal constructor(
    public val firstRow: Long,
    public val totalRows: Long,
    public val rowCount: Int,
    public val firstColumn: Int,
    public val columnCount: Int,
    public val isFinished: Boolean,
    private val kinds: ByteArray,
    private val nulls: ByteArray,
    private val truncated: ByteArray,
    private val raw: LongArray,
    private val offsets: IntArray,
    private val text: ByteArray,
) {
    public val rows: LongRange get() = firstRow until firstRow + rowCount
    public val columns: IntRange get() = firstColumn until firstColumn + columnCount

    /** Null for the database's NULL. */
    public fun text(
        row: Long,
        column: Int,
    ): String? {
        val cell = cell(row, column)
        if (nulls.isSet(cell)) return null
        return String(text, offsets[cell], offsets[cell + 1] - offsets[cell], Charsets.UTF_8)
    }

    /** Whether [text] was cut at the characters asked for. */
    public fun isTruncated(
        row: Long,
        column: Int,
    ): Boolean = truncated.isSet(cell(row, column))

    public fun kind(
        row: Long,
        column: Int,
    ): ValueKind = ValueKind.entries[kinds[cell(row, column)].toInt()]

    /** What [kind] says the number means. */
    public fun raw(
        row: Long,
        column: Int,
    ): Long = raw[cell(row, column)]

    private fun cell(
        row: Long,
        column: Int,
    ): Int {
        if (row !in rows || column !in columns) {
            throw IndexOutOfBoundsException("row $row, column $column is outside rows $rows, columns $columns")
        }
        return (column - firstColumn) * rowCount + (row - firstRow).toInt()
    }
}

private fun ByteArray.isSet(bit: Int): Boolean = this[bit shr 3].toInt() shr (bit and 7) and 1 == 1
