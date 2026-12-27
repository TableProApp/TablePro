package app.tablepro.connections

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.test.ext.junit.runners.AndroidJUnit4
import app.tablepro.interop.TableProException
import app.tablepro.model.connections.ConnectionItem
import app.tablepro.model.connections.ConnectionsUiState
import app.tablepro.theme.TableProTheme
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class ConnectionsScreenTest {
    @get:Rule
    val compose = createComposeRule()

    private val opened = mutableListOf<String>()
    private var retries = 0

    @Test
    fun `an empty library says so`() {
        show(ConnectionsUiState.Loaded(emptyList()))

        compose.onNodeWithText("No connections").assertIsDisplayed()
    }

    @Test
    fun `a row shows the name, engine and address, and opens its connection`() {
        show(
            ConnectionsUiState.Loaded(
                listOf(
                    ConnectionItem("1", "Shop", "PostgreSQL", "db.example.com:5432"),
                    ConnectionItem("2", "Notes", "SQLite", "notes.sqlite"),
                ),
            ),
        )

        compose.onNodeWithText("PostgreSQL · db.example.com:5432", useUnmergedTree = true).assertIsDisplayed()
        compose.onNodeWithText("Notes").performClick()

        assertEquals(listOf("2"), opened)
    }

    @Test
    fun `a failure shows its code and can be tried again`() {
        show(ConnectionsUiState.Failed(TableProException.cancelled()))

        compose.onNodeWithText("Error code: cancelled").assertIsDisplayed()
        compose.onNodeWithText("Try again").performClick()

        assertEquals(1, retries)
    }

    @Test
    fun `loading is announced once it takes a while`() {
        compose.mainClock.autoAdvance = false
        show(ConnectionsUiState.Loading)
        compose.onNodeWithContentDescription("Loading").assertDoesNotExist()

        compose.mainClock.advanceTimeBy(300)

        compose.onNodeWithContentDescription("Loading").assertIsDisplayed()
    }

    private fun show(uiState: ConnectionsUiState) =
        compose.setContent {
            TableProTheme { ConnectionsScreen(uiState, onOpen = opened::add, onRetry = { retries += 1 }) }
        }
}
