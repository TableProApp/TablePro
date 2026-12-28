package app.tablepro.model.query

import app.tablepro.interop.ScriptRun
import app.tablepro.model.browse.RowSource
import app.tablepro.model.grid.GridModel
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.first
import java.util.concurrent.atomic.AtomicInteger

/** The rows of one result, for the grid and for the page of a single row. */
public class QueryRows internal constructor(
    public val grid: GridModel,
    internal val source: RowSource,
)

/** Every result of one [run]. The core lets go of the rows once this is closed and no page shows a row of them. */
internal class RunRows(
    private val run: ScriptRun,
    private val scope: CoroutineScope,
) : AutoCloseable {
    private val opened = mutableListOf<QueryRows>()

    // This object is one of the holders.
    private val holders = AtomicInteger(1)

    /** Returns when the first rows are read, so nothing blinks when they take the place of others. */
    suspend fun open(setIndex: Int): QueryRows? {
        val set = run.resultSet(setIndex) ?: return null
        val columnCount = set.columns().size
        holders.incrementAndGet()
        val rows = QueryRows(GridModel(set, columnCount, scope), RowSource(set, columnCount, ::letGo))
        opened += rows
        rows.grid.uiState.first { it.isLoaded }
        return rows
    }

    override fun close() {
        opened.forEach {
            it.grid.close()
            it.source.close()
        }
        letGo()
    }

    private fun letGo() {
        if (holders.decrementAndGet() == 0) run.close()
    }
}
