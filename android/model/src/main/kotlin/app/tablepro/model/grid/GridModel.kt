package app.tablepro.model.grid

import app.tablepro.ffi.GridCopyFormat
import app.tablepro.ffi.ResultColumnInfo
import app.tablepro.ffi.ValueKind
import app.tablepro.interop.ResultSet
import app.tablepro.interop.ResultWindow
import app.tablepro.interop.TableProException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

public data class GridColumn(
    /** Its place in the result set. */
    public val index: Int,
    public val name: String,
    /** The type as the server spells it. Empty when the engine names none. */
    public val typeName: String,
    public val kind: ValueKind,
    /** The longest text among the first rows, which the column is made wide enough for. */
    public val sample: String,
)

public data class GridSort(
    /** The column's place in the result set. */
    public val column: Int,
    public val ascending: Boolean,
)

public data class GridUiState(
    /** False until the first rows were read, or until it is known that there are none. */
    public val isLoaded: Boolean = false,
    /** In the order shown: the key column first. */
    public val columns: List<GridColumn> = emptyList(),
    public val rowCount: Int = 0,
    /** False while rows may still come. */
    public val isFinished: Boolean = false,
    public val cells: GridCells = GridCells.Empty,
)

public sealed interface GridCopied {
    /** [rows] is null when it is one cell's value. */
    public data class Text(
        public val text: String,
        public val rows: Int?,
    ) : GridCopied

    /** More than Android passes from one app to another. */
    public data object TooLarge : GridCopied

    public data class Failed(
        public val error: TableProException,
    ) : GridCopied
}

/**
 * The rows of one [ResultSet] for a grid or a list of cards, read in blocks off the main thread. It knows nothing of
 * where the rows came from, so a table and a query's result use the same one.
 *
 * The owner makes one per result set, with a [scope] that ends no later than the rows do:
 * 1. It calls [refresh] when the set grew or its columns were resolved, as the run's events say.
 * 2. It waits for [GridUiState.isLoaded] before it takes an earlier grid off the screen, so nothing blinks.
 * 3. It calls [close] before it closes the run the rows came from.
 *
 * [columnCount] leaves out columns after it, which only address a row. [keyColumn] is shown first and stays in place
 * while the others scroll. The selection is by place in the result set, so it lasts exactly as long as the rows.
 */
