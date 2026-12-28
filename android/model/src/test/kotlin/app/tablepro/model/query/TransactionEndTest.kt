package app.tablepro.model.query

import app.tablepro.ffi.SessionLoss
import app.tablepro.interop.TableProException
import org.junit.Assert.assertEquals
import org.junit.Test

class TransactionEndTest {
    private val statement = QueryStatement("COMMIT", 0)
    private val error = TableProException.cancelled().info

    @Test
    fun `a commit whose answer never came may have been done`() {
        assertEquals(TransactionEnd.Lost(isUnknown = true), lost(isUnknown = true).transactionEnd(commit = true))
        assertEquals(TransactionEnd.Lost(isUnknown = false), lost(isUnknown = false).transactionEnd(commit = true))
    }

    @Test
    fun `a rollback is done when the connection goes`() {
        assertEquals(TransactionEnd.Done, lost(isUnknown = false).transactionEnd(commit = false))
    }

    @Test
    fun `a server that says no leaves the transaction where it was`() {
        val refused = results(QueryEntry.Failed(statement, error, place = null, lost = null))

        assertEquals(TransactionEnd.Refused(error), refused.transactionEnd(commit = true))
    }

    @Test
    fun `one that was stopped is not called committed`() {
        assertEquals(TransactionEnd.Unsure, results(QueryEntry.Stopped(statement)).transactionEnd(commit = true))
        assertEquals(TransactionEnd.Done, results(QueryEntry.Done(statement, null)).transactionEnd(commit = true))
    }

    private fun lost(isUnknown: Boolean): QueryResults {
        val held = SessionLoss(inTransaction = true, kinds = emptyList())
        return results(QueryEntry.Failed(statement, error, place = null, held, isUnknown))
    }

    private fun results(entry: QueryEntry) =
        QueryResults(run = 1, listOf(statement), listOf(entry), ended = 1, isFinished = true)
}
