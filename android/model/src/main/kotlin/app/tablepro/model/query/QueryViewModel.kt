package app.tablepro.model.query

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import app.tablepro.ffi.ScriptPlanInfo
import app.tablepro.ffi.StatementSpan
import app.tablepro.interop.DatabaseSession
import app.tablepro.interop.SqlSyntax
import app.tablepro.interop.SyntaxTokens
import app.tablepro.interop.TableProCore
import app.tablepro.interop.TableProException
import app.tablepro.model.session.SessionState
import app.tablepro.model.session.SessionStore
import dagger.assisted.Assisted
import dagger.assisted.AssistedFactory
import dagger.assisted.AssistedInject
import dagger.hilt.android.lifecycle.HiltViewModel
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.async
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.WhileSubscribed
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlin.time.Duration.Companion.seconds

public data class QueryUiState(
    /** The one the connection was opened with. */
    public val database: String? = null,
    public val draft: DraftState = DraftState.Loading,
    public val query: QueryState = QueryState(),
    public val question: QueryQuestion? = null,
    /** What a run started here gave, until the screen has shown it. */
    public val arrived: QueryResults? = null,
)

public sealed interface QueryQuestion {
    /** Safe Mode wants a word before [statements] change [connection]. */
    public data class Confirm(
        public val connection: String,
        public val statements: List<String>,
        /** One of them drops or empties a table, or changes every row of it. */
        public val isDestructive: Boolean,
    ) : QueryQuestion

    /** Every statement writes, and [connection] only reads. */
    public data class ReadOnly(
        public val connection: String,
    ) : QueryQuestion

    /** There is only space and comments where the person wants to run. */
    public data object NoStatement : QueryQuestion
}

/** What the person wants to run, in the text as it is now. */
public sealed interface QueryRange {
    public data object Everything : QueryRange

    /** The selected text, or the statement the caret is in when nothing is selected. */
    public data class Selection(
        public val start: Int,
        public val end: Int,
    ) : QueryRange
}

/** The page where one query is written and run. */
@HiltViewModel(assistedFactory = QueryViewModel.Factory::class)
public class QueryViewModel
    @AssistedInject
    constructor(
        @Assisted private val key: QueryKey,
        private val core: Deferred<TableProCore>,
        private val sessions: SessionStore<DatabaseSession>,
        queries: QueryStore,
    ) : ViewModel() {
        private val query = queries.query(key)
        private val draft = query.draft
        private val asked = MutableStateFlow<Asked?>(null)
        private val arrived = MutableStateFlow<QueryResults?>(null)
        private var starting: Job? = null

        private val syntax =
            viewModelScope.async(start = CoroutineStart.LAZY) {
                try {
                    val library = core.await().library.snapshots
                    library
                        .first()
                        .connections
                        .find { it.id == key.connectionId }
                        ?.let { SqlSyntax(it.driverId) }
                } catch (_: TableProException) {
                    null
                }
            }

        public val uiState: StateFlow<QueryUiState> =
            combine(sessions.state(key.connectionId), draft.state, query.state, asked, arrived) {
                session,
                draft,
                query,
                asked,
                arrived,
                ->
                val connected = (session as? SessionState.Open)?.session
                QueryUiState(
                    database = connected?.database,
                    draft = draft,
                    query = query,
                    question = asked?.question,
                    arrived = arrived,
                )
            }.stateIn(viewModelScope, SharingStarted.WhileSubscribed(5.seconds), QueryUiState())

        init {
            viewModelScope.launch { draft.load() }
        }

        public fun textChanged(text: CharSequence): Unit = draft.change(text)

        /** For a screen that is about to go. */
        public fun saveDraft(): Unit = draft.save()

        /** Leaves a draft that can't be read as it is and starts with no text. */
        public fun startOver() {
            viewModelScope.launch { draft.startOver() }
        }

        /** The pieces of [text] that have a color. Null when the engine is not known. */
        public suspend fun tokens(text: CharSequence): SyntaxTokens? {
            val syntax = syntax.await() ?: return null
            return withContext(Dispatchers.Default) { syntax.tokens(text.toString()) }
        }

        /** What Run would send with the caret at [caret]. Null without a connection. */
        public suspend fun statementAt(
            text: CharSequence,
            caret: Int,
        ): StatementSpan? {
            val session = (sessions.state(key.connectionId).value as? SessionState.Open)?.session ?: return null
            return try {
                session.statementAt(text.toString(), caret)
            } catch (_: TableProException) {
                null
            }
        }

        /** Runs a part of [text], or asks first. [database] is the one picked in the window. */
        public fun run(
            text: CharSequence,
            range: QueryRange,
            database: String? = null,
        ) {
            if (starting?.isActive == true || query.state.value.running != null) return
            starting =
                viewModelScope.launch {
                    try {
                        prepare(text.toString(), range, database)
                    } catch (_: TableProException) {
                        // The connection went, and the workspace says so.
                    }
                }
        }

        /** The answer to [QueryQuestion.Confirm] is yes. */
        public fun confirm() {
            val waiting = asked.value ?: return
            asked.value = null
            waiting.run?.let(::start)
        }

        public fun dismissQuestion() {
            asked.value = null
        }

        public fun stop(): Unit = query.stop()

        public fun dismissFailure(): Unit = query.dismissFailure()

        public fun arrivalShown() {
            arrived.value = null
        }

        override fun onCleared(): Unit = draft.save()

        private suspend fun prepare(
            text: String,
            range: QueryRange,
            database: String?,
        ) {
            val session = sessions.connect(key.connectionId)
            val (start, end) =
                when {
                    range !is QueryRange.Selection -> {
                        0 to text.length
                    }

                    range.start != range.end -> {
                        minOf(range.start, range.end) to maxOf(range.start, range.end)
                    }

                    else -> {
                        val statement = session.statementAt(text, range.start) ?: return ask(QueryQuestion.NoStatement)
                        statement.start.toInt() to statement.end.toInt()
                    }
                }
            val sql = text.substring(start, end)
            val plan = session.plan(sql)
            val run = PlannedRun(plan, sql, start, database)
            when {
                plan.batches.isEmpty() -> ask(QueryQuestion.NoStatement)
                plan.batches.all { it.batch.refused } -> ask(QueryQuestion.ReadOnly(session.name))
                plan.confirm.isEmpty() -> start(run)
                else -> ask(QueryQuestion.Confirm(session.name, plan.confirm, plan.destructive), run)
            }
        }

        private fun ask(
            question: QueryQuestion,
            run: PlannedRun? = null,
        ) {
            asked.value = Asked(question, run)
        }

        private fun start(run: PlannedRun) {
            val running = query.run(run.plan, run.sql, run.offset, run.database) ?: return
            viewModelScope.launch {
                running.join()
                val state = query.state.value
                if (state.failure == null && state.lost == null) arrived.value = state.results
            }
        }

        private class PlannedRun(
            val plan: ScriptPlanInfo,
            val sql: String,
            val offset: Int,
            val database: String?,
        )

        private class Asked(
            val question: QueryQuestion,
            val run: PlannedRun?,
        )

        @AssistedFactory
        public interface Factory {
            public fun create(key: QueryKey): QueryViewModel
        }
    }
