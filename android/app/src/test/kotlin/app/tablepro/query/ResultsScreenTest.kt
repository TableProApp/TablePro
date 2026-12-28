package app.tablepro.query

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasAnyDescendant
import androidx.compose.ui.test.hasScrollToNodeAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.test.ext.junit.runners.AndroidJUnit4
import app.tablepro.common.Place
import app.tablepro.model.grid.RowLayout
import app.tablepro.model.query.QueryResults
import app.tablepro.model.query.Shop
import app.tablepro.model.query.TransactionUiState
import app.tablepro.theme.TableProTheme
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.annotation.Config

@RunWith(AndroidJUnit4::class)
@Config(qualifiers = "w411dp-h914dp")
class ResultsScreenTest {
    @get:Rule(order = 0)
    val shop = Shop()

    @get:Rule(order = 1)
    val compose = createComposeRule()

    private var results by mutableStateOf<QueryResults?>(null)
    private val opened = mutableListOf<Int>()

    @Test
    fun `every set of rows has a tab, and what changed is under messages`() {
        show("SELECT id FROM orders; DELETE FROM orders WHERE id = 1; SELECT count(*) AS n FROM orders")

        compose.onNodeWithText("3 rows").assertIsDisplayed()
        compose.onNodeWithText("Result 2").performClick()
        compose.onNodeWithText("1 row").assertIsDisplayed()
        compose.onNodeWithText("Messages").performClick()
        compose.onNodeWithText("1 row changed").assertIsDisplayed()

        compose.onNodeWithText("3 rows").performClick()
        compose.onNodeWithText("Result 1").assertIsDisplayed()
    }

    @Test
    fun `rows alone need no tabs, and one opens its page`() {
        show("SELECT total FROM orders WHERE id = 2")

        compose.onNodeWithText("Messages").assertDoesNotExist()
        compose.onNodeWithText("75").performClick()

        assertEquals(listOf(0), opened)
    }

    @Test
    fun `each set of rows keeps its own place`() {
        show("$COUNT; $COUNT")
        val list = compose.onNode(hasScrollToNodeAction() and hasAnyDescendant(hasText("1", substring = true)))
        list.performScrollToNode(hasText("90", substring = true))

        compose.onNodeWithText("Result 2").performClick()
        compose.onNodeWithText("1").assertIsDisplayed()

        compose.onNodeWithText("Result 1").performClick()
        compose.onNodeWithText("90", substring = true).assertIsDisplayed()
    }

    @Test
    fun `new results start at their first tab`() {
        show("SELECT 1; SELECT 2")
        compose.onNodeWithText("Result 2").performClick()

        run("SELECT 3")

        compose.onNodeWithText("3").assertIsDisplayed()
    }

    @Test
    fun `no rows are said, and so is a process that forgot them`() {
        show("SELECT * FROM orders WHERE id > 100")
        compose.onNodeWithText("No rows").assertIsDisplayed()

        results = null

        compose.onNodeWithText("No results").assertIsDisplayed()
    }

    private companion object {
        const val COUNT =
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 100) SELECT i FROM n"
    }

    private fun run(sql: String) = runBlocking { with(shop) { results = query().run(sql).results } }

    private fun show(sql: String) {
        run(sql)
        compose.setContent {
            TableProTheme {
                ResultsScreen(
                    place = Place("Shop"),
                    isAlone = true,
                    results = results,
                    transaction = TransactionUiState(),
                    layout = RowLayout.Cards,
                    actions = ResultsActions(onOpenRow = { _, row -> opened += row }),
                )
            }
        }
    }
}
