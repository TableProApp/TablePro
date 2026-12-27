package app.tablepro.model.history

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import app.tablepro.ffi.HistoryEntryInfo
import app.tablepro.ffi.HistoryOutcomeTag
import app.tablepro.ffi.HistoryStatusTag
import app.tablepro.interop.TableProCore
import app.tablepro.interop.TableProException
import app.tablepro.model.query.QueryKey
import app.tablepro.model.query.QueryStore
import dagger.assisted.Assisted
import dagger.assisted.AssistedFactory
import dagger.assisted.AssistedInject
import dagger.hilt.android.lifecycle.HiltViewModel
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.WhileSubscribed
import kotlinx.coroutines.flow.catch
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.emitAll
import kotlinx.coroutines.flow.flatMapLatest
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.flow.mapLatest
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import java.time.Instant
import java.time.LocalDate
import java.time.ZoneId
import java.util.UUID
import kotlin.time.Duration
import kotlin.time.Duration.Companion.microseconds
import kotlin.time.Duration.Companion.seconds

public data class HistoryUiState(
    public val filter: HistoryFilter = HistoryFilter(),
    public val content: HistoryContent = HistoryContent.Loading,
    /** The query a statement was put in, until the screen has opened it. */
    public val opened: String? = null,
    /** Why the last change did not happen. */
    public val failure: TableProException? = null,
)

public data class HistoryFilter(
    public val text: String = "",
    public val onlyFailed: Boolean = false,
) {
    public val isEmpty: Boolean get() = text.isBlank() && !onlyFailed
}

public sealed interface HistoryContent {
    public data object Loading : HistoryContent

    public data class Loaded(
        /** The newest first. */
        public val days: List<HistoryDay>,
        public val hasMore: Boolean,
    ) : HistoryContent

    public data class Failed(
        public val error: TableProException,
    ) : HistoryContent
}

public data class HistoryDay(
    public val date: LocalDate,
    public val entries: List<HistoryItem>,
)

public data class HistoryItem(
    public val id: Long,
    public val sql: String,
    public val ranAtMs: Long,
    public val took: Duration?,
    public val rowsAffected: Long?,
    public val outcome: HistoryOutcomeTag,
)

/** What was run on one connection. Nothing here runs again. */
@HiltViewModel(assistedFactory = HistoryViewModel.Factory::class)
@OptIn(ExperimentalCoroutinesApi::class)
public class HistoryViewModel
    @AssistedInject
    constructor(
        @Assisted private val connectionId: String,
        private val core: Deferred<TableProCore>,
        private val queries: QueryStore,
    ) : ViewModel() {
        private val wanted = MutableStateFlow(Wanted())
        private val opened = MutableStateFlow<String?>(null)
        private val failure = MutableStateFlow<TableProException?>(null)

        public val uiState: StateFlow<HistoryUiState> =
            combine(wanted, wanted.flatMapLatest(::read), opened, failure) { wanted, content, opened, failure ->
                HistoryUiState(wanted.filter, content, opened, failure)
            }.stateIn(viewModelScope, SharingStarted.WhileSubscribed(5.seconds), HistoryUiState())

        public fun search(text: String): Unit = wanted.update { Wanted(it.filter.copy(text = text)) }

        public fun showOnlyFailed(onlyFailed: Boolean): Unit =
            wanted.update { Wanted(it.filter.copy(onlyFailed = onlyFailed)) }

        /** For the end of the list. */
        public fun loadMore() {
            val content = uiState.value.content as? HistoryContent.Loaded ?: return
            if (content.hasMore) {
                wanted.update {
                    it.copy(count = content.days.sumOf { day -> day.entries.size } + PAGE)
                }
            }
        }

        public fun retry(): Unit = wanted.update { it.copy(attempt = it.attempt + 1) }

        /** Puts [sql] in a query of its own. It does not run. */
        public fun open(sql: String): Unit =
            change {
                val id = UUID.randomUUID().toString()
                queries.write(QueryKey(connectionId, id), sql)
                opened.value = id
            }

        public fun openShown() {
            opened.value = null
        }

        public fun delete(id: Long): Unit = change { core.await().history.delete(id) }

        /** Deletes all of it, also what the filter leaves out. */
        public fun clear(): Unit = change { core.await().history.clear(connectionId) }

        public fun dismissFailure() {
            failure.value = null
        }

        private fun change(work: suspend () -> Unit) {
            viewModelScope.launch {
                try {
                    work()
                } catch (error: TableProException) {
                    failure.value = error
                }
            }
        }

        private fun read(wanted: Wanted): Flow<HistoryContent> =
            flow<HistoryContent> {
                emitAll(
                    core
                        .await()
                        .history.changes
                        .mapLatest { load(wanted) },
                )
            }.catch { emit(HistoryContent.Failed(it as? TableProException ?: throw it)) }

        private suspend fun load(wanted: Wanted): HistoryContent {
            val history = core.await().history
            val status = if (wanted.filter.onlyFailed) HistoryStatusTag.FAILED else HistoryStatusTag.ANY
            val entries = mutableListOf<HistoryEntryInfo>()
            var page = history.search(connectionId, wanted.filter.text, status, after = null, PAGE)
            entries += page.entries
            while (page.next != null && entries.size < wanted.count) {
                page = history.search(connectionId, wanted.filter.text, status, page.next, PAGE)
                entries += page.entries
            }
            val zone = ZoneId.systemDefault()
            val days =
                entries.map { it.toItem() }.groupBy { Instant.ofEpochMilli(it.ranAtMs).atZone(zone).toLocalDate() }
            return HistoryContent.Loaded(days.map { (date, entries) -> HistoryDay(date, entries) }, page.next != null)
        }

        private data class Wanted(
            val filter: HistoryFilter = HistoryFilter(),
            val count: Int = PAGE,
            val attempt: Int = 0,
        )

        @AssistedFactory
        public interface Factory {
            public fun create(connectionId: String): HistoryViewModel
        }

        private companion object {
            const val PAGE = 50
        }
    }

private fun HistoryEntryInfo.toItem() =
    HistoryItem(
        id = id,
        sql = sql,
        ranAtMs = executedAtMs,
        took = durationUs?.microseconds,
        rowsAffected = rowsAffected,
        outcome = outcome,
    )
