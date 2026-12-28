package app.tablepro.history

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasScrollToNodeAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.test.ext.junit.runners.AndroidJUnit4
import app.tablepro.model.history.HistoryContent
import app.tablepro.model.history.HistoryDay
import app.tablepro.model.history.HistoryFilter
import app.tablepro.model.history.HistoryItem
import app.tablepro.model.history.HistoryUiState
import app.tablepro.model.history.RunOutcome
import app.tablepro.theme.TableProTheme
import app.tablepro.workspace.bar.WorkspaceBarActions
import app.tablepro.workspace.bar.WorkspaceBarState
import app.tablepro.workspace.shopConnection
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import java.time.LocalDate
import kotlin.time.Duration.Companion.milliseconds

@RunWith(AndroidJUnit4::class)
class HistoryScreenTest {
    @get:Rule
    val compose = createComposeRule()

    private val asked = mutableListOf<String>()
    private val today = LocalDate.now()
    private val entries =
        HistoryContent.Loaded(
            listOf(
                HistoryDay(
                    today,
                    listOf(entry(1, "SELECT 1"), entry(2, "SELEC", RunOutcome.Failed("near SELEC"))),
                ),
                HistoryDay(today.minusDays(1), listOf(entry(3, "SELECT 3"))),
            ),
            hasMore = false,
        )

    @Test
    fun `statements are under their day, and a failed one says why`() {
        show(HistoryUiState(content = entries))

        compose.onNodeWithText("Today").assertIsDisplayed()
        compose.onNodeWithText("near SELEC").assertIsDisplayed()
        val list = compose.onNode(hasScrollToNodeAction())
        list.performScrollToNode(hasText("Yesterday"))
        list.performScrollToNode(hasText("SELECT 3"))
        compose.onNodeWithText("SELECT 3").performClick()

        assertEquals(listOf("open SELECT 3"), asked)
    }

    @Test
    fun `one entry is deleted at once, and all of them after a question`() {
        show(HistoryUiState(content = entries))
        compose.onNodeWithContentDescription("Options for SELECT 1").performClick()
        compose.onNodeWithText("Delete").performClick()
        compose.onNodeWithContentDescription("More options").performClick()
        compose.onNodeWithText("Clear history").performClick()
        compose.onNodeWithText("Clear the history of Shop?").assertIsDisplayed()
        compose.onNodeWithText("Clear history").performClick()

        assertEquals(listOf("delete 1", "clear"), asked)
    }

    @Test
    fun `nothing found is not the same as nothing run`() {
        show(HistoryUiState(HistoryFilter("tax"), HistoryContent.Loaded(emptyList(), hasMore = false)))
        compose.onNodeWithText("Nothing matches").assertIsDisplayed()
        compose.onNodeWithText("Clear search and filter").performClick()

        compose.waitForIdle()
        assertEquals(setOf("search ", "failed false"), asked.toSet())
    }

    @Test
    fun `an empty history says what will be in it`() {
        show(HistoryUiState(content = HistoryContent.Loaded(emptyList(), hasMore = false)))
        compose.onNodeWithText("Nothing has run yet").assertIsDisplayed()
        compose.onNodeWithText("Search history").assertDoesNotExist()
    }

    @Test
    fun `an end that is no server's words is said in the app's own`() {
        val runs = listOf(entry(1, "SELECT 1", RunOutcome.TimedOut), entry(2, "UPDATE t SET a = 1", RunOutcome.Unknown))
        show(HistoryUiState(content = HistoryContent.Loaded(listOf(HistoryDay(today, runs)), hasMore = false)))

        compose.onNodeWithText("Took too long", substring = true).assertIsDisplayed()
        compose.onNodeWithText("Connection lost", substring = true).assertIsDisplayed()
        compose.onNodeWithText("The server may have run it.", substring = true).assertIsDisplayed()
    }

    @Test
    fun `a deleted entry can be taken back`() {
        show(HistoryUiState(content = entries, deleted = 4))

        compose.onNodeWithText("Undo").performClick()

        compose.waitForIdle()
        assertEquals(listOf("undo"), asked)
    }

    private fun entry(
        id: Long,
        sql: String,
        outcome: RunOutcome = RunOutcome.Succeeded,
    ) = HistoryItem(id, sql, System.currentTimeMillis(), 18.milliseconds, rowsAffected = null, outcome)

    private fun show(uiState: HistoryUiState) =
        compose.setContent {
            TableProTheme {
                HistoryScreen(
                    bar = WorkspaceBarState(shopConnection),
                    on = WorkspaceBarActions(),
                    uiState = uiState,
                    actions =
                        HistoryActions(
                            onSearch = { asked += "search $it" },
                            onOnlyFailed = { asked += "failed $it" },
                            onOpen = { asked += "open $it" },
                            onDelete = { asked += "delete $it" },
                            onUndoDelete = { asked += "undo" },
                            onClear = { asked += "clear" },
                        ),
                )
            }
        }
}
