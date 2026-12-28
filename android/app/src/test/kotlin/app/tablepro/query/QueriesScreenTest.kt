package app.tablepro.query

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasScrollToIndexAction
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToIndex
import androidx.test.ext.junit.runners.AndroidJUnit4
import app.tablepro.interop.TableProException
import app.tablepro.model.query.DeleteQuestion
import app.tablepro.model.query.DeletedQuery
import app.tablepro.model.query.QueriesContent
import app.tablepro.model.query.QueriesUiState
import app.tablepro.model.query.QueryItem
import app.tablepro.model.query.TransactionState
import app.tablepro.theme.TableProTheme
import app.tablepro.workspace.bar.WorkspaceBarActions
import app.tablepro.workspace.bar.WorkspaceBarState
import app.tablepro.workspace.shopConnection
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class QueriesScreenTest {
    @get:Rule
    val compose = createComposeRule()

    private val asked = mutableListOf<String>()

    @Test
    fun `each query says what it is doing`() {
        show(
            QueriesUiState(
                QueriesContent.Loaded(
                    listOf(
                        item("a", "SELECT 1"),
                        item("b", "SELECT 2", isRunning = true),
                        item("c", "SELECT 3", transaction = TransactionState.Open),
                    ),
                ),
            ),
        )

        compose.onNodeWithText("Edited just now").assertIsDisplayed()
        compose.onNodeWithText("Running").assertIsDisplayed()
        compose.onNodeWithText("Transaction open").assertIsDisplayed()
        compose.onNodeWithText("SELECT 2").performClick()
        compose.onNodeWithContentDescription("Options for SELECT 3").performClick()
        compose.onNodeWithText("Delete query").performClick()

        assertEquals(listOf("open b", "delete c"), asked)
    }

    @Test
    fun `an empty list offers the first query`() {
        show(QueriesUiState(QueriesContent.Loaded(emptyList())))
        compose.onNodeWithText("New query").performClick()

        assertEquals(listOf("new"), asked)
    }

    @Test
    fun `a list that cannot be read is tried again`() {
        show(QueriesUiState(QueriesContent.Failed(TableProException.cancelled())))
        compose.onNodeWithText("Try again").performClick()

        assertEquals(listOf("retry"), asked)
    }

    @Test
    fun `a deleted query can come back`() {
        show(QueriesUiState(QueriesContent.Loaded(emptyList()), deleted = DeletedQuery("a", "SELECT 1")))
        compose.onNodeWithText("Query deleted").assertIsDisplayed()
        compose.onNodeWithText("Undo").performClick()
        compose.waitForIdle()

        assertEquals(listOf("undo"), asked)
    }

    @Test
    fun `what a delete would cut short is asked about first`() {
        show(QueriesUiState(QueriesContent.Loaded(emptyList()), question = DeleteQuestion("a", isRunning = false)))
        compose.onNodeWithText("rolls the transaction back", substring = true).assertIsDisplayed()
        compose.onNodeWithText("Delete query").performClick()

        assertEquals(listOf("confirm a"), asked)
    }

    @Test
    fun `the query that is open stays in view when it goes to the top`() {
        val old = List(30) { item("$it", "SELECT $it") }
        var queries by mutableStateOf(old)
        var current by mutableStateOf("3")
        show(current = { current }) { QueriesUiState(QueriesContent.Loaded(queries)) }

        repeat(3) {
            queries = listOf(item("a$it", "SELECT new $it")) + queries
            current = "a$it"
            compose.onNodeWithText("SELECT new $it").assertIsDisplayed()
        }

        compose.onNode(hasScrollToIndexAction()).performScrollToIndex(20)
        queries = listOf(item("20", "SELECT 20")) + queries.filterNot { it.id == "20" }
        current = "20"
        compose.onNodeWithText("SELECT 20").assertIsDisplayed()
    }

    private fun item(
        id: String,
        title: String,
        isRunning: Boolean = false,
        transaction: TransactionState = TransactionState.None,
    ) = QueryItem(id, title, System.currentTimeMillis(), isRunning, transaction)

    private fun show(uiState: QueriesUiState) = show(current = { null }) { uiState }

    private fun show(
        current: () -> String?,
        uiState: () -> QueriesUiState,
    ) = compose.setContent {
        TableProTheme {
            QueriesScreen(
                bar = WorkspaceBarState(shopConnection),
                on = WorkspaceBarActions(),
                uiState = uiState(),
                current = current(),
                actions =
                    QueriesActions(
                        onOpen = { asked += "open $it" },
                        onNew = { asked += "new" },
                        onDelete = { asked += "delete $it" },
                        onConfirmDelete = { asked += "confirm $it" },
                        onUndoDelete = { asked += "undo" },
                        onRetry = { asked += "retry" },
                    ),
            )
        }
    }
}
