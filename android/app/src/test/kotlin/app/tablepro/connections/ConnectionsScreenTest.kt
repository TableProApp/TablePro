package app.tablepro.connections

import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsOff
import androidx.compose.ui.test.assertIsOn
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.longClick
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performMouseInput
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.rightClick
import androidx.compose.ui.unit.Density
import androidx.test.ext.junit.runners.AndroidJUnit4
import app.tablepro.interop.Environment
import app.tablepro.interop.TableProException
import app.tablepro.model.connections.ConnectionColor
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

    private val done = mutableListOf<String>()
    private val shop =
        ConnectionItem(
            id = "1",
            name = "Shop",
            engineId = "postgres",
            engine = "PostgreSQL",
            address = "db.example.com:5432",
            environment = Environment.Production,
            color = ConnectionColor.Red,
        )
    private val notes = ConnectionItem("2", "Notes", "sqlite", "SQLite", "notes.sqlite", isFile = true)

    @Test
    fun `an empty library offers a new connection`() {
        show(ConnectionsUiState.Loaded(emptyList()))

        compose.onNodeWithText("No connections yet").assertIsDisplayed()
        compose.onNodeWithContentDescription("New connection").performClick()

        assertEquals(listOf("new"), done)
    }

    @Test
    fun `a row says its engine, address, color and environment, and opens its connection`() {
        show(ConnectionsUiState.Loaded(listOf(shop, notes)))

        compose.onNodeWithText("PostgreSQL · db.example.com:5432", useUnmergedTree = true).assertIsDisplayed()
        compose.onNodeWithText("Production", useUnmergedTree = true).assertIsDisplayed()
        compose.onNode(hasText("Shop") and hasContentDescription("Red")).assertIsDisplayed()
        compose.onNodeWithText("Notes").performClick()

        assertEquals(listOf("choose Notes"), done)
    }

    @Test
    fun `typing searches, and a search without a match says so`() {
        show(ConnectionsUiState.Loaded(listOf(shop, notes), query = "zebra"))

        compose.onNodeWithText("Nothing matches “zebra”").assertIsDisplayed()
        compose.onNode(hasSetTextAction()).performTextInput("s")

        compose.waitForIdle()
        assertEquals("search", done.last().substringBefore(' '))
    }

    @Test
    fun `a file can be saved out from its menu, and a server cannot`() {
        show(ConnectionsUiState.Loaded(listOf(shop, notes)))

        compose.onNodeWithContentDescription("More options for Shop").performClick()
        compose.onNodeWithText("Duplicate").assertIsDisplayed()
        compose.onNodeWithText("Save a copy").assertDoesNotExist()
        compose.onNodeWithText("Edit connection").performClick()
        compose.onNodeWithContentDescription("More options for Notes").performClick()
        compose.onNodeWithText("Save a copy").performClick()

        assertEquals(listOf("edit Shop", "copy Notes"), done)
    }

    @Test
    fun `a right-click opens the menu`() {
        show(ConnectionsUiState.Loaded(listOf(shop)))

        compose.onNodeWithText("Shop").performMouseInput { rightClick() }
        compose.onNodeWithText("Delete").performClick()

        assertEquals(listOf("delete Shop"), done)
    }

    @Test
    fun `a long press selects`() {
        show(ConnectionsUiState.Loaded(listOf(shop)))

        compose.onNodeWithText("Shop").performTouchInput { longClick() }

        assertEquals(listOf("toggle 1"), done)
    }

    @Test
    fun `a selection counts, toggles and takes commands`() {
        show(ConnectionsUiState.Loaded(listOf(shop, notes), selected = setOf("1")))

        compose.onNodeWithText("1 selected").assertIsDisplayed()
        compose.onNodeWithText("Shop").assertIsOn()
        compose.onNodeWithText("Notes").assertIsOff().performClick()
        compose.onNodeWithContentDescription("Delete").performClick()

        assertEquals(listOf("toggle 2", "delete Shop"), done)
    }

    @Test
    fun `a failure shows its code and can be tried again`() {
        show(ConnectionsUiState.Failed(TableProException.cancelled()))

        compose.onNodeWithText("Error code: cancelled", substring = true).assertIsDisplayed()
        compose.onNodeWithText("Try again").performClick()

        assertEquals(listOf("retry"), done)
    }

    @Test
    fun `loading is announced once it takes a while`() {
        compose.mainClock.autoAdvance = false
        show(ConnectionsUiState.Loading)

        compose.mainClock.advanceTimeBy(100)
        compose.onNodeWithContentDescription("Loading").assertDoesNotExist()
        compose.mainClock.advanceTimeBy(200)
        compose.onNodeWithContentDescription("Loading").assertIsDisplayed()
    }

    @Test
    fun `everything is in reach at the largest text size`() {
        show(ConnectionsUiState.Loaded(listOf(shop)), fontScale = 2f)

        compose.onNodeWithText("Production", useUnmergedTree = true).assertIsDisplayed()
        compose.onNodeWithContentDescription("More options for Shop").assertIsDisplayed()
    }

    private fun show(
        uiState: ConnectionsUiState,
        fontScale: Float = 1f,
    ) = compose.setContent {
        CompositionLocalProvider(LocalDensity provides Density(LocalDensity.current.density, fontScale)) {
            TableProTheme {
                ConnectionsScreen(
                    uiState = uiState,
                    commands = recordingCommands(done),
                    onChoose = { done += "choose ${it.name}" },
                    onNew = { done += "new" },
                    onSearch = { done += "search $it" },
                    onToggle = { done += "toggle $it" },
                    onClearSelection = { done += "clear" },
                    onRetry = { done += "retry" },
                )
            }
        }
    }
}

internal fun recordingCommands(done: MutableList<String>) =
    ConnectionCommands(
        open = { done += "open ${it.name}" },
        edit = { done += "edit ${it.name}" },
        duplicate = { done += "duplicate ${it.name}" },
        delete = { items -> done += "delete ${items.joinToString { it.name }}" },
        saveCopy = { done += "copy ${it.name}" },
        saveBack = { done += "back ${it.name}" },
        canSaveBack = { true },
    )
