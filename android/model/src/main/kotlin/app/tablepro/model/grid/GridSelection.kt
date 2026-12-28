package app.tablepro.model.grid

/** A cell by its place in the result set, whatever order the columns are shown in. */
public data class GridCell(
    public val row: Int,
    public val column: Int,
)

public enum class GridMove { Up, Down, Start, End, RowStart, RowEnd, PageUp, PageDown, Top, Bottom }

/**
 * Where a person is in a grid, and the rows they picked. Moving leaves the picked rows alone, as in a mail list, and
 * a drag or Shift picks every row from where it began.
 */
public data class GridSelection(
    public val current: GridCell? = null,
    public val rows: Set<Int> = emptySet(),
    private val anchor: Int? = null,
    private val before: Set<Int> = emptySet(),
    /** The person asked to pick rows and has not picked one yet, or let go of them all. */
    private val isStarted: Boolean = false,
) {
    public val isSelecting: Boolean get() = isStarted || rows.isNotEmpty()

    /** Begins to pick rows, for who can't or would not press long. It goes on until [clear]. */
    public fun start(): GridSelection = copy(isStarted = true)

    public fun moveTo(cell: GridCell?): GridSelection = copy(current = cell, anchor = null)

    /** Picks [row] or lets go of it. A following [extendTo] starts here. */
    public fun toggle(row: Int): GridSelection {
        val rows = if (row in rows) rows - row else rows + row
        return copy(current = current.atRow(row), rows = rows, anchor = row, before = rows)
    }

    public fun extendTo(row: Int): GridSelection {
        val from = anchor ?: current?.row ?: row
        val before = if (anchor == null) rows else before
        return copy(
            current = current.atRow(row),
            rows = before + (minOf(from, row)..maxOf(from, row)),
            anchor = from,
            before = before,
        )
    }

    public fun selectAll(rowCount: Int): GridSelection =
        copy(rows = (0 until rowCount).toSet(), anchor = null, before = emptySet())

    public fun clear(): GridSelection = GridSelection(current)

    private fun GridCell?.atRow(row: Int) = this?.copy(row = row)
}

/** Where [move] leads from this cell. [columns] are in the order shown, and [page] is how many rows fit the screen. */
public fun GridCell?.moved(
    move: GridMove,
    columns: List<Int>,
    rowCount: Int,
    page: Int,
): GridCell? {
    if (columns.isEmpty() || rowCount == 0) return null
    if (this == null) return GridCell(0, columns.first())
    val place = columns.indexOf(column).coerceAtLeast(0)
    val last = rowCount - 1
    return when (move) {
        GridMove.Up -> copy(row = row - 1)
        GridMove.Down -> copy(row = row + 1)
        GridMove.PageUp -> copy(row = row - page)
        GridMove.PageDown -> copy(row = row + page)
        GridMove.Top -> copy(row = 0)
        GridMove.Bottom -> copy(row = last)
        GridMove.Start -> copy(column = columns[(place - 1).coerceAtLeast(0)])
        GridMove.End -> copy(column = columns[(place + 1).coerceAtMost(columns.lastIndex)])
        GridMove.RowStart -> copy(column = columns.first())
        GridMove.RowEnd -> copy(column = columns.last())
    }.let { it.copy(row = it.row.coerceIn(0, last)) }
}
