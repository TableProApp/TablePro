package app.tablepro.model.query

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import app.tablepro.ffi.EditorDraftInfo
import app.tablepro.interop.TableProCore
import app.tablepro.interop.TableProException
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
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import java.util.UUID
import kotlin.time.Duration.Companion.seconds

public data class QueriesUiState(
    public val content: QueriesContent = QueriesContent.Loading,
    /** The one that was just deleted, while it can still come back. */
    public val deleted: DeletedQuery? = null,
    public val question: DeleteQuestion? = null,
)

public sealed interface QueriesContent {
    public data object Loading : QueriesContent

    /** The one written last comes first. */
    public data class Loaded(
        public val queries: List<QueryItem>,
    ) : QueriesContent

    public data class Failed(
        public val error: TableProException,
    ) : QueriesContent
}

public data class QueryItem(
    public val id: String,
    /** How it begins, in one line. */
    public val title: String,
    public val editedAtMs: Long,
    public val isRunning: Boolean,
    public val transaction: TransactionState,
)

public data class DeletedQuery(
    public val id: String,
    public val text: String,
)

/** Deleting [id] would stop what it runs, or roll its transaction back. */
public data class DeleteQuestion(
    public val id: String,
    public val isRunning: Boolean,
)

/** The queries a person has open on one connection. */
@HiltViewModel(assistedFactory = QueriesViewModel.Factory::class)
@OptIn(ExperimentalCoroutinesApi::class)
public class QueriesViewModel
    @AssistedInject
    constructor(
        @Assisted private val connectionId: String,
        private val core: Deferred<TableProCore>,
        private val queries: QueryStore,
    ) : ViewModel() {
        private val attempts = MutableStateFlow(0)
        private val deleted = MutableStateFlow<DeletedQuery?>(null)
        private val question = MutableStateFlow<DeleteQuestion?>(null)

        public val uiState: StateFlow<QueriesUiState> =
            combine(attempts.flatMapLatest { read() }, deleted, question, ::QueriesUiState)
                .stateIn(viewModelScope, SharingStarted.WhileSubscribed(5.seconds), QueriesUiState())

        public fun retry(): Unit = attempts.update { it + 1 }

        /** The id of a query that is there as soon as something is typed in it. */
        public fun newId(): String = UUID.randomUUID().toString()

        /**
         * Deletes a query, or asks first when something would be lost with it that Undo can't bring back. Returns
         * whether it went without a question.
         */
        public fun delete(id: String): Boolean {
            val query = queries.query(QueryKey(connectionId, id))
            if (query.isUnfinished) {
                question.value = DeleteQuestion(id, isRunning = query.state.value.running != null)
                return false
            }
            deleteNow(id)
            return true
        }

        public fun confirmDelete() {
            question.value?.let { deleteNow(it.id) }
            question.value = null
        }

        public fun dismissQuestion() {
            question.value = null
        }

        public fun undoDelete() {
            val query = deleted.value ?: return
            deleted.value = null
            viewModelScope.launch {
                try {
                    queries.write(QueryKey(connectionId, query.id), query.text)
                } catch (_: TableProException) {
                    // The disk is full, so it stays offered.
                    deleted.value = query
                }
            }
        }

        public fun deletedShown() {
            deleted.value = null
        }

        private fun deleteNow(id: String) {
            viewModelScope.launch {
                try {
                    deleted.value = queries.delete(QueryKey(connectionId, id))?.let { DeletedQuery(id, it) }
                } catch (_: TableProException) {
                    // It stays in the list.
                }
            }
        }

        private fun read(): Flow<QueriesContent> =
            flow<QueriesContent> {
                val drafts = core.await().drafts.list(connectionId)
                emitAll(
                    combine(drafts, queries.states(connectionId)) { drafts, states ->
                        QueriesContent.Loaded(drafts.map { it.toItem(states[it.id]) })
                    },
                )
            }.catch { emit(QueriesContent.Failed(it as? TableProException ?: throw it)) }

        @AssistedFactory
        public interface Factory {
            public fun create(connectionId: String): QueriesViewModel
        }
    }

private fun EditorDraftInfo.toItem(state: QueryState?) =
    QueryItem(
        id = id,
        title = head.toOneLine(),
        editedAtMs = editedAtMs,
        isRunning = state?.running != null,
        transaction = state?.transaction ?: TransactionState.None,
    )
