package app.tablepro.model.query

import app.tablepro.model.MainDispatcherRule
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test

class QueriesViewModelTest {
    @get:Rule
    val main = MainDispatcherRule()

    @get:Rule
    val shop = Shop()

    @Test
    fun `the open queries are listed in one line each, the last written first`() =
        runBlocking<Unit> {
            shop.queries.write(shop.key("a"), "SELECT *\n  FROM orders")
            shop.queries.write(shop.key("b"), "SELECT 2")

            assertEquals(listOf("SELECT 2", "SELECT * FROM orders"), list().loaded().map { it.title })
        }

    @Test
    fun `a deleted query comes back with Undo`() =
        runBlocking<Unit> {
            shop.queries.write(shop.key("a"), "SELECT 1")
            val list = list()
            list.loaded()

            assertTrue(list.delete(shop.key("a").id))
            assertEquals(
                "SELECT 1",
                list.uiState
                    .reach { it.deleted != null }
                    .deleted
                    ?.text,
            )
            list.uiState.reach { it.queries.isEmpty() }
            list.undoDelete()

            assertEquals(shop.key("a").id, list.loaded().single().id)
        }

    @Test
    fun `deleting a query with an open transaction asks first`() =
        runBlocking<Unit> {
            with(shop) {
                queries.write(key("a"), "BEGIN")
                query().run("BEGIN; DELETE FROM orders")
                val list = list()
                assertEquals(TransactionState.Open, list.loaded().single().transaction)

                assertFalse(list.delete(shop.key("a").id))
                assertEquals(
                    DeleteQuestion(key("a").id, isRunning = false),
                    list.uiState.reach { it.question != null }.question,
                )
                assertNull(list.uiState.value.deleted)
                list.confirmDelete()

                list.uiState.reach { it.queries.isEmpty() }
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

    private fun list() = main.owns(QueriesViewModel(shop.id, shop.loaded, shop.queries))

    private val QueriesUiState.queries get() = (content as? QueriesContent.Loaded)?.queries.orEmpty()

    private suspend fun QueriesViewModel.loaded() = uiState.reach { it.queries.isNotEmpty() }.queries
}
