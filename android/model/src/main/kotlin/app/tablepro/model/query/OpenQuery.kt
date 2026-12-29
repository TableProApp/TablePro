package app.tablepro.model.query

import app.tablepro.ffi.DataModelTag
import app.tablepro.ffi.ErrorInfo
import app.tablepro.ffi.HistoryRun
import app.tablepro.ffi.HistoryRunDetails
import app.tablepro.ffi.HistorySourceTag
import app.tablepro.ffi.RunSettings
import app.tablepro.ffi.ScriptPlanInfo
import app.tablepro.ffi.ScriptRunEvent
import app.tablepro.ffi.SessionLoss
import app.tablepro.interop.DatabaseSession
import app.tablepro.interop.QueryEditor
import app.tablepro.interop.QueryHistory
import app.tablepro.interop.ScriptRun
import app.tablepro.interop.TableProCore
import app.tablepro.interop.TableProException
import app.tablepro.model.history.RunOutcome
import app.tablepro.model.history.toCore
import app.tablepro.model.session.SessionState
import app.tablepro.model.session.SessionStore
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.Job
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.async
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import kotlin.time.TimeSource

/**
 * One query of a connection: its own line to the server, what runs on it and what came back. It belongs to the process,
 * so a run goes on when the screen that started it is gone. It never runs anything by itself.
 */
