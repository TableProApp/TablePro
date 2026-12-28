package app.tablepro.model.query

import app.tablepro.ffi.SafeModeTag
import app.tablepro.model.MainDispatcherRule
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test

class QueryViewModelTest {
    @get:Rule
    val main = MainDispatcherRule()

    @get:Rule
    val shop = Shop()

    @Test
    fun `run sends the statement at the caret, the selection or all`() =
        runBlocking<Unit> {
            val page = page()
            val sql = "SELECT 1;\nSELECT 2;\nSELECT 3"

            assertEquals(listOf("SELECT 2"), page.ran(sql, QueryRange.Selection(14, 14)))
            assertEquals(listOf("SELECT 1", "SELECT 2"), page.ran(sql, QueryRange.Selection(19, 0)))
            assertEquals(listOf("SELECT 1", "SELECT 2", "SELECT 3"), page.ran(sql, QueryRange.Everything))
        }

    @Test
    fun `space and comments are nothing to run`() =
        runBlocking<Unit> {
            val page = page()

            page.run("-- later", QueryRange.Everything)

            assertEquals(QueryQuestion.NoStatement, page.uiState.reach { it.question != null }.question)
        }

    @Test
    fun `safe mode asks with the connection's name, and only a yes runs it`() =
        runBlocking<Unit> {
            shop.safeMode(SafeModeTag.ALERT)
            val page = page()

            page.run("DELETE FROM orders", QueryRange.Everything)
            val question = page.uiState.reach { it.question != null }.question
            assertEquals(QueryQuestion.Confirm("Shop", listOf("DELETE FROM orders"), isDestructive = true), question)
            page.dismissQuestion()
            assertNull(
                page.uiState
                    .reach { it.question == null }
                    .query.results,
            )

            page.run("DELETE FROM orders", QueryRange.Everything)
            page.uiState.reach { it.question != null }
            page.confirm()

            assertEquals(
                3L,
                page.uiState
                    .reach { it.arrived != null }
                    .arrived
                    ?.rowsAffected,
            )
        }

    @Test
    fun `a write on a read-only connection is not sent`() =
        runBlocking<Unit> {
            shop.safeMode(SafeModeTag.READ_ONLY)
            val page = page()

            page.run("DELETE FROM orders", QueryRange.Everything)

            assertEquals(QueryQuestion.ReadOnly("Shop"), page.uiState.reach { it.question != null }.question)
        }

    @Test
    fun `the text is there again after the process ended, and nothing ran`() =
        runBlocking<Unit> {
            val page = page()
            page.uiState.reach { it.draft == DraftState.Ready("") }
            page.textChanged("DELETE FROM orders")
            page.saveDraft()
            shop.core.drafts
                .list(shop.id)
                .reach { it.isNotEmpty() }

            shop.restart()
            val again = page()

            assertEquals(
                DraftState.Ready("DELETE FROM orders"),
                again.uiState.reach { it.draft is DraftState.Ready }.draft,
            )
            assertNull(again.uiState.value.query.results)
        }

    @Test
    fun `an emptied query leaves no draft`() =
        runBlocking<Unit> {
            val page = page()
            page.textChanged("SELECT 1")
            shop.core.drafts
                .list(shop.id)
                .reach { it.isNotEmpty() }

            page.textChanged("  ")

            shop.core.drafts
                .list(shop.id)
                .reach { it.isEmpty() }
        }

    @Test
    fun `the engine's words have their kinds, also while disconnected`() =
        runBlocking<Unit> {
            val tokens = page().tokens("SELECT 'a'")!!

            assertEquals(2, tokens.size)
            assertEquals(7, tokens.start(1))
        }

    @Test
    fun `the band is on the statement at the caret`() =
        runBlocking<Unit> {
            shop.sessions.connect(shop.id)

            val span = page().statementAt("SELECT 1;\n\nSELECT 2", caret = 12)!!

            assertEquals(11u, span.start)
            assertTrue(span.end == 19u)
        }

    private suspend fun QueryViewModel.ran(
        text: String,
        range: QueryRange,
    ): List<String> {
        arrivalShown()
        uiState.reach { it.arrived == null }
        run(text, range)
        return uiState
            .reach { it.arrived != null }
            .arrived!!
            .statements
            .map { it.text }
    }

    private fun page() = QueryViewModel(shop.key("a"), shop.loaded, shop.sessions, shop.queries)
}
