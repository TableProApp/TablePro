package app.tablepro.interop

import app.tablepro.ffi.ConnectionRecord
import app.tablepro.ffi.LibrarySnapshot
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.update
import app.tablepro.ffi.ConnectionLibrary as CoreConnectionLibrary

/** The saved connections. The core stores them, so nothing here keeps a copy. */
public class ConnectionLibrary internal constructor(
    private val library: CoreConnectionLibrary,
    private val drafts: EditorDrafts,
    private val history: QueryHistory,
    private val unproved: UnprovedAnswers,
) {
    private val writes = MutableStateFlow(0)

    /** The library now and after every change made through this class. */
    public val snapshots: Flow<LibrarySnapshot> = writes.map { coreCall { _ -> library.snapshot() } }

    /** The connections of [snapshots], each with the environment the person gave it. */
    public val connections: Flow<List<SavedConnection>> =
        writes.map {
            coreCall { _ -> library.libraryContents() }.connections.map {
                SavedConnection(it.connection, Environment.storedIn(it.details))
            }
        }

    /**
     * Adds [record], or replaces the one with its id. A secret left out of [secrets] stays as it is stored, and so does
     * the environment without [environment].
     */
    public suspend fun save(
        record: ConnectionRecord,
        secrets: TypedSecrets = TypedSecrets.None,
        environment: Environment? = null,
    ): ConnectionRecord =
        change {
            val saved = library.save(record, secrets.toCore())
            unproved.forget(saved.id)
            if (environment != null) setEnvironment(saved.id, environment)
            saved
        }

    /** Copies a connection with its secrets. */
    public suspend fun duplicate(
        id: String,
        name: String,
    ): ConnectionRecord = change { library.duplicate(id, name) }

    /** Deletes a connection with its secrets, the queries open on it and its history. */
    public suspend fun delete(id: String) {
        change { library.delete(id) }
        unproved.forget(id)
        drafts.deleteAll(id)
        history.clear(id)
    }

    public suspend fun setFavorite(
        id: String,
        favorite: Boolean,
    ): Unit = change { library.setFavorite(id, favorite) }

    internal suspend fun find(id: String): ConnectionRecord? =
        coreCall { _ -> library.libraryContents() }.connections.map { it.connection }.find { it.id == id }

    /** The core keeps when a connection was last opened, which it does not write through this class. */
    internal fun opened(): Unit = writes.update { it + 1 }

    private suspend fun setEnvironment(
        id: String,
        environment: Environment,
    ) {
        val details = library.connectionDetails(id)
        if (Environment.storedIn(details) != environment) {
            library.setConnectionDetails(id, environment.writtenTo(details))
        }
    }

    private suspend fun <T> change(write: suspend () -> T): T {
        try {
            return coreCall { _ -> write() }
        } finally {
            // A write that failed may have landed in part.
            writes.update { it + 1 }
        }
    }
}
