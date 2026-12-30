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
    public val database: String? get() = handle.borrow { it.database() }

    /** Sends [sql] and returns at once. */
    public fun run(
        sql: String,
        settings: RunSettings = RunSettings(rowLimit = null, timeoutMs = null, byteLimit = null),
    ): QueryRun =
        handle.borrow { editor ->
            val pending = PendingEvents()
            QueryRun(editor.run(sql, settings, pending), pending)
        }

    /** Sends the statements of [plan] one after another, without those Safe Mode refused, and returns at once. */
    public fun run(
        plan: ScriptPlanInfo,
        settings: RunSettings = RunSettings(rowLimit = null, timeoutMs = null, byteLimit = null),
    ): ScriptRun =
        handle.borrow { editor ->
            val pending = PendingEvents()
            val batches = plan.batches.map { it.batch }
            ScriptRun(editor.runScript(batches, plan.policy, settings, pending), pending)
        }

    /** What went with its connection. Null while it is there. A lost one never comes back, so open another editor. */
    public fun loss(): SessionLoss? = handle.borrow { it.loss() }

    /**
     * Waits until its driver finds the idle connection lost, which few of them watch for. It throws `TableProException`
     * with the code `cancelled` once the editor is closed.
     */
    public suspend fun waitForLoss(): SessionLoss =
        handle.borrow { editor -> coreCall { cancel -> editor.waitForLoss(cancel) } }

    /** Ends its connection, which rolls an open transaction back. */
    public suspend fun close(): Unit =
        withContext(NonCancellable) {
            if (handle.isClosed) return@withContext
            handle.borrow { editor ->
                handle.close()
                coreCall { _ -> editor.shutDown() }
            }
        }
}
