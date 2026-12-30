package app.tablepro.model.browse

import app.tablepro.ffi.ColumnSort
import app.tablepro.ffi.TableName
import app.tablepro.model.grid.GridSort

/** A table or a view of a saved connection. */
public data class TableAddress(
    public val connectionId: String,
    /** The database its session is on. Null for the one the connection was saved with. */
    public val database: String?,
    public val schema: String?,
    public val name: String,
) {
    internal val table get() = TableName(schema, name)
}

/** Which rows of a table a page has. */
public data class PageView(
    public val offset: Long = 0,
    public val size: Int = SIZES[1],
    public val sort: GridSort? = null,
) {
    /** Counted from 1. */
    public val number: Long get() = offset / size + 1

    internal val columnSort get() = sort?.let { ColumnSort(it.column.toUInt(), it.ascending) }

    public companion object {
        public val SIZES: List<Int> = listOf(50, 100, 500, 1000)
    }
}
