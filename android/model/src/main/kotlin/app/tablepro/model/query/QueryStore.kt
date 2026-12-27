package app.tablepro.model.query

import app.tablepro.interop.DatabaseSession
import app.tablepro.interop.TableProCore
import app.tablepro.model.session.SessionState
import app.tablepro.model.session.SessionStore
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.flatMapLatest
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.update

/** A query by the connection it belongs to and the id of its draft. */
public data class QueryKey(
    public val connectionId: String,
    public val id: String,
)

/** The queries this process has touched. Every window asks here, so two of them on one query see the same run. */
@OptIn(ExperimentalCoroutinesApi::class)
public class QueryStore(
    private val process: CoroutineScope,
    private val core: Deferred<TableProCore>,
    private val sessions: SessionStore<DatabaseSession>,
) {
    private val queries = MutableStateFlow(emptyMap<QueryKey, OpenQuery>())

    /** The ones with something running, as that changes. */
    public val running: Flow<List<OpenQuery>> =
        queries
            .flatMapLatest { queries ->
                if (queries.isEmpty()) return@flatMapLatest flowOf(emptyList())
                combine(queries.values.map { query -> query.state.map { query.takeIf { _ -> it.running != null } } }) {
                    it.filterNotNull()
                }
            }.distinctUntilChanged()

    public val hasRunning: Boolean get() = queries.value.values.any { it.state.value.running != null }

    @Synchronized
    public fun query(key: QueryKey): OpenQuery {
        queries.value[key]?.let { return it }
        return OpenQuery(key, process, core, sessions).also { query -> queries.update { it + (key to query) } }
    }

    /** Where each query of a connection stands, by its id. One that was not opened since the app started is left out. */
    public fun states(connectionId: String): Flow<Map<String, QueryState>> =
        queries
            .map { queries -> queries.values.filter { it.key.connectionId == connectionId } }
            .distinctUntilChanged()
            .flatMapLatest { queries ->
                if (queries.isEmpty()) return@flatMapLatest flowOf(emptyMap())
                combine(queries.map { query -> query.state.map { query.key.id to it } }) { it.toMap() }
            }

    /** The connection's name, while it is open. */
    public fun connectionName(connectionId: String): String? =
        (sessions.state(connectionId).value as? SessionState.Open)?.session?.name

    /** What would be cut short if the connection went now. */
    public fun unfinished(connectionId: String): List<OpenQuery> =
        queries.value.values.filter { it.key.connectionId == connectionId && it.isUnfinished }

    /**
     * Deletes a query the person is done with and returns the text it had. An open transaction is rolled back, so ask
     * first.
     */
    public suspend fun delete(key: QueryKey): String? {
        val query = query(key)
        query.close()
        return query.draft.delete().also { queries.update { it - key } }
    }

    /** Writes a query nobody has open: one from the history, or one that was just deleted. */
    public suspend fun write(
        key: QueryKey,
        text: String,
    ): Unit = core.await().drafts.write(key.connectionId, key.id, text)
}

/** It runs, or it holds a transaction. */
public val OpenQuery.isUnfinished: Boolean
    get() = state.value.let { it.running != null || it.transaction != TransactionState.None }
