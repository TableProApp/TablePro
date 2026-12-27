package app.tablepro.interop

import app.tablepro.ffi.RunSettings
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.withContext
import app.tablepro.ffi.QueryEditor as CoreQueryEditor

/** A connection of its own for statements, so a transaction and a session's settings last between them. */
public class QueryEditor internal constructor(
    private val editor: CoreQueryEditor,
) {
    /** The database the next statement runs in, which follows a typed USE. */
    public val database: String? get() = editor.database()

    /** Sends [sql] and returns at once. */
    public fun run(
        sql: String,
        settings: RunSettings = RunSettings(rowLimit = null, timeoutMs = null, byteLimit = null),
    ): QueryRun {
        val pending = PendingEvents()
        return QueryRun(editor.run(sql, settings, pending), pending)
    }

    /** Ends its connection, which rolls an open transaction back. */
    public suspend fun close(): Unit =
        withContext(NonCancellable) {
            editor.use { coreCall { _ -> it.shutDown() } }
        }
}
