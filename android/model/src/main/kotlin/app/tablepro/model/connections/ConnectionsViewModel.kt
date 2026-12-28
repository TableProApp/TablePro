package app.tablepro.model.connections

import androidx.lifecycle.SavedStateHandle
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import app.tablepro.ffi.ConnectionRecord
import app.tablepro.ffi.DriverInfo
import app.tablepro.ffi.EndpointInfo
import app.tablepro.ffi.SafeModeTag
import app.tablepro.ffi.safeModeEnforced
import app.tablepro.interop.DatabaseSession
import app.tablepro.interop.SavedConnection
import app.tablepro.interop.TableProCore
import app.tablepro.interop.TableProException
import app.tablepro.model.files.AppFiles
import app.tablepro.model.files.DatabaseCopies
import app.tablepro.model.files.FileException
import app.tablepro.model.files.removeUnused
import app.tablepro.model.session.SessionStore
import dagger.hilt.android.lifecycle.HiltViewModel
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.WhileSubscribed
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.catch
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.emitAll
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.flatMapLatest
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import java.io.IOException
import javax.inject.Inject
import kotlin.time.Duration.Companion.seconds

/** The saved connections of one window, for the list and for the pane beside it. */
@HiltViewModel
@OptIn(ExperimentalCoroutinesApi::class)
public class ConnectionsViewModel
    @Inject
    constructor(
        private val savedState: SavedStateHandle,
        private val core: Deferred<TableProCore>,
        private val sessions: SessionStore<DatabaseSession>,
        private val files: AppFiles,
        private val copies: DatabaseCopies,
        private val process: CoroutineScope,
    ) : ViewModel() {
        private val attempts = MutableStateFlow(0)
        private val query = savedState.getStateFlow(QUERY, "")
        private val selected = savedState.getStateFlow(SELECTED, emptyList<String>())
        private val running = MutableStateFlow<ConnectionCommand?>(null)
        private val finished = MutableStateFlow<CommandOutcome?>(null)

        public val uiState: StateFlow<ConnectionsUiState> =
            attempts
                .flatMapLatest { read() }
                .stateIn(viewModelScope, SharingStarted.WhileSubscribed(5.seconds), ConnectionsUiState.Loading)

        /** A command that takes a while, since it writes a whole file. */
        public val command: StateFlow<ConnectionCommand?> = running.asStateFlow()

        public val outcome: StateFlow<CommandOutcome?> = finished.asStateFlow()

        init {
            process.launch { checkFiles() }
        }

        public fun retry() {
            attempts.update { it + 1 }
        }

        public fun search(text: String) {
            savedState[QUERY] = text
        }

        public fun toggleSelected(id: String) {
            savedState[SELECTED] = if (id in selected.value) selected.value - id else selected.value + id
        }

        public fun clearSelection() {
            savedState[SELECTED] = emptyList<String>()
        }

        /** Copies the connection with its passwords, as [name] or the next free one. */
        public fun duplicate(
            connection: ConnectionItem,
            name: String,
        ): Unit =
            run(ConnectionCommand.Duplicate, connection.name) {
                val library = core.await().library
                val taken = library.connections.first().map { it.record.name }
                CommandOutcome.Duplicated(library.duplicate(connection.id, freeName(name, taken)).name)
            }

        /** Closes the connections and deletes them, with their passwords and the files the app kept for them. */
        public fun delete(connections: List<ConnectionItem>) {
            clearSelection()
            connections.forEach { connection ->
                run(ConnectionCommand.Delete, connection.name) {
                    val library = core.await().library
                    val saved = library.connections.first().find { it.record.id == connection.id }
                    sessions.disconnect(connection.id)
                    library.delete(connection.id)
                    saved?.let { files.removeUnused(it.record, library) }
                    null
                }
            }
        }

        /** Writes the connection's database file to the document [uri]. */
        public fun saveCopy(
            id: String,
            name: String,
            uri: String,
        ): Unit =
            run(ConnectionCommand.SaveCopy, name) {
                copies.saveCopy(id, uri)
                CommandOutcome.CopySaved(name)
            }

        /** Writes the database file over the one it was copied from. [replaceChanged] does it even if that one changed. */
        public fun saveBack(
            connection: ConnectionItem,
            replaceChanged: Boolean = false,
        ): Unit =
            run(ConnectionCommand.SaveBack, connection.name) {
                try {
                    if (copies.saveBack(connection.id, connection.database, replaceChanged)) {
                        CommandOutcome.SavedBack(connection.name)
                    } else {
                        CommandOutcome.OriginalChanged(connection)
                    }
                } catch (error: FileException) {
                    if (error.isPartial) CommandOutcome.OriginalUnfinished(connection, error) else throw error
                }
            }

        /** Whether there is a document to save back to, which the app may write. */
        public suspend fun canSaveBack(connection: ConnectionItem): Boolean =
            connection.isFile && files.origin(connection.database)?.isWritable == true

        public fun outcomeShown() {
            finished.value = null
        }

        /** Looks for what the app left behind when it ended in the middle of writing a file. */
        private suspend fun checkFiles() {
            try {
                copies.discardUnended()
                val core = core.await()
                val engines = core.engines.associateBy(DriverInfo::id)
                core.library.connections
                    .first()
                    .map { it.toItem(engines) }
                    .find { it.isFile && copies.isOriginalUnfinished(it.id, it.database) }
                    ?.let { finished.compareAndSet(null, CommandOutcome.OriginalUnfinished(it)) }
            } catch (_: TableProException) {
                // The list reads the same connections and says why it can't.
            } catch (_: IOException) {
                // The files can't be read now, and the next start looks again.
            }
        }

        /** Starts a command that ends in the process's own time, so closing the window does not leave half a file. */
        private fun run(
            command: ConnectionCommand,
            name: String,
            work: suspend () -> CommandOutcome?,
        ) {
            process.launch {
                if (command in SLOW) running.value = command
                val outcome =
                    try {
                        work()
                    } catch (error: TableProException) {
                        // Dismissing the question for a password is an answer, not a failure.
                        val isDismissed = error.code == TableProException.CANCELLED
                        CommandOutcome.Failed(command, name, error).takeUnless { isDismissed }
                    } catch (error: IOException) {
                        CommandOutcome.Failed(command, name, error)
                    } finally {
                        if (command in SLOW) running.value = null
                    }
                if (outcome != null) finished.value = outcome
            }
        }

        private fun read(): Flow<ConnectionsUiState> =
            flow<ConnectionsUiState> {
                val core = core.await()
                val engines = core.engines.associateBy(DriverInfo::id)
                val connections =
                    core.library.connections.map { saved -> saved.byLastOpened().map { it.toItem(engines) } }
                emitAll(
                    combine(connections, query, selected) { items, query, selected ->
                        val ids = items.mapTo(mutableSetOf(), ConnectionItem::id)
                        ConnectionsUiState.Loaded(items, query, selected.filterTo(mutableSetOf()) { it in ids })
                    },
                )
            }.catch { error ->
                emit(ConnectionsUiState.Failed(error as? TableProException ?: throw error))
            }

        private companion object {
            const val QUERY = "query"
            const val SELECTED = "selected"
            val SLOW = setOf(ConnectionCommand.SaveCopy, ConnectionCommand.SaveBack)
        }
    }

