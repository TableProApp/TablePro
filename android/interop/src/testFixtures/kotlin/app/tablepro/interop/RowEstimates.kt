package app.tablepro.interop

import app.tablepro.ffi.CancelToken
import app.tablepro.ffi.DataModelTag
import app.tablepro.ffi.RowEstimate
import app.tablepro.ffi.TableName
import app.tablepro.ffi.UniffiWithHandle
import kotlinx.coroutines.delay
import kotlinx.coroutines.withTimeout
import kotlin.time.Duration.Companion.seconds
import app.tablepro.ffi.DatabaseSession as CoreDatabaseSession

// The row estimates of a SQLite session, which a test can hold back.
public class RowEstimates {
    @Volatile
    public var beforeAnswer: suspend () -> Unit = {}

    @Volatile
    private var lastCall: CancelToken? = null

    // A call closes its token as it returns to its caller, which then goes on without a break. So a test on the
    // caller's thread sees what the caller did with the answer.
    public suspend fun waitForAnswer(): Unit =
        withTimeout(10.seconds) { while (lastCall?.uniffiIsDestroyed != true) delay(10) }

    // Takes the place of [session], on the same session of the core.
    public fun of(session: DatabaseSession): DatabaseSession {
        val held =
            session.handle.borrow { core ->
                object : CoreDatabaseSession(UniffiWithHandle, core.uniffiCloneHandle()) {
                    override suspend fun tableRowEstimate(
                        table: TableName,
                        cancel: CancelToken?,
                    ): RowEstimate {
                        lastCall = cancel
                        beforeAnswer()
                        return super.tableRowEstimate(table, cancel)
                    }
                }
            }
        session.handle.close()
        return DatabaseSession(held, DataModelTag.RELATIONAL)
    }
}
