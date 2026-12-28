package app.tablepro.model.workspace

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import app.tablepro.ffi.ConnectionWarningTag
import app.tablepro.ffi.DriverInfo
import app.tablepro.ffi.ServerIdentity
import app.tablepro.ffi.SessionHealthTag
import app.tablepro.interop.DatabaseSession
import app.tablepro.interop.TableProCore
import app.tablepro.interop.TableProException
import app.tablepro.model.connections.ConnectionItem
import app.tablepro.model.connections.toItem
import app.tablepro.model.session.SessionState
import app.tablepro.model.session.SessionStore
import dagger.assisted.Assisted
import dagger.assisted.AssistedFactory
import dagger.assisted.AssistedInject
import dagger.hilt.android.lifecycle.HiltViewModel
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.WhileSubscribed
import kotlinx.coroutines.flow.catch
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.emitAll
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.launch
import kotlin.time.Duration.Companion.seconds

public data class WorkspaceUiState(
    /** As it is saved, once the library has been read. */
    public val connection: ConnectionItem? = null,
    public val status: WorkspaceStatus = WorkspaceStatus.Connecting,
    /** What to tell about the connection, while the person looks at it. */
    public val info: ConnectionInfo? = null,
)

/** What only an open connection knows about itself. */
public data class ConnectionInfo(
    public val server: ServerIdentity? = null,
    public val warnings: List<ConnectionWarningTag> = emptyList(),
)

public sealed interface WorkspaceStatus {
    public data object Connecting : WorkspaceStatus

    public data class Connected(
        public val health: SessionHealthTag,
    ) : WorkspaceStatus

    public data class Failed(
        public val error: TableProException,
    ) : WorkspaceStatus

    public data object Disconnected : WorkspaceStatus
}

/** One connection in a window. What Objects, Queries and History show goes through its session. */
@HiltViewModel(assistedFactory = WorkspaceViewModel.Factory::class)
public class WorkspaceViewModel
    @AssistedInject
    constructor(
        @Assisted private val connectionId: String,
        private val core: Deferred<TableProCore>,
        private val sessions: SessionStore<DatabaseSession>,
    ) : ViewModel() {
        private val info = MutableStateFlow<ConnectionInfo?>(null)

        public val uiState: StateFlow<WorkspaceUiState> =
            combine(connection(), sessions.state(connectionId), info) { connection, session, info ->
                WorkspaceUiState(connection, session.toStatus(), info)
            }.stateIn(viewModelScope, SharingStarted.WhileSubscribed(5.seconds), WorkspaceUiState())

        init {
            connect()
        }

        public fun connect() {
            viewModelScope.launch {
                try {
                    sessions.connect(connectionId)
                } catch (_: TableProException) {
                    // The state carries it to every window on the connection.
                }
            }
        }

        public fun showInfo() {
            val session = (sessions.state(connectionId).value as? SessionState.Open)?.session ?: return
            viewModelScope.launch {
                info.value =
                    try {
                        ConnectionInfo(session.server(), session.warnings())
                    } catch (_: TableProException) {
                        // It closed meanwhile. What is saved is still worth reading.
                        ConnectionInfo()
                    }
            }
        }

        public fun closeInfo() {
            info.value = null
        }

        /** Tries again after the core gave the connection up. */
        public fun reconnect(): Unit = sessions.reconnect(connectionId)

        /**
         * Drops the key the SSH server used to have, once the person said the new one is right, and connects again. The
         * core then asks about the new key like about any it does not know.
         */
        public fun forgetHostKey() {
            val state = sessions.state(connectionId).value
            val refusal =
                when (state) {
                    is SessionState.Failed -> state.error.info
                    is SessionState.Open -> (state.health as? SessionHealthTag.Failed)?.reason
                    else -> null
                }
            val hostKey = refusal?.hostKey ?: return
            viewModelScope.launch {
                try {
                    val core = core.await()
                    val connections =
                        core.library.snapshots
                            .first()
                            .connections
                    val record = connections.find { it.id == connectionId } ?: return@launch
                    core.sessions.forgetHostKey(record, hostKey)
                } catch (_: TableProException) {
                    // The key is still refused then, so connecting shows why again.
                }
                if (state is SessionState.Open) reconnect() else connect()
            }
        }

        private fun connection(): Flow<ConnectionItem?> =
            flow {
                emit(null)
                val core = core.await()
                val engines = core.engines.associateBy(DriverInfo::id)
                emitAll(
                    core.library.connections.map { saved ->
                        saved.find { it.record.id == connectionId }?.toItem(engines)
                    },
                )
            }.catch { if (it !is TableProException) throw it }

        @AssistedFactory
        public interface Factory {
            public fun create(connectionId: String): WorkspaceViewModel
        }
    }

private fun SessionState<DatabaseSession>.toStatus(): WorkspaceStatus =
    when (this) {
        SessionState.Closed -> {
            WorkspaceStatus.Disconnected
        }

        SessionState.Connecting -> {
            WorkspaceStatus.Connecting
        }

        is SessionState.Open -> {
            WorkspaceStatus.Connected(health)
        }

        is SessionState.Failed -> {
            // Whoever dismisses a question has decided not to connect.
            if (error.code ==
                TableProException.CANCELLED
            ) {
                WorkspaceStatus.Disconnected
            } else {
                WorkspaceStatus.Failed(error)
            }
        }
    }
