package app.tablepro.browse

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsSelected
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
import app.tablepro.workspace.bar.WorkspaceBarActions
import app.tablepro.workspace.bar.WorkspaceBarState
import app.tablepro.workspace.shopConnection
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
    fun `a row says it is selected only while its page is beside the list`() {
        val orders =
            loaded.sections
                .first()
                .objects
                .first { it.name == "orders" }
        show(ObjectsUiState(list = loaded), current = orders)

        compose.onNodeWithText("orders").assertIsSelected()
        compose.onNodeWithText("customers").assert(SemanticsMatcher.keyNotDefined(SemanticsProperties.Selected))
    }

    @Test
    fun `a search with no match is told from a place with nothing in it`() {
        show(ObjectsUiState(search = "xyz", list = ObjectList.Loaded(emptyList(), isEmpty = false)))

        compose.onNodeWithText("Nothing matches “xyz”").assertIsDisplayed()
        compose.onNodeWithContentDescription("Clear search").performClick()
        compose.onNode(hasSetTextAction()).performTextInput("o")
        compose.waitForIdle()

        assertEquals(listOf("search ", "search o"), asked)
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

        compose.onNodeWithContentDescription("Search keys").assertIsDisplayed()
        compose.onNodeWithText("There are more keys", substring = true).assertIsDisplayed()
        compose.onNodeWithText("Sorted set", substring = true).performClick()

        assertEquals(listOf("open cart:1"), asked)
    }

    @Test
    fun `without a database there is one to choose`() {
        val databases = Places(listOf("shop", "mysql"), systemCount = 1, current = null)
        show(ObjectsUiState(databases = databases, list = ObjectList.NoPlace))

        compose.onNodeWithText("No database chosen").assertIsDisplayed()
        compose.onNode(hasText("Choose database") and hasClick and hasText("Shop").not()).performClick()
        compose.onNodeWithText("Used by the server").assertIsDisplayed()
        compose.onNodeWithText("shop").performClick()
        compose.waitForIdle()

        assertEquals(listOf("database shop"), asked)
    }

    @Test
    fun `the bar says where the list is from, and picks another place`() {
        val databases = Places(listOf("shop", "archive"), systemCount = 0, current = "shop")
        val schemas = Places(listOf("public", "audit"), systemCount = 0, current = "public")
        show(ObjectsUiState(databases = databases, schemas = schemas, list = loaded))

        compose.onNodeWithText("Production").assertIsDisplayed()
        compose.onNodeWithText("shop · public").performClick()
        compose.onNodeWithText("Schema").performClick()
        compose.onNodeWithText("audit").assertIsDisplayed()
        compose.onNodeWithText("Database").performClick()
        compose.onNodeWithText("archive").performClick()
        compose.waitForIdle()

        assertEquals(listOf("database archive"), asked)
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

    private fun show(
        state: ObjectsUiState,
        current: ObjectEntry? = null,
    ) = compose.setContent {
        var isChoosing by remember { mutableStateOf(false) }
        TableProTheme {
            ObjectsScreen(
                bar = WorkspaceBarState(shopConnection, state, isChoosing, info = null),
                on =
                    WorkspaceBarActions(
                        onChoose = { isChoosing = it },
                        onOpenDatabase = { asked += "database $it" },
                    ),
                uiState = state,
                actions =
                    ObjectsActions(
                        onSearch = { asked += "search $it" },
                        onRetry = { asked += "retry" },
                        onDismissError = { asked += "dismiss" },
                    ),
                onBack = {},
                onOpen = { asked += "open ${it.name}" },
                current = current,
            )
        }
    }
}
