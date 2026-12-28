package app.tablepro.interop

import app.tablepro.ffi.ScriptRunEvent
import app.tablepro.ffi.ScriptRunSummary
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.flow.flowOn
import app.tablepro.ffi.ScriptRun as CoreScriptRun

/**
 * What the person ran, statement by statement. It says how each ended once it has, and its rows stay here. Closing it
 * stops it and lets go of the rows, so cancel who reads them first.
 */
public class ScriptRun internal constructor(
    run: CoreScriptRun,
    private val pending: PendingEvents,
) : AutoCloseable {
    private val handle = Handle(run)
    private val sets = mutableMapOf<Int, ResultSet>()

    /** One event per statement and one for the end, for one collector. It completes after `ScriptRunEvent.Finished`. */
    public val events: Flow<ScriptRunEvent> =
        flow {
            for (signal in pending.signals) {
                for (event in drain()) {
                    emit(event)
                    if (event is ScriptRunEvent.Finished) return@flow
                }
            }
        }.flowOn(Dispatchers.Default)

    /** Waits for the end. Cancelling the caller stops the run and still returns what it left behind. */
    public suspend fun outcome(): ScriptRunSummary = handle.borrow { run -> untilAnswered(::cancel) { run.outcome() } }

    /** Stops the statement on the server. The ones after it are not sent. */
    @Synchronized
    public fun cancel() {
        if (!handle.isClosed) handle.borrow { it.cancel() }
    }

    /** The rows `ScriptEntryInfo.ResultSet` announced, the same object each time. Null once the run is closed. */
    @Synchronized
    public fun resultSet(index: Int): ResultSet? {
        if (handle.isClosed) return null
        return sets.getOrPut(index) { handle.borrow { it.resultSet(index.toUInt()) }?.let(::ResultSet) ?: return null }
    }

    @Synchronized
    private fun drain(): List<ScriptRunEvent> = if (handle.isClosed) emptyList() else handle.borrow { it.drainEvents() }

    @Synchronized
    override fun close() {
        cancel()
        sets.values.forEach(ResultSet::close)
        handle.close()
        pending.signals.close()
    }
}
