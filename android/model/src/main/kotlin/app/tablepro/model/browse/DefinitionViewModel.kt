package app.tablepro.model.browse

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import app.tablepro.ffi.ObjectEntry
import app.tablepro.interop.DatabaseSession
import app.tablepro.interop.TableProException
import app.tablepro.model.session.SessionStore
import app.tablepro.model.session.reconnectIfLost
import app.tablepro.model.session.whenBack
import dagger.assisted.Assisted
import dagger.assisted.AssistedFactory
import dagger.assisted.AssistedInject
import dagger.hilt.android.lifecycle.HiltViewModel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

public sealed interface DefinitionUiState {
    public data object Loading : DefinitionUiState

    public data class Failed(
        public val error: TableProException,
    ) : DefinitionUiState

    public data class Loaded(
        /** Null when the server does not say, for lack of a right or because it keeps none. */
        public val sql: String?,
    ) : DefinitionUiState
}

/** The statement that makes a function, a trigger or anything else that has no rows. */
@HiltViewModel(assistedFactory = DefinitionViewModel.Factory::class)
public class DefinitionViewModel
    @AssistedInject
    constructor(
        @Assisted("connection") private val connectionId: String,
        @Assisted("database") private val database: String?,
        @Assisted private val entry: ObjectEntry,
        private val sessions: SessionStore<DatabaseSession>,
    ) : ViewModel() {
        private val hold = sessions.hold(connectionId, database)
        private val mutableUiState = MutableStateFlow<DefinitionUiState>(DefinitionUiState.Loading)
        public val uiState: StateFlow<DefinitionUiState> = mutableUiState.asStateFlow()
        private val reads = MutableStateFlow(0)

        init {
            viewModelScope.launch { reads.collectLatest { read() } }
            viewModelScope.launch {
                sessions.whenBack(connectionId, database) { if (uiState.value is DefinitionUiState.Failed) retry() }
            }
        }

        public fun retry() {
            sessions.reconnectIfLost(connectionId, database)
            reads.update { it + 1 }
        }

        override fun onCleared(): Unit = hold.close()

        private suspend fun read() {
            mutableUiState.value = DefinitionUiState.Loading
            mutableUiState.value =
                try {
                    DefinitionUiState.Loaded(sessions.connect(connectionId, database).definition(entry)?.sql)
                } catch (error: TableProException) {
                    DefinitionUiState.Failed(error)
                }
        }

        @AssistedFactory
        public interface Factory {
            public fun create(
                @Assisted("connection") connectionId: String,
                @Assisted("database") database: String?,
                entry: ObjectEntry,
            ): DefinitionViewModel
        }
    }
