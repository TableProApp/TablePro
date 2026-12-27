package app.tablepro.model.history

import app.tablepro.model.MainDispatcherRule
import app.tablepro.model.query.QueryKey
import app.tablepro.model.query.Shop
import app.tablepro.model.query.reach
import kotlinx.coroutines.runBlocking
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

    private fun history() = main.owns(HistoryViewModel(shop.id, shop.loaded, shop.queries))

    private suspend fun HistoryViewModel.reach(wanted: (HistoryContent) -> Boolean) =
        uiState.reach { wanted(it.content) }.content

    private suspend fun HistoryViewModel.entries(count: Int) =
        reach { content ->
            content is HistoryContent.Loaded && content.days.sumOf { it.entries.size } == count
        } as HistoryContent.Loaded
}
