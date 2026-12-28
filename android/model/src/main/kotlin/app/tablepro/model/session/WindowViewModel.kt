package app.tablepro.model.session

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import app.tablepro.interop.DatabaseSession
import app.tablepro.interop.TableProException
import app.tablepro.model.prompts.PromptQueue
import app.tablepro.model.prompts.Question
import dagger.hilt.android.lifecycle.HiltViewModel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import javax.inject.Inject

/** One window. It holds the connections opened in it until it is closed for good, so going back to the list keeps them. */
@HiltViewModel
public class WindowViewModel
    @Inject
    constructor(
        private val sessions: SessionStore<DatabaseSession>,
        prompts: PromptQueue,
    ) : ViewModel() {
        private val holds = mutableMapOf<String, AutoCloseable>()
        private val owners = MutableStateFlow<Set<String>>(emptySet())

        /** What to ask in this window now. One at a time: the next one waits for its answer. */
        public val question: StateFlow<Question?> =
            combine(prompts.questions, owners) { waiting, owners -> waiting.find { it.owner in owners } }
                .stateIn(viewModelScope, SharingStarted.Eagerly, null)

        public fun hold(connectionId: String) {
            if (connectionId !in holds) holds[connectionId] = sessions.hold(connectionId)
            showQuestionsOf(connectionId)
        }

        /** This window started what [owner] does, so it is the one to ask. */
        public fun showQuestionsOf(owner: String): Unit = owners.update { it + owner }

        /** Closes the connection and opens it again, which takes up settings that were changed meanwhile. */
        public fun reopen(connectionId: String) {
            viewModelScope.launch {
                sessions.disconnect(connectionId)
                try {
                    sessions.connect(connectionId)
                } catch (_: TableProException) {
                    // Its workspace shows how the connection is, also when it failed.
                }
            }
        }

        override fun onCleared() {
            holds.values.forEach(AutoCloseable::close)
        }
    }
