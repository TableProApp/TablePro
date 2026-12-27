package app.tablepro.model.query

import app.tablepro.model.MainDispatcherRule
import app.tablepro.model.session.SessionState
import app.tablepro.model.workspace.DisconnectQuestion
import app.tablepro.model.workspace.DisconnectViewModel
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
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
                val bar = main.owns(TransactionViewModel(key("a"), sessions, queries))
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
                val bar = main.owns(TransactionViewModel(key("a"), sessions, queries))

                bar.end(commit = true)

                assertNotNull(
                    bar.uiState
                        .reach { it.refusal != null }
                        .refusal
                        ?.server,
                )
                bar.dismissRefusal()
                bar.uiState.reach { it.refusal == null }
            }
        }

    @Test
    fun `a disconnect with nothing open asks nothing`() =
        runBlocking<Unit> {
            with(shop) {
                query().run("SELECT 1")

                main.owns(DisconnectViewModel(id, sessions, queries)).disconnect()

                sessions.state(id).reach { it is SessionState.Closed }
            }
        }

    @Test
    fun `a disconnect asks what to do with each open transaction, and does that`() =
        runBlocking<Unit> {
            with(shop) {
                query().run("BEGIN; DELETE FROM orders WHERE id = 1")
                val menu = main.owns(DisconnectViewModel(id, sessions, queries))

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
                val menu = main.owns(DisconnectViewModel(id, sessions, queries))

                menu.disconnect()
                assertEquals(DisconnectQuestion.Running, menu.question.value)
                menu.disconnectNow()

                sessions.state(id).reach { it is SessionState.Closed }
                run.join()
            }
        }
}