public class GridModel(
    private val rows: ResultSet,
    private val columnCount: Int,
    scope: CoroutineScope,
    public val keyColumn: Int? = null,
) : AutoCloseable {
    private val mutableUiState = MutableStateFlow(GridUiState())
    public val uiState: StateFlow<GridUiState> = mutableUiState.asStateFlow()

    private val mutableSelection = MutableStateFlow(GridSelection())
    public val selection: StateFlow<GridSelection> = mutableSelection.asStateFlow()

    private val wanted = MutableStateFlow(Wanted())
    private val reading = scope.launch(Dispatchers.Default) { read() }

    /**
     * Says which cells are on the screen, [columns] by their place in the result set. What is around them is read too,
     * so a scroll finds it there, and so is the key column.
     */
    public fun show(
        rows: IntRange,
        columns: IntRange,
    ) {
        if (rows.isEmpty() || columns.isEmpty()) return
        wanted.update { it.copy(rows = rows.inBlocks(BLOCK_ROWS), columns = columns.inBlocks(BLOCK_COLUMNS)) }
    }

    /** The result set has more rows than before, or knows its columns better. */
    public fun refresh(): Unit = wanted.update { it.copy(revision = it.revision + 1) }

    public fun select(change: (GridSelection) -> GridSelection): Unit = mutableSelection.update(change)

    /** The picked rows in [format], or the current cell's whole value when no row is picked. Null when there is neither. */
    public suspend fun copy(format: GridCopyFormat = GridCopyFormat.TSV): GridCopied? {
        val selection = selection.value
        return if (selection.isSelecting) {
            copyRows(selection.rows.sorted(), format)
        } else {
            selection.current?.let { copyCell(it) }
        }
    }

    public suspend fun copyCell(cell: GridCell): GridCopied =
        copied { GridCopied.Text(rows.cellText(cell.row.toLong(), cell.column).orEmpty(), rows = null) }

    public suspend fun copyRows(
        places: List<Int>,
        format: GridCopyFormat,
    ): GridCopied =
        copied {
            GridCopied.Text(rows.copy(places, uiState.value.columns.map(GridColumn::index), format).text, places.size)
        }

    override fun close(): Unit = reading.cancel()

    private inline fun copied(copy: () -> GridCopied.Text): GridCopied =
        try {
            copy().let { if (it.text.length > MAX_COPIED_CHARS) GridCopied.TooLarge else it }
        } catch (error: TableProException) {
            GridCopied.Failed(error)
        }

    private suspend fun read() {
        val cache = BlockCache()
        var revision = -1
        try {
            wanted.collectLatest { wanted ->
                if (wanted.revision != revision) {
                    readShape(cache)
                    revision = wanted.revision
                }
                for (place in wanted.places(blocksOf(uiState.value.rowCount, BLOCK_ROWS))) {
                    if (cache.isWhole(place)) continue
                    cache[place] = window(place)
                    publish(cache)
                }
            }
        } catch (error: IllegalStateException) {
            // The owner may close the rows while the last read is on its way.
            currentCoroutineContext().ensureActive()
            throw error
        }
    }

    /** The rows there are now, with the first ones, which the column widths come from. */
    private suspend fun readShape(cache: BlockCache) {
        val first = List(columnBlocks) { BlockPlace(0, it) }
        first.filterNot(cache::isWhole).forEach { cache[it] = window(it) }
        val end = rows.window(0L..0L, 0..0, maxChars = 0)
        val known = uiState.value.columns.associate { it.index to it.sample }
        val samples = first.flatMap { cache[it].samples() }
        val columns =
            rows.columns().take(columnCount).mapIndexed { index, column ->
                // A column keeps the width it was first given while more rows come.
                column.toGridColumn(index, known[index]?.ifEmpty { null } ?: samples.getOrElse(index) { "" })
            }
        mutableUiState.value =
            GridUiState(
                isLoaded = end.totalRows > 0 || end.isFinished,
                columns = columns.sortedByDescending { it.index == keyColumn },
                rowCount = Math.toIntExact(end.totalRows),
                isFinished = end.isFinished,
                cells = cache.toCells(columnBlocks),
            )
    }

    private suspend fun window(place: BlockPlace): ResultWindow {
        val columns = place.columns.first..minOf(place.columns.last, columnCount - 1)
        return rows.window(place.rows, columns, MAX_CELL_CHARS)
    }

    private fun publish(cache: BlockCache) = mutableUiState.update { it.copy(cells = cache.toCells(columnBlocks)) }

    private val columnBlocks get() = blocksOf(columnCount, BLOCK_COLUMNS)

    /** What is on the screen first, then one block around it. */
    private fun Wanted.places(rowBlocks: Int): List<BlockPlace> {
        val key = listOfNotNull(keyColumn?.div(BLOCK_COLUMNS))
        val shown = places(rows, key + columns, rowBlocks)
        val around = places(rows.first - 1..rows.last + 1, key + (columns.first - 1..columns.last + 1), rowBlocks)
        return (shown + around).distinct()
    }

    private fun places(
        rows: IntRange,
        columns: List<Int>,
        rowBlocks: Int,
    ) = rows.intersect(0 until rowBlocks).flatMap { row ->
        columns.filter { it in 0 until columnBlocks }.map { column -> BlockPlace(row, column) }
    }

    private data class Wanted(
        val rows: IntRange = 0..0,
        val columns: IntRange = 0..0,
        val revision: Int = 0,
    )

    private companion object {
        /** Past what the widest column can show. */
        const val MAX_CELL_CHARS = 128

        /** Two bytes each. A transaction between apps carries 1 MB, and others use the same room. */
        const val MAX_COPIED_CHARS = 250_000
    }
}

/** The blocks read last. The first rows stay, for the widths of a set that is still growing. */
private class BlockCache {
    private val blocks = LinkedHashMap<BlockPlace, ResultWindow>(0, 0.75f, true)

    operator fun get(place: BlockPlace): ResultWindow = blocks.getValue(place)

    operator fun set(
        place: BlockPlace,
        block: ResultWindow,
    ) {
        blocks[place] = block
        if (blocks.size > MAX_BLOCKS) blocks.keys.firstOrNull { it.row != 0 }?.let(blocks::remove)
    }

    fun isWhole(place: BlockPlace) = blocks[place]?.isWhole == true

    fun toCells(columnBlocks: Int) = GridCells(blocks.toMap(), columnBlocks)

    private companion object {
        const val MAX_BLOCKS = 128
    }
}

private fun ResultWindow.samples(): List<String> =
    columns.map { column -> rows.map { row -> text(row, column).orEmpty() }.maxByOrNull(String::length).orEmpty() }

private fun ResultColumnInfo.toGridColumn(
    index: Int,
    sample: String,
) = GridColumn(index, name, typeName, valueKind, sample)

private fun IntRange.inBlocks(size: Int) = first.coerceAtLeast(0) / size..last.coerceAtLeast(0) / size

private fun blocksOf(
    count: Int,
    size: Int,
) = (count + size - 1) / size
