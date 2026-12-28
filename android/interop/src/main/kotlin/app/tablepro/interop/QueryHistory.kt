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
import app.tablepro.ffi.DatabaseSession as CoreDatabaseSession

/** What was run on every connection. The core keeps out the statements that hold a password. */
public class QueryHistory internal constructor(
    private val open: suspend () -> QueryHistoryStore,
) {
    private val counter = MutableStateFlow(0)

    /** Moves with every change made through this class, which is when to search again. */
    public val changes: StateFlow<Int> = counter.asStateFlow()

    /** For what is about to run on [session], which may be closed by the time it ends. */
    public fun recorder(session: DatabaseSession): Recorder = Recorder(session.handle)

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

    /** Keeps the session it was made for until it is closed, so what a disconnect cut short is still written. */
    public inner class Recorder internal constructor(
        private val session: Handle<CoreDatabaseSession>,
    ) : AutoCloseable {
        private val borrowed = session.take()

        public suspend fun record(run: HistoryRun): Unit = change { it.record(borrowed, run) }

        /** Once, and nothing is written after it. */
        override fun close(): Unit = session.giveBack()
    }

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
