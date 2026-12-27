package app.tablepro.model.connections.form

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import app.tablepro.ffi.EndpointInfo
import app.tablepro.interop.TableProCore
import app.tablepro.interop.TableProException
import dagger.hilt.android.lifecycle.HiltViewModel
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.catch
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.flow.stateIn
import javax.inject.Inject

public data class EngineChoice(
    public val id: String,
    public val name: String,
    public val isFile: Boolean,
)

/** The engines a new connection can have. */
@HiltViewModel
public class EngineChoiceViewModel
    @Inject
    constructor(
        core: Deferred<TableProCore>,
    ) : ViewModel() {
        public val engines: StateFlow<List<EngineChoice>> =
            flow { emit(choices(core.await())) }
                // The list of connections says why the core did not start, and nobody gets here without it.
                .catch { if (it !is TableProException) throw it }
                .stateIn(viewModelScope, SharingStarted.Eagerly, emptyList())

        private fun choices(core: TableProCore) =
            core.engines
                .filter { it.id in PROVEN }
                .map { EngineChoice(it.id, it.displayName, it.endpoint is EndpointInfo.File) }

        private companion object {
            // The core has more engines. One is offered once its form was tried against a real server.
            val PROVEN = setOf("postgres", "sqlite")
        }
    }
