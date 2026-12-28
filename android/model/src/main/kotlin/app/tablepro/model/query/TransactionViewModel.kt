package app.tablepro.model.query

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import app.tablepro.interop.DatabaseSession
import app.tablepro.model.session.SessionState
import app.tablepro.model.session.SessionStore
import dagger.assisted.Assisted
import dagger.assisted.AssistedFactory
import dagger.assisted.AssistedInject
import dagger.hilt.android.lifecycle.HiltViewModel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.WhileSubscribed
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.launch
import kotlin.time.Duration.Companion.seconds

public data class TransactionUiState(
    public val transaction: TransactionState = TransactionState.None,
    /** Not after a failure, and not on a connection that only reads. */
    public val canCommit: Boolean = false,
    /** Something runs, so it can't end now. */
    public val isBusy: Boolean = false,
    /** Whether it was committed, until the screen has said so. */
    public val ended: Boolean? = null,
    /** Why it did not end the way the person asked: [TransactionEnd.Refused] or [TransactionEnd.Lost]. */
    public val failure: TransactionEnd? = null,
)

/** The open transaction of one query. */
@HiltViewModel(assistedFactory = TransactionViewModel.Factory::class)
public class TransactionViewModel
    @AssistedInject
    constructor(
        @Assisted key: QueryKey,
        sessions: SessionStore<DatabaseSession>,
        queries: QueryStore,
    ) : ViewModel() {
        private val query = queries.query(key)
        private val ended = MutableStateFlow<Boolean?>(null)
        private val failure = MutableStateFlow<TransactionEnd?>(null)

        public val uiState: StateFlow<TransactionUiState> =
            combine(query.state, sessions.state(key.connectionId), ended, failure) { query, session, ended, failure ->
                val isReadOnly = (session as? SessionState.Open)?.session?.isReadOnly == true
                TransactionUiState(
                    transaction = query.transaction,
                    canCommit = query.transaction == TransactionState.Open && !isReadOnly,
                    isBusy = query.running != null,
                    ended = ended,
                    failure = failure,
                )
            }.stateIn(viewModelScope, SharingStarted.WhileSubscribed(5.seconds), TransactionUiState())

        public fun end(commit: Boolean) {
            viewModelScope.launch {
                when (val end = query.endTransaction(commit)) {
                    TransactionEnd.Done -> ended.value = commit

                    is TransactionEnd.Refused, is TransactionEnd.Lost -> failure.value = end

                    // The bar stays or goes with the transaction.
                    TransactionEnd.Unsure -> Unit
                }
            }
        }

        public fun endShown() {
            ended.value = null
        }

        public fun dismissFailure() {
            failure.value = null
        }

        @AssistedFactory
        public interface Factory {
            public fun create(key: QueryKey): TransactionViewModel
        }
    }
