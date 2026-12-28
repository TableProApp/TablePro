package app.tablepro.model.history

import app.tablepro.ffi.HistoryStatusTag
import app.tablepro.model.MainDispatcherRule
import app.tablepro.model.browse.end
import app.tablepro.model.query.QueryKey
import app.tablepro.model.query.Shop
import app.tablepro.model.query.reach
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import java.time.LocalDate

class HistoryViewModelTest {
    @get:Rule
    val main = MainDispatcherRule()

    @get:Rule
    val shop = Shop()

    private val process = CoroutineScope(SupervisorJob() + Dispatchers.Default)

    @After
    fun stop() = process.cancel()

    @Test
    fun `runs come by day, and a new one shows up by itself`() =
        runBlocking<Unit> {
            with(shop) {
                val history = history()
                assertTrue((history.reach { it is HistoryContent.Loaded } as HistoryContent.Loaded).days.isEmpty())

                query().run("SELECT 1")

                val day = history.entries(1).days.single()
                assertEquals(LocalDate.now(), day.date)
                assertEquals("SELECT 1", day.entries.single().sql)
            }
        }

    @Test
    fun `the search and the failed filter work together`() =
        runBlocking<Unit> {
            with(shop) {
                query().run("SELECT * FROM orders")
                query().run("SELECT * FROM missing")
                query().run("SELECT nothing")
                val history = history()

                history.search("missing")
                history.showOnlyFailed(true)

                assertEquals(
                    listOf("SELECT * FROM missing"),
                    history
                        .entries(1)
                        .days
                        .flatMap { it.entries }
                        .map { it.sql },
                )
                history.search("orders")
                history.entries(0)
            }
        }

    @Test
    fun `the list grows as it is scrolled`() =
        runBlocking<Unit> {
            with(shop) {
                repeat(60) { query().run("SELECT $it") }
                val history = history()
                assertTrue(history.entries(50).hasMore)

                history.loadMore()

                assertEquals(false, history.entries(60).hasMore)
            }
        }

    @Test
    fun `a statement opens in a query of its own and does not run`() =
        runBlocking<Unit> {
            with(shop) {
                val history = history()

                history.open("DELETE FROM orders")

                val opened = history.uiState.reach { it.opened != null }.opened!!
                assertEquals("DELETE FROM orders", core.drafts.read(id, opened))
                assertNull(
                    queries
                        .query(QueryKey(id, opened))
                        .state.value.results,
                )
            }
        }

    @Test
    fun `an entry goes alone, and clear takes the rest`() =
        runBlocking<Unit> {
            with(shop) {
                query().run("SELECT 1")
                query().run("SELECT 2")
                val history = history()

                history.delete(
                    history
                        .entries(2)
                        .days
                        .single()
                        .entries
                        .first()
                        .id,
                )
                assertEquals(
                    "SELECT 1",
                    history
                        .entries(1)
                        .days
                        .single()
                        .entries
                        .single()
                        .sql,
                )
                history.clear()

                history.entries(0)
            }
        }

    @Test
    fun `an entry that was deleted comes back while it can`() =
        runBlocking<Unit> {
            with(shop) {
                query().run("SELECT 1")
                val history = history()
                val entry = history.entries(1).entry

                history.delete(entry.id)
                history.entries(0)
                assertEquals(entry.id, history.uiState.reach { it.deleted != null }.deleted)
                history.undoDelete()
                assertEquals(entry, history.entries(1).entry)

                history.delete(entry.id)
                history.deletedShown()

                core.history.changes.reach { runBlocking { stored().isEmpty() } }
                history.entries(0)
            }
        }

    @Test
    fun `leaving the page deletes what was about to go`() =
        runBlocking<Unit> {
            with(shop) {
                query().run("SELECT 1")
                val history = history()
                history.delete(history.entries(1).entry.id)

                history.end()

                core.history.changes.reach { runBlocking { stored().isEmpty() } }
            }
        }

    private suspend fun Shop.stored() =
        core.history.search(id, "", HistoryStatusTag.ANY, after = null, limit = 10).entries

    private val HistoryContent.Loaded.entry get() = days.single().entries.single()

    private fun history() = HistoryViewModel(shop.id, shop.loaded, shop.queries, process)

    private suspend fun HistoryViewModel.reach(wanted: (HistoryContent) -> Boolean) =
        uiState.reach { wanted(it.content) }.content

    private suspend fun HistoryViewModel.entries(count: Int) =
        reach { content ->
            content is HistoryContent.Loaded && content.days.sumOf { it.entries.size } == count
        } as HistoryContent.Loaded
}