// The sort is stable, so connections never opened keep the core's order.
private fun List<SavedConnection>.byLastOpened() = sortedByDescending { it.record.lastOpenedMs ?: Long.MIN_VALUE }

internal fun SavedConnection.toItem(engines: Map<String, DriverInfo>): ConnectionItem {
    val engine = engines[record.driverId]
    val isFile = engine?.endpoint is EndpointInfo.File
    return ConnectionItem(
        id = record.id,
        name = record.name,
        engineId = record.driverId,
        engine = engine?.displayName ?: record.driverId,
        address = if (isFile) record.database.substringAfterLast('/') else record.address(),
        isFile = isFile,
        database = record.database,
        username = record.username,
        sshHost = record.ssh?.takeIf { it.enabled != false }?.host,
        environment = environment,
        color = ConnectionColor.of(record.color),
        isReadOnly = safeModeEnforced(record.safeMode) == SafeModeTag.READ_ONLY,
    )
}

private fun ConnectionRecord.address(): String {
    // An IPv6 address has colons of its own.
    val host = if (':' in host) "[$host]" else host
    return if (port == 0.toUShort()) host else "$host:$port"
}

/** [name], or "[name] 2" and so on where a connection already has it. */
internal fun freeName(
    name: String,
    taken: Collection<String>,
): String = generateSequence(1) { it + 1 }.map { if (it == 1) name else "$name $it" }.first { it !in taken }
