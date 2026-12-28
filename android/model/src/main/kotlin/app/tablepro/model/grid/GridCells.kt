package app.tablepro.model.grid

import app.tablepro.ffi.ValueKind
import app.tablepro.interop.ResultWindow

internal const val BLOCK_ROWS = 32
internal const val BLOCK_COLUMNS = 16

/** What a cell shows. */
public sealed interface CellContent {
    /** The database's NULL. */
    public data object Null : CellContent

    /** The driver could not read the value. */
    public data object Unreadable : CellContent

    /** [isCut] when the value goes on after [text], which is one line with no control characters. */
    public data class Text(
        public val text: String,
        public val isCut: Boolean,
        public val kind: ValueKind,
    ) : CellContent
}

/** The cells read so far. It never changes: the next one takes its place. */
public class GridCells internal constructor(
    internal val blocks: Map<BlockPlace, ResultWindow>,
    private val columnBlocks: Int,
) {
    public fun row(row: Int): GridRow =
        GridRow(row, List(columnBlocks) { blocks[BlockPlace(row / BLOCK_ROWS, it)]?.takeIf { row in it.rows } })

    internal companion object {
        val Empty = GridCells(emptyMap(), columnBlocks = 0)
    }
}

/** One row's cells. Two of them are equal as long as nothing of the row was read again. */
public class GridRow internal constructor(
    public val row: Int,
    private val blocks: List<ResultWindow?>,
) {
    /** Null while the cell has not been read. */
    public fun cell(column: Int): CellContent? {
        val block = blocks.getOrNull(column / BLOCK_COLUMNS)?.takeIf { column in it.columns } ?: return null
        val row = row.toLong()
        val kind = block.kind(row, column)
        val text = block.text(row, column)
        return when {
            text == null -> CellContent.Null
            kind == ValueKind.UNDECODABLE -> CellContent.Unreadable
            else -> CellContent.Text(text, block.isTruncated(row, column), kind)
        }
    }

    override fun equals(other: Any?): Boolean = other is GridRow && other.row == row && other.blocks == blocks

    override fun hashCode(): Int = 31 * row + blocks.hashCode()
}

internal data class BlockPlace(
    val row: Int,
    val column: Int,
) {
    val rows: LongRange get() = (row.toLong() * BLOCK_ROWS).let { it until it + BLOCK_ROWS }
    val columns: IntRange get() = (column * BLOCK_COLUMNS).let { it until it + BLOCK_COLUMNS }
}

/** False when the rows it lacks may still come. */
internal val ResultWindow.isWhole: Boolean get() = rowCount == BLOCK_ROWS || isFinished

private operator fun LongRange.contains(row: Int) = row.toLong() in this
