package app.tablepro.model.query

import app.tablepro.model.MainDispatcherRule
import app.tablepro.model.browse.end
import app.tablepro.model.session.SessionState
import app.tablepro.model.workspace.DisconnectQuestion
import app.tablepro.model.workspace.DisconnectViewModel
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test

class TransactionViewModelTest {
    @get:Rule
    val main = MainDispatcherRule()

    @get:Rule
    val shop = Shop()

    @Test
    fun `the bar follows the transaction and says how it ended`() =
        runBlocking<Unit> {
            with(shop) {
                val bar = TransactionViewModel(key("a"), sessions, queries)
                query().run("BEGIN")
                assertTrue(bar.uiState.reach { it.transaction == TransactionState.Open && !it.isBusy }.canCommit)

                bar.end(commit = true)

                assertEquals(TransactionState.None, bar.uiState.reach { it.ended == true }.transaction)
            }
        }

    @Test
    fun `what the server says to a commit stays until it is closed`() =
        runBlocking<Unit> {
            with(shop) {
                val bar = TransactionViewModel(key("a"), sessions, queries)

                bar.end(commit = true)

                val failure = bar.uiState.reach { it.failure != null }.failure as TransactionEnd.Refused
                assertNotNull(failure.error.server)
                bar.dismissFailure()
                bar.uiState.reach { it.failure == null }
            }
        }

    @Test
    fun `a commit that failed after the page was left says so when it is opened again`() =
        runBlocking<Unit> {
            with(shop) {
                val left = TransactionViewModel(key("a"), sessions, queries)
                left.end(commit = true)
                left.end()

                val bar = TransactionViewModel(key("a"), sessions, queries)

                assertTrue(bar.uiState.reach { it.failure != null }.failure is TransactionEnd.Refused)
            }
        }

    @Test
    fun `what a disconnect says of a transaction is not said again by its query`() =
        runBlocking<Unit> {
            with(shop) {
                query().run(
                    "PRAGMA foreign_keys = ON; " +
                        "CREATE TABLE items (order_id REFERENCES orders DEFERRABLE INITIALLY DEFERRED); " +
                        "BEGIN; INSERT INTO items VALUES (99)",
                )
                val menu = DisconnectViewModel(id, sessions, queries)
                menu.disconnect()

                menu.endTransactions(commit = true)

                menu.question.reach { it is DisconnectQuestion.NotEnded }
                assertNull(query().state.value.notEnded)
            }
        }

    @Test
    fun `a disconnect with nothing open asks nothing`() =
        runBlocking<Unit> {
            with(shop) {
                query().run("SELECT 1")

                DisconnectViewModel(id, sessions, queries).disconnect()

                sessions.state(id).reach { it is SessionState.Closed }
            }
        }

    @Test
    fun `a disconnect asks what to do with each open transaction, and does that`() =
        runBlocking<Unit> {
            with(shop) {
                query().run("BEGIN; DELETE FROM orders WHERE id = 1")
                val menu = DisconnectViewModel(id, sessions, queries)

                menu.disconnect()
                assertEquals(DisconnectQuestion.Transactions(count = 1, canCommit = true), menu.question.value)
                assertTrue(sessions.state(id).value is SessionState.Open)
                menu.endTransactions(commit = true)

                sessions.state(id).reach { it is SessionState.Closed }
                assertEquals(
                    2L,
                    query("b")
                        .run("SELECT * FROM orders")
                        .results!!
                        .rows
                        .single()
                        .count,
                )
            }
        }

    @Test
    fun `a disconnect asks before it stops a query`() =
        runBlocking<Unit> {
            with(shop) {
                val run = query().start(ENDLESS)
                val menu = DisconnectViewModel(id, sessions, queries)

                menu.disconnect()
                assertEquals(DisconnectQuestion.Running, menu.question.value)
                menu.disconnectNow()

                sessions.state(id).reach { it is SessionState.Closed }
                run.join()
            }
        }
}
