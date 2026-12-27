package app.tablepro.model.connections

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import app.tablepro.ffi.ConnectionRecord
import app.tablepro.ffi.DriverInfo
import app.tablepro.ffi.EndpointInfo
import app.tablepro.interop.TableProCore
import app.tablepro.interop.TableProException
import dagger.hilt.android.lifecycle.HiltViewModel
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.WhileSubscribed
import kotlinx.coroutines.flow.catch
import kotlinx.coroutines.flow.emitAll
import kotlinx.coroutines.flow.flatMapLatest
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.flow.update
import javax.inject.Inject
import kotlin.time.Duration.Companion.seconds

public sealed interface ConnectionsUiState {
    public data object Loading : ConnectionsUiState

    public data class Loaded(
        public val connections: List<ConnectionItem>,
    ) : ConnectionsUiState

    public data class Failed(
        public val error: TableProException,
    ) : ConnectionsUiState
}

public data class ConnectionItem(
    public val id: String,
    public val name: String,
    /** The engine's own name, or its id when this app does not open it. */
    public val engine: String,
    /** The server's host and port, or the file's name. */
    public val address: String,
)

@HiltViewModel
@OptIn(ExperimentalCoroutinesApi::class)
public class ConnectionsViewModel
    @Inject
    constructor(
        private val core: Deferred<TableProCore>,
    ) : ViewModel() {
        private val attempts = MutableStateFlow(0)

        public val uiState: StateFlow<ConnectionsUiState> =
            attempts
                .flatMapLatest { read() }
                .stateIn(viewModelScope, SharingStarted.WhileSubscribed(5.seconds), ConnectionsUiState.Loading)

        public fun retry() {
            attempts.update { it + 1 }
        }

        private fun read(): Flow<ConnectionsUiState> =
            flow<ConnectionsUiState> {
                val core = core.await()
                val engines = core.engines.associateBy(DriverInfo::id)
                emitAll(
                    core.library.snapshots.map { snapshot ->
                        ConnectionsUiState.Loaded(snapshot.connections.map { it.toItem(engines[it.driverId]) })
                    },
                )
            }.catch { error ->
                emit(ConnectionsUiState.Failed(error as? TableProException ?: throw error))
            }
    }

private fun ConnectionRecord.toItem(engine: DriverInfo?) =
    ConnectionItem(
        id = id,
        name = name,
        engine = engine?.displayName ?: driverId,
        address = if (engine?.endpoint is EndpointInfo.File) database.substringAfterLast('/') else address(),
    )

private fun ConnectionRecord.address(): String {
    // An IPv6 address has colons of its own.
    val host = if (':' in host) "[$host]" else host
    return if (port == 0.toUShort()) host else "$host:$port"
}
