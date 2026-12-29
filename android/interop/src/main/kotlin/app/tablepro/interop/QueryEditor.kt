package app.tablepro.interop

import app.tablepro.ffi.RunSettings
import app.tablepro.ffi.ScriptPlanInfo
import app.tablepro.ffi.SessionLoss
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.withContext
import app.tablepro.ffi.QueryEditor as CoreQueryEditor

/** A connection of its own for statements, so a transaction and a session's settings last between them. */
public class QueryEditor internal constructor(
    editor: CoreQueryEditor,
) {
    private val handle = Handle(editor, TableProException::cancelled)

    /** The database the next statement runs in, which follows a typed USE. */
    public val database: String?
        get() =
            try {
                handle.borrow { it.database() }
            } catch (_: TableProException) {
                null
            }

    /** Sends [sql] and returns at once. */
    public fun run(
        sql: String,
        settings: RunSettings = RunSettings(rowLimit = null, timeoutMs = null, byteLimit = null),
    ): QueryRun =
        handle.borrow { borrowed ->
            val pending = PendingEvents()
            QueryRun(borrowed.run(sql, settings, pending), pending)
        }

    /** Sends the statements of [plan] one after another, without those Safe Mode refused, and returns at once. */
    public fun run(
        plan: ScriptPlanInfo,
        settings: RunSettings = RunSettings(rowLimit = null, timeoutMs = null, byteLimit = null),
    ): ScriptRun =
        handle.borrow { borrowed ->
            val pending = PendingEvents()
            val batches = plan.batches.map { it.batch }
            ScriptRun(borrowed.runScript(batches, plan.policy, settings, pending), pending)
        }

    /** What went with its connection. Null while it is there. A lost one never comes back, so open another editor. */
    public fun loss(): SessionLoss? =
        try {
            handle.borrow { it.loss() }
        } catch (_: TableProException) {
            null
        }

    /** Waits until its connection is lost while open. Cancelled once the editor closes or the call is cancelled. */
    public suspend fun waitForLoss(): SessionLoss = handle.borrow { borrowed -> coreCall { borrowed.waitForLoss(it) } }

    /** Ends its connection, which rolls an open transaction back. */
    public suspend fun close(): Unit =
        withContext(NonCancellable) {
            if (handle.isClosed) return@withContext
            try {
                handle.borrow { borrowed ->
                    handle.close()
                    coreCall { _ -> borrowed.shutDown() }
                }
            } catch (_: TableProException) {
                // Another caller closed the editor first.
            }
        }
}
