package app.tablepro.interop

import app.tablepro.ffi.RunEvent
import app.tablepro.ffi.RunListener
import app.tablepro.ffi.RunOutcome
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.flow.flowOn
import app.tablepro.ffi.QueryRun as CoreQueryRun

/** A statement sent to the server. Closing it stops it and lets go of its rows, so its owner closes it once. */
public class QueryRun internal constructor(
    private val run: CoreQueryRun,
    private val pending: PendingEvents,
) : AutoCloseable {
    private val sets = mutableMapOf<Int, ResultSet>()
    private var closed = false

    /**
     * What happens in the run, in order, for one collector. It completes after `RunEvent.Finished`. Rows that arrive
     * while the collector is busy come as one event.
     */
    public val events: Flow<RunEvent> =
        flow {
            for (signal in pending.signals) {
                for (event in drain()) {
                    emit(event)
                    if (event is RunEvent.Finished) return@flow
                }
            }
        }.flowOn(Dispatchers.Default)

    /**
     * Waits for the end. A statement the server refused is `RunOutcome.Failed`, not an exception. Cancelling the
     * caller stops the statement and still returns how it ended.
     */
    public suspend fun outcome(): RunOutcome = untilAnswered(run::cancel) { run.outcome() }

    /** Stops the statement. [outcome] says whether it had already ended. */
    public fun cancel(): Unit = run.cancel()

    /** The set `RunEvent.ResultSetStarted` announced, the same object each time. Null for one the run does not have. */
    @Synchronized
    public fun resultSet(index: Int): ResultSet? =
        sets[index] ?: run.resultSet(index.toUInt())?.let(::ResultSet)?.also { sets[index] = it }

    // A collector may still be on its way here when the run's owner closes it.
    @Synchronized
    private fun drain(): List<RunEvent> = if (closed) emptyList() else run.drainEvents()

    @Synchronized
    override fun close() {
        if (closed) return
        closed = true
        run.cancel()
        sets.values.forEach(ResultSet::close)
        run.close()
        pending.signals.close()
    }
}

/** Passes the core's "events are waiting" on. It is called on the core's own threads, which it never holds up. */
internal class PendingEvents : RunListener {
    val signals = Channel<Unit>(Channel.CONFLATED)

    override fun eventsPending() {
        signals.trySend(Unit)
    }
}
