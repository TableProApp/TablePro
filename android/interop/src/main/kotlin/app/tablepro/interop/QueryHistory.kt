package app.tablepro.interop

import app.tablepro.ffi.HistoryCursorArg
import app.tablepro.ffi.HistoryPageInfo
import app.tablepro.ffi.HistoryRun
import app.tablepro.ffi.HistoryStatusTag
import app.tablepro.ffi.QueryHistoryStore
import app.tablepro.ffi.historyPaneFilterDefault
import app.tablepro.ffi.historyPaneSearch
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update

/** What was run on every connection. The core keeps out the statements that hold a password. */
public class QueryHistory internal constructor(
    private val open: suspend () -> QueryHistoryStore,
) {
    private val counter = MutableStateFlow(0)

    /** Moves with every change made through this class, which is when to search again. */
    public val changes: StateFlow<Int> = counter.asStateFlow()

    public suspend fun record(
        session: DatabaseSession,
        run: HistoryRun,
    ): Unit = change { store -> session.handle.borrow { store.record(it, run) } }

    /**
     * What was typed on [connectionId], newest first, [limit] entries from [after]. Every word of [text] is in the
     * entry.
     */
    public suspend fun search(
        connectionId: String,
        text: String,
        status: HistoryStatusTag,
        after: HistoryCursorArg?,
        limit: Int,
    ): HistoryPageInfo =
        coreCall { _ -> open().use { it.search(filter(connectionId, text, status), after, limit.toUInt()) } }

    public suspend fun delete(id: Long): Unit = change { it.delete(listOf(id)) }

    /** Deletes what was typed on [connectionId]. */
    public suspend fun clear(connectionId: String): Unit =
        change { it.deleteMatching(filter(connectionId, text = "", HistoryStatusTag.ANY)) }

    private fun filter(
        connectionId: String,
        text: String,
        status: HistoryStatusTag,
    ) = historyPaneSearch(
        historyPaneFilterDefault(connectionId).copy(text = text, status = status),
        projectId = null,
        // Only a range of time reads the clock.
        nowMs = 0,
        startOfTodayMs = 0,
    )

    private suspend fun change(write: suspend (QueryHistoryStore) -> Unit) {
        try {
            coreCall { _ -> open().use { write(it) } }
        } finally {
            counter.update { it + 1 }
        }
    }
}
