package app.tablepro.browse

import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isHeading
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performMouseInput
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.rightClick
import androidx.test.ext.junit.runners.AndroidJUnit4
import app.tablepro.ffi.KeyKindTag
import app.tablepro.ffi.ObjectEntry
import app.tablepro.ffi.ObjectKindTag
import app.tablepro.interop.TableProException
import app.tablepro.model.browse.ObjectList
import app.tablepro.model.browse.ObjectSection
import app.tablepro.model.browse.ObjectsUiState
import app.tablepro.model.browse.Places
import app.tablepro.theme.TableProTheme
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class ObjectsScreenTest {
    @get:Rule
    val compose = createComposeRule()

    private val asked = mutableListOf<String>()

    @Test
    fun `objects are in sections with how many there are`() {
        show(ObjectsUiState(list = loaded))

        compose.onNode(isHeading() and hasText("Tables")).assertIsDisplayed()
        compose.onNode(isHeading() and hasText("Triggers")).assertIsDisplayed()
        compose.onNodeWithText("On orders").assertIsDisplayed()

        compose.onNodeWithText("orders").performClick()
        assertEquals(listOf("open orders"), asked)
    }

    @Test
    fun `what the three dots offer, a right-click offers too`() {
        show(ObjectsUiState(list = loaded))

        compose.onNodeWithContentDescription("Options for orders").performClick()
        compose.onNodeWithText("Copy name").assertIsDisplayed()
        compose.onNodeWithText("Open").performClick()

        compose.onNodeWithText("customers").performMouseInput { rightClick() }
        compose.onNodeWithText("Open").performClick()

        assertEquals(listOf("open orders", "open customers"), asked)
    }

    @Test
    fun `a search with no match is told from a place with nothing in it`() {
        show(ObjectsUiState(search = "xyz", list = ObjectList.Loaded(emptyList(), isEmpty = false)))

        compose.onNodeWithText("Nothing matches “xyz”").assertIsDisplayed()
        compose.onNodeWithContentDescription("Clear search").performClick()
        compose.onNode(hasSetTextAction()).performTextInput("o")

        assertEquals(listOf("search ", "search oxyz"), asked)
    }

    @Test
    fun `an empty place says so`() {
        show(ObjectsUiState(list = ObjectList.Loaded(emptyList(), isEmpty = true)))

        compose.onNodeWithText("Nothing here yet").assertIsDisplayed()
    }

    @Test
    fun `keys say what they hold, and that a search finds more`() {
        val key = ObjectEntry(schema = null, "cart:1", ObjectKindTag.KEY, parentTable = null)
        val section = ObjectSection(ObjectKindTag.KEY, listOf(key), listOf(KeyKindTag.SORTED_SET))
        val list = ObjectList.Loaded(listOf(section), isEmpty = false, isCut = true)
        show(ObjectsUiState(hasKeys = true, list = list))

        compose.onNodeWithText("Search keys").assertIsDisplayed()
        compose.onNodeWithText("There are more keys", substring = true).assertIsDisplayed()
        compose.onNodeWithText("Sorted set", substring = true).performClick()

        assertEquals(listOf("open cart:1"), asked)
    }

    @Test
    fun `without a database there is one to choose`() {
        val databases = Places(listOf("shop", "mysql"), systemCount = 1, current = null)
        show(ObjectsUiState(databases = databases, list = ObjectList.NoPlace))

        compose.onNodeWithText("No database chosen").assertIsDisplayed()
        compose.onNode(hasText("Choose database") and hasClick).performClick()
        compose.onNodeWithText("Used by the server").assertIsDisplayed()
        compose.onNodeWithText("shop").performClick()
        compose.waitForIdle()

        assertEquals(listOf("database shop"), asked)
    }

    @Test
    fun `a refresh that failed keeps the list and says why until it is closed`() {
        val failed = loaded.copy(refreshError = TableProException.cancelled())
        show(ObjectsUiState(list = failed))

        compose.onNodeWithText("Couldn’t refresh the list").assertIsDisplayed()
        compose.onNodeWithText("orders").assertIsDisplayed()
        compose.onNodeWithText("Try again").performClick()
        compose.onNodeWithText("Close").performClick()

        assertEquals(listOf("retry", "dismiss"), asked)
    }

    private val hasClick = SemanticsMatcher.keyIsDefined(SemanticsActions.OnClick)

    private val loaded =
        ObjectList.Loaded(
            listOf(
                ObjectSection(ObjectKindTag.TABLE, listOf(entry("customers"), entry("orders"))),
                ObjectSection(ObjectKindTag.TRIGGER, listOf(entry("stamp", ObjectKindTag.TRIGGER, "orders"))),
            ),
            isEmpty = false,
        )

    private fun entry(
        name: String,
        kind: ObjectKindTag = ObjectKindTag.TABLE,
        table: String? = null,
    ) = ObjectEntry("public", name, kind, table)

    private fun show(state: ObjectsUiState) =
        compose.setContent {
            TableProTheme {
                ObjectsScreen(
                    connectionName = "Shop",
                    uiState = state,
                    actions =
                        ObjectsActions(
                            onOpen = { asked += "open ${it.name}" },
                            onSearch = { asked += "search $it" },
                            onOpenDatabase = { asked += "database $it" },
                            onRetry = { asked += "retry" },
                            onDismissError = { asked += "dismiss" },
                        ),
                )
            }
        }
}
