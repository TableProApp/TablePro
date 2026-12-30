package app.tablepro.interop

import app.tablepro.ffi.EditorDraftInfo
import app.tablepro.ffi.EditorDraftStore
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.update

/**
 * The text of every open query, a file each, grouped by connection. The calls take effect in the order they were made,
 * also one whose caller was cancelled meanwhile.
 */
public class EditorDrafts internal constructor(
    private val store: EditorDraftStore,
) {
    private val changes = MutableStateFlow(0)

    /** A connection's drafts now and after every change made through this class, the one written last first. */
    public fun list(connectionId: String): Flow<List<EditorDraftInfo>> =
        changes.map { coreCall { _ -> store.list(connectionId) } }

    /** Null where there is no draft. Text the core can't read fails with `storage.draft_not_utf8` and stays as it is. */
    public suspend fun read(
        connectionId: String,
        id: String,
    ): String? = coreCall { _ -> store.read(connectionId, id) }

    public suspend fun write(
        connectionId: String,
        id: String,
        text: String,
    ): Unit = change { store.write(connectionId, id, text) }

    /** Keeps what [read] could not under another name, so the draft can be written again. */
    public suspend fun moveAside(
        connectionId: String,
        id: String,
    ): String = change { store.moveAside(connectionId, id) }

    public suspend fun delete(
        connectionId: String,
        id: String,
    ): Unit = change { store.delete(connectionId, id) }

    /** For a connection the person deletes. */
    internal suspend fun deleteAll(connectionId: String): Unit = change { store.deleteScope(connectionId) }

    private suspend fun <T> change(write: suspend () -> T): T {
        try {
            return coreCall { _ -> write() }
        } finally {
            changes.update { it + 1 }
        }
    }
}