public class OpenQuery internal constructor(
    public val key: QueryKey,
    private val process: CoroutineScope,
    private val core: Deferred<TableProCore>,
    private val sessions: SessionStore<DatabaseSession>,
) {
    internal val draft = QueryDraft(key, core, process)
    private val mutableState = MutableStateFlow(QueryState())
    public val state: StateFlow<QueryState> = mutableState.asStateFlow()

    // Whoever has the turn may touch the line and the rows.
    private val turn = Mutex()
    private var line: Line? = null
    private var shown: RunRows? = null
    private var runs = 0

    // Under the lock of this object, so Stop reaches a run at any moment.
    private var work: Job? = null
    private var script: ScriptRun? = null

    // Of the connection, when the run began.
    private var disconnects = 0

    private val watcher =
        process.launch {
            sessions.state(key.connectionId).collect { session ->
                stopIfDisconnected()
                turn.withLock { follow(session) }
            }
        }

    /**
     * Sends [plan], whose text starts at [offset] in the query. [database] is where a query begins that has no line to
     * the server yet, and null the one its connection was saved with. Null when something runs already.
     */
    public fun run(
        plan: ScriptPlanInfo,
        sql: String,
        offset: Int,
        database: String? = null,
    ): Job? =
        start {
            try {
                perform(plan, offset, database, ::show) { ended, history ->
                    try {
                        history.record(ended.toHistory(sql))
                    } catch (_: TableProException) {
                        // The run stands, whether or not the history could keep it.
                    }
                }
            } catch (error: TableProException) {
                mutableState.update { it.copy(failure = error) }
            }
        }

    /** Stops what runs. What came back before stays. */
    @Synchronized
    public fun stop() {
        if (work?.isActive != true) return
        mutableState.update { it.copy(running = it.running?.copy(isStopping = true)) }
        script?.cancel() ?: work?.cancel()
    }

    /**
     * Commits or rolls back the open transaction, because the person said so. The results stay. [QueryState.notEnded]
     * keeps what went wrong, for the person may have left the page by then.
     */
    public suspend fun endTransaction(commit: Boolean): TransactionEnd {
        val ending =
            start {
                val end =
                    try {
                        val session = sessions.connect(key.connectionId, since = disconnects)
                        val engine = core.await().engines.find { it.id == session.driverId }
                        val plan = session.plan(endTransactionSql(engine?.dataModel, commit))
                        perform(plan, 0, null, { _, _ -> }) { ended, _ -> ended.results.transactionEnd(commit) }
                            ?: TransactionEnd.Unsure
                    } catch (error: TableProException) {
                        if (error.isCancelled) TransactionEnd.Unsure else TransactionEnd.Refused(error.info)
                    }
                if (end is TransactionEnd.Refused || end is TransactionEnd.Lost) {
                    mutableState.update { it.copy(notEnded = end) }
                }
                end
            } ?: return TransactionEnd.Unsure
        return try {
            ending.await()
        } catch (_: CancellationException) {
            currentCoroutineContext().ensureActive()
            TransactionEnd.Unsure
        }
    }

    /** Clears what [QueryState.lost], [QueryState.failure] and [QueryState.notEnded] said. */
    public fun dismissFailure(): Unit = mutableState.update { it.copy(lost = null, failure = null, notEnded = null) }

    /** Stops what runs and gives up the line, which rolls back an open transaction. */
    internal suspend fun close(): Unit =
        withContext(NonCancellable) {
            watcher.cancel()
            stop()
            synchronized(this@OpenQuery) { work }?.join()
            turn.withLock {
                hangUp()
                letGoOfRows()
            }
        }

    private fun <T> start(run: suspend () -> T): Deferred<T>? =
        synchronized(this) {
            if (work?.isActive == true) return null
            val progress = QueryProgress(TimeSource.Monotonic.markNow())
            mutableState.update { it.copy(running = progress, failure = null, lost = null, notEnded = null) }
            script = null
            disconnects = sessions.disconnects(key.connectionId)
            process
                .async(start = CoroutineStart.LAZY) { turn.withLock { run() } }
                .also { job ->
                    work = job
                    // Also when it was stopped before it began.
                    job.invokeOnCompletion { ended(job) }
                    job.start()
                }
        }

    @Synchronized
    private fun ended(job: Job) {
        // The next one may have started already.
        if (work !== job) return
        script = null
        mutableState.update { it.copy(running = null) }
    }

    /** Null when the line was lost and the person has to hear of it first. */
    private suspend fun <T> perform(
        plan: ScriptPlanInfo,
        offset: Int,
        database: String?,
        progress: (RunRows, QueryResults) -> Unit,
        ended: suspend (EndedRun, QueryHistory.Recorder) -> T,
    ): T? =
        // The connection stays open until this ends, also when the last window goes.
        sessions.hold(key.connectionId).use {
            val session = sessions.connect(key.connectionId, since = disconnects)
            val line = line(session, database) ?: return null
            val ranIn = line.editor.database ?: session.database
            val startedAtMs = System.currentTimeMillis()
            // Taken before the run, since a disconnect closes the session while it goes on.
            core.await().history.recorder(session).use { history ->
                currentCoroutineContext().ensureActive()
                val run =
                    synchronized(this) {
                        work?.ensureActive()
                        line.editor.run(plan, Settings).also { script = it }
                    }
                stopIfDisconnected()
                withContext(NonCancellable) {
                    val rows = RunRows(run, process)
                    val reader = ScriptReader(rows, plan, offset, ++runs)
                    try {
                        run.events.collect { event ->
                            when (event) {
                                is ScriptRunEvent.Batch -> reader.read(event)
                                is ScriptRunEvent.Finished -> finish(line, event).also { reader.finish() }
                            }
                            progress(rows, reader.results)
                        }
                    } finally {
                        if (shown !== rows) rows.close()
                    }
                    ended(EndedRun(ranIn, startedAtMs, reader.results), history)
                }
            }
        }

    private suspend fun line(
        session: DatabaseSession,
        database: String?,
    ): Line? {
        line?.let { line ->
            if (line.session === session && line.editor.loss() == null) return line
            lose(line)
            if (state.value.lost != null) return null
        }
        return Line(session, session.openEditor(database)).also { opened ->
            line = opened
            opened.lossWatch =
                process.launch {
                    try {
                        opened.editor.waitForLoss()
                    } catch (_: CancellationException) {
                        return@launch
                    } catch (_: TableProException) {
                        return@launch
                    }
                    turn.withLock {
                        if (line === opened && opened.editor.loss() != null) {
                            opened.lossWatch = null
                            lose(opened)
                        }
                    }
                }
        }
    }

    private suspend fun finish(
        line: Line,
        end: ScriptRunEvent.Finished,
    ) {
        if (end.lost) {
            if (end.lossTold) hangUp() else lose(line)
        } else {
            val database = line.editor.database
            mutableState.update { it.copy(transaction = end.transaction.toState(it.transaction), database = database) }
        }
    }

    /** The rows of the run before go once the new ones took their place. */
    private fun show(
        rows: RunRows,
        results: QueryResults,
    ) {
        mutableState.update { it.copy(results = results) }
        if (shown !== rows) {
            shown?.close()
            shown = rows
        }
    }

    /** The core lets a statement go on after its session was closed. */
    @Synchronized
    private fun stopIfDisconnected() {
        if (script != null && sessions.disconnects(key.connectionId) != disconnects) stop()
    }

    private suspend fun follow(session: SessionState<DatabaseSession>) {
        if (session is SessionState.Closed) {
            hangUp()
            letGoOfRows()
            return
        }
        val line = line ?: return
        if ((session as? SessionState.Open)?.session !== line.session || line.editor.loss() != null) lose(line)
    }

    /** The line went without anybody asking. What it held is told once. */
    private suspend fun lose(line: Line) {
        val loss = line.editor.loss() ?: SessionLoss(state.value.transaction != TransactionState.None, emptyList())
        hangUp()
        if (loss.inTransaction || loss.kinds.isNotEmpty()) mutableState.update { it.copy(lost = loss) }
    }

    private suspend fun hangUp() {
        val line = line ?: return
        this.line = null
        line.lossWatch?.cancel()
        mutableState.update { it.copy(transaction = TransactionState.None, database = null) }
        try {
            line.editor.close()
        } catch (_: TableProException) {
            // The server is gone already, and there is nothing to do about it.
        }
    }

    private fun letGoOfRows() {
        mutableState.update { it.copy(results = null) }
        shown?.close()
        shown = null
    }

    private class Line(
        val session: DatabaseSession,
        val editor: QueryEditor,
        var lossWatch: Job? = null,
    )

    private class EndedRun(
        val database: String?,
        val startedAtMs: Long,
        val results: QueryResults,
    ) {
        fun toHistory(sql: String) =
            HistoryRun(
                sql = sql,
                executedAtMs = startedAtMs,
                durationUs = results.elapsed.inWholeMicroseconds,
                rowsAffected = results.rowsAffected,
                outcome = outcome().toCore(),
                details =
                    HistoryRunDetails(
                        database = database,
                        schema = null,
                        source = HistorySourceTag.EDITOR,
                        statementType = null,
                        firstRowUs = null,
                        serverUs = null,
                        fingerprint = null,
                    ),
            )

        private fun outcome(): RunOutcome =
            when (val failure = results.failure) {
                is QueryEntry.Failed -> {
                    if (failure.isUnknown) {
                        RunOutcome.Unknown
                    } else {
                        RunOutcome.Failed(failure.error.server?.message ?: failure.error.message)
                    }
                }

                null -> {
                    if (results.isStopped) RunOutcome.Stopped else RunOutcome.Succeeded
                }

                else -> {
                    RunOutcome.TimedOut
                }
            }
    }

    private companion object {
        /** The rows stay in memory until the next run, so a phone keeps fewer bytes of them than the core would. */
        val Settings = RunSettings(rowLimit = null, timeoutMs = null, byteLimit = 32uL * 1024uL * 1024uL)
    }
}

