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
) {
    private val writes = MutableStateFlow(0)

    /** The library now and after every change made through this class. */
    public val snapshots: Flow<LibrarySnapshot> = writes.map { coreCall { _ -> library.snapshot() } }

    /** Adds [record], or replaces the one with its id. A secret left out of [secrets] stays as it is stored. */
    public suspend fun save(
        record: ConnectionRecord,
        secrets: TypedSecrets = TypedSecrets.None,
    ): ConnectionRecord = change { library.save(record, secrets.toCore()) }

    /** Copies a connection with its secrets. */
    public suspend fun duplicate(
        id: String,
        name: String,
    ): ConnectionRecord = change { library.duplicate(id, name) }

    /** Deletes a connection with its secrets and the queries open on it. */
    public suspend fun delete(id: String) {
        change { library.delete(id) }
        drafts.deleteAll(id)
    }

    public suspend fun setFavorite(
        id: String,
        favorite: Boolean,
    ): Unit = change { library.setFavorite(id, favorite) }

    private suspend fun <T> change(write: suspend () -> T): T {
        try {
            return coreCall { _ -> write() }
        } finally {
            // A write that failed may have landed in part.
            writes.update { it + 1 }
        }
    }
}
