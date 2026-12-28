package app.tablepro.model.workspace

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import app.tablepro.interop.DatabaseSession
import app.tablepro.model.query.QueryStore
import app.tablepro.model.query.TransactionEnd
import app.tablepro.model.query.TransactionState
import app.tablepro.model.session.SessionState
import app.tablepro.model.session.SessionStore
import dagger.assisted.Assisted
import dagger.assisted.AssistedFactory
import dagger.assisted.AssistedInject
import dagger.hilt.android.lifecycle.HiltViewModel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch

public sealed interface DisconnectQuestion {
    /** A query runs, and it stops with the connection. */
    public data object Running : DisconnectQuestion

    /** [count] queries hold a transaction. */
    public data class Transactions(
        public val count: Int,
        public val canCommit: Boolean,
    ) : DisconnectQuestion

    /** A transaction did not end the way the person asked, so the connection is still there. */
    public data class NotEnded(
        public val end: TransactionEnd,
    ) : DisconnectQuestion
}

/** Closes a connection, and asks before that ends a transaction. */
@HiltViewModel(assistedFactory = DisconnectViewModel.Factory::class)
public class DisconnectViewModel
    @AssistedInject
    constructor(
        @Assisted private val connectionId: String,
        private val sessions: SessionStore<DatabaseSession>,
        private val queries: QueryStore,
    ) : ViewModel() {
        private val mutableQuestion = MutableStateFlow<DisconnectQuestion?>(null)
        public val question: StateFlow<DisconnectQuestion?> = mutableQuestion.asStateFlow()

        private val mutableIsDone = MutableStateFlow(false)

        /** The person closed the connection here, so there is nothing to stay for. */
        public val isDone: StateFlow<Boolean> = mutableIsDone.asStateFlow()

        public fun disconnect() {
            mutableQuestion.value = ask() ?: return disconnectNow()
        }

        /** The person said the running query may stop. */
        public fun disconnectNow() {
            mutableQuestion.value = null
            viewModelScope.launch { close() }
        }

        /** Ends every open transaction, then disconnects. */
        public fun endTransactions(commit: Boolean) {
            mutableQuestion.value = null
            viewModelScope.launch {
                for (query in queries.unfinished(connectionId)) {
                    when (val end = query.endTransaction(commit)) {
                        TransactionEnd.Done -> {
                            continue
                        }

                        is TransactionEnd.Refused, is TransactionEnd.Lost -> {
                            // Said here, so the query does not say it again.
                            query.dismissFailure()
                            mutableQuestion.value = DisconnectQuestion.NotEnded(end)
                        }

                        TransactionEnd.Unsure -> {
                            mutableQuestion.value = ask() ?: continue
                        }
                    }
                    return@launch
                }
                close()
            }
        }

        public fun dismiss() {
            mutableQuestion.value = null
        }

        private suspend fun close() {
            mutableIsDone.value = true
            sessions.disconnect(connectionId)
        }

        private fun ask(): DisconnectQuestion? {
            val states = queries.unfinished(connectionId).map { it.state.value }
            val session = (sessions.state(connectionId).value as? SessionState.Open)?.session
            return when {
                states.isEmpty() -> {
                    null
                }

                states.any { it.running != null } -> {
                    DisconnectQuestion.Running
                }

                else -> {
                    val canCommit =
                        states.all { it.transaction == TransactionState.Open } && session?.isReadOnly == false
                    DisconnectQuestion.Transactions(states.size, canCommit)
                }
            }
        }

        @AssistedFactory
        public interface Factory {
            public fun create(connectionId: String): DisconnectViewModel
        }
    }