public sealed interface TransactionEnd {
    public data object Done : TransactionEnd

    public data class Refused(
        public val error: ErrorInfo,
    ) : TransactionEnd

    /** The connection went instead, and the transaction with it unless the server had committed it by then. */
    public data class Lost(
        /** The server never answered the commit. */
        public val isUnknown: Boolean,
    ) : TransactionEnd

    /** It was stopped, or the connection went before it. [QueryState] says how the transaction stands. */
    public data object Unsure : TransactionEnd
}

internal fun QueryResults.transactionEnd(commit: Boolean): TransactionEnd =
    when (val failure = failure) {
        null -> {
            if (isStopped) TransactionEnd.Unsure else TransactionEnd.Done
        }

        is QueryEntry.Failed -> {
            when {
                failure.lost == null -> TransactionEnd.Refused(failure.error)

                commit -> TransactionEnd.Lost(failure.isUnknown)

                // A server rolls back what a connection leaves open, which is what was asked for.
                else -> TransactionEnd.Done
            }
        }

        else -> {
            TransactionEnd.Unsure
        }
    }

/** Redis has no COMMIT: what it queued since MULTI runs with EXEC. */
private fun endTransactionSql(
    model: DataModelTag?,
    commit: Boolean,
) = when {
    model == DataModelTag.KEY_VALUE -> if (commit) "EXEC" else "DISCARD"
    commit -> "COMMIT"
    else -> "ROLLBACK"
}
