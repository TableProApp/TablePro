package app.tablepro.model.connections

import app.tablepro.interop.Environment
import app.tablepro.interop.TableProException
import app.tablepro.model.files.FileException

public sealed interface ConnectionsUiState {
    public data object Loading : ConnectionsUiState

    public data class Loaded(
        /** Every connection, the one opened last first. */
        public val connections: List<ConnectionItem>,
        public val query: String = "",
        /** The ids picked for a command on several. */
        public val selected: Set<String> = emptySet(),
    ) : ConnectionsUiState {
        /** What the search leaves of [connections]. */
        public val shown: List<ConnectionItem> = connections.filter { it.matches(query) }

        public val isSelecting: Boolean get() = selected.isNotEmpty()
    }

    public data class Failed(
        public val error: TableProException,
    ) : ConnectionsUiState
}

public data class ConnectionItem(
    public val id: String,
    public val name: String,
    public val engineId: String,
    /** The engine's own name, or its id when this app does not open it. */
    public val engine: String,
    /** The server's host and port, or the file's name. */
    public val address: String,
    public val isFile: Boolean = false,
    public val database: String = "",
    public val username: String = "",
    public val sshHost: String? = null,
    public val environment: Environment = Environment.None,
    public val color: ConnectionColor? = null,
    public val isReadOnly: Boolean = false,
) {
    internal fun matches(query: String): Boolean =
        query.trim().split(' ').all { word ->
            listOfNotNull(name, engine, address, database, username, sshHost).any {
                it.contains(word, ignoreCase = true)
            }
        }
}

/** What came of a command on a connection. It stays until the screen says it was shown. */
public sealed interface CommandOutcome {
    /** [name] is the new connection's. It goes to the end of the list, where nobody may see it. */
    public data class Duplicated(
        public val name: String,
    ) : CommandOutcome

    public data class CopySaved(
        public val name: String,
    ) : CommandOutcome

    public data class SavedBack(
        public val name: String,
    ) : CommandOutcome

    /** The original was left half written, by a save that failed or by the app's end. */
    public data class OriginalUnfinished(
        public val connection: ConnectionItem,
        /** What went wrong just now. Null when it was the app that ended. */
        public val cause: FileException? = null,
    ) : CommandOutcome

    /** Another app changed the original since it was copied. Nothing was written. */
    public data class OriginalChanged(
        public val connection: ConnectionItem,
    ) : CommandOutcome

    /** [cause] is a `TableProException` or a `FileException`. */
    public data class Failed(
        public val command: ConnectionCommand,
        public val name: String,
        public val cause: Exception,
    ) : CommandOutcome
}

public enum class ConnectionCommand { Duplicate, Delete, SaveCopy, SaveBack }
