package app.tablepro.model.query

import app.tablepro.ffi.HistoryOutcomeTag
import app.tablepro.ffi.HistoryStatusTag
import app.tablepro.ffi.SafeModeTag
import app.tablepro.model.grid.CellContent
import app.tablepro.model.session.SessionState
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.cancel
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestCoroutineScheduler
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class OpenQueryTest {
    @get:Rule
    val shop = Shop()

    @Test
    fun `a run gives one entry per result, with its rows`() =
        runBlocking<Unit> {
            with(shop) {
                val results = query().run("SELECT * FROM orders; UPDATE orders SET total = 1; SELECT 7").results!!

                assertEquals(listOf(3L, 1L), results.rows.map { it.count })
                assertEquals(3L, results.rowsAffected)
                assertEquals(
                    "7",
                    results.value(),
                )
                assertTrue(results.isFinished)
                assertEquals(0, results.notRun)
            }
        }

    @Test
    fun `an error says where it is in the text, and what was not run`() =
        runBlocking<Unit> {
            with(shop) {
                val sql = "SELECT '😀';\nSELEC 2;\nSELECT 3"
                val whole = "-- the selection starts later\n$sql"

                val query = query()
                val plan = sessions.connect(id).plan(sql)
                query.run(plan, sql, offset = whole.indexOf(sql))!!.join()
                val results = query.state.value.results!!

                val failed = results.failure as QueryEntry.Failed
                assertEquals("SELEC 2", failed.statement.text)
                assertEquals(whole.indexOf("SELEC 2"), failed.statement.start)
                failed.place?.let { assertEquals(whole.indexOf("SELEC 2"), it) }
                assertEquals(1, results.notRun)
            }
        }

    @Test
    fun `what a disconnect cut short is in the history`() =
        runBlocking<Unit> {
            with(shop) {
                val query = query()
                val run = query.start("SELECT 1; $ENDLESS")
                query.state.reach { it.results?.rows?.size == 1 }

                sessions.disconnect(id)
                run.join()

                val entries = core.history.search(id, "", HistoryStatusTag.ANY, after = null, limit = 10).entries
                assertEquals(listOf("SELECT 1; $ENDLESS"), entries.map { it.sql })
            }
        }

    @Test
    fun `each run has a number of its own`() =
        runBlocking<Unit> {
            with(shop) {
                val query = query()

                val runs = List(2) { query.run("SELECT 1").results!!.run }

                assertEquals(2, runs.distinct().size)
            }
        }

    @Test
    fun `stop ends the statement, keeps what came before and leaves the query usable`() =
        runBlocking<Unit> {
            with(shop) {
                val query = query()
                val run = query.start("SELECT 1; $ENDLESS; SELECT 2")
                query.state.reach { it.results?.rows?.size == 1 }

                query.stop()
                run.join()

                val results = query.state.value.results!!
                assertTrue(results.isStopped)
                assertEquals(1, results.rows.size)
                // Two when Stop came before the endless one was sent.
                assertTrue(results.notRun in 1..2)
                query.state.reach { it.running == null }
                assertEquals(
                    1,
                    query
                        .run("SELECT 1")
                        .results
                        ?.rows
                        ?.size,
                )
            }
        }

    @Test
    fun `a disconnect before a run reaches the server keeps it from running`() =
        runBlocking<Unit> {
            with(shop) {
                val held = TestCoroutineScheduler()
                val process = CoroutineScope(StandardTestDispatcher(held))
                val query = OpenQuery(key("a"), process, loaded, sessions)
                val plan = sessions.connect(id).plan("DELETE FROM orders")

                val run = query.run(plan, "DELETE FROM orders", offset = 0)!!
                sessions.disconnect(id)
                held.runCurrent()

                assertTrue(run.isCompleted)
                assertSame(SessionState.Closed, sessions.state(id).value)
                process.cancel()
            }
        }

    @Test
    fun `stop before the connection is there runs nothing`() =
        runBlocking<Unit> {
            with(shop) {
                val query = query()
                val plan = sessions.connect(id).plan("DELETE FROM orders")
                sessions.disconnect(id)

                val run = query.run(plan, "DELETE FROM orders", offset = 0)!!
                query.stop()
                run.join()

                query.state.reach { it.running == null }
                assertEquals(
                    3L,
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
    fun `an open transaction is this query's own, and ends only when it is told to`() =
        runBlocking<Unit> {
            with(shop) {
                val query = query()
                assertEquals(TransactionState.Open, query.run("BEGIN; DELETE FROM orders").transaction)
                assertEquals(
                    3L,
                    query("b")
                        .run("SELECT * FROM orders")
                        .results!!
                        .rows
                        .single()
                        .count,
                )
                val before = query.state.value.results

                assertEquals(TransactionEnd.Done, query.endTransaction(commit = false))

                assertEquals(TransactionState.None, query.state.value.transaction)
                assertEquals(before, query.state.value.results)
                assertEquals(
                    3L,
                    query
                        .run("SELECT * FROM orders")
                        .results!!
                        .rows
                        .single()
                        .count,
                )
            }
        }

    @Test
    fun `a commit keeps the changes`() =
        runBlocking<Unit> {
            with(shop) {
                query().run("BEGIN; DELETE FROM orders WHERE id = 1")

                assertEquals(TransactionEnd.Done, query().endTransaction(commit = true))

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
    fun `there is nothing to commit twice`() =
        runBlocking<Unit> {
            with(shop) {
                assertTrue(query().endTransaction(commit = true) is TransactionEnd.Refused)
            }
        }

    @Test
    fun `a disconnect lets go of the rows and the transaction`() =
        runBlocking<Unit> {
            with(shop) {
                val query = query()
                query.run("BEGIN; SELECT * FROM orders")

                sessions.disconnect(id)

                val state = query.state.reach { it.results == null }
                assertEquals(TransactionState.None, state.transaction)
                assertNull(state.lost)
            }
        }

    @Test
    fun `the history keeps each run once, with how it ended`() =
        runBlocking<Unit> {
            with(shop) {
                query().run("SELECT 1; SELECT 2")
                query().run("SELECT * FROM missing")
                query().run("BEGIN")
                query().endTransaction(commit = false)

                val entries = core.history.search(id, "", HistoryStatusTag.ANY, after = null, limit = 10).entries

                assertEquals(
                    listOf("BEGIN", "SELECT * FROM missing", "SELECT 1; SELECT 2"),
                    entries.map { it.sql },
                )
                assertEquals(HistoryOutcomeTag.Failed("no such table: missing"), entries[1].outcome)
                assertNotNull(entries.first().durationUs)
            }
        }

    @Test
    fun `a second run waits for nothing while one is under way`() =
        runBlocking<Unit> {
            with(shop) {
                val query = query()
                val run = query.start(ENDLESS)

                assertNull(query.run(sessions.connect(id).plan("SELECT 1"), "SELECT 1", offset = 0))
                assertEquals(listOf(query), queries.running.reach { it.isNotEmpty() })

                query.stop()
                run.join()
                queries.running.reach { it.isEmpty() }
            }
        }

    @Test
    fun `a read-only connection runs what reads and says what it kept back`() =
        runBlocking<Unit> {
            with(shop) {
                safeMode(SafeModeTag.READ_ONLY)

                val results = query().run("SELECT * FROM orders; DELETE FROM orders").results!!

                assertEquals(3L, results.rows.single().count)
                assertEquals("driver.read_only", (results.failure as QueryEntry.Failed).error.code)
            }
        }

    @Test
    fun `rows past the limit are said to be cut`() =
        runBlocking<Unit> {
            with(shop) {
                val many = "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n) SELECT i FROM n LIMIT 10050"

                val rows =
                    query()
                        .run(many)
                        .results!!
                        .rows
                        .single()

                assertEquals(10_000L, rows.count)
                assertEquals(RowsCut.Limit, rows.cut)
            }
        }

    @Test
    fun `new results take the place of the old ones, but a row that is open stays`() =
        runBlocking<Unit> {
            with(shop) {
                val old =
                    query()
                        .run("SELECT 40")
                        .results!!
                        .rows
                        .single()
                val row = old.rows.source.apply { retain() }

                assertEquals("41", query().run("SELECT 41").results!!.value())

                assertEquals("40", row.rows.cellText(0, 0))
                row.close()
                assertTrue(row.isClosed)
            }
        }

    /** The first cell of the last result. */
    private fun QueryResults.value(): String {
        val cell =
            rows
                .last()
                .rows.grid.uiState.value.cells
                .row(0)
                .cell(0)
        return (cell as CellContent.Text).text
    }
}
