package app.tablepro.browse

import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.platform.WindowInfo
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasAnyDescendant
import androidx.compose.ui.test.hasScrollToNodeAction
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isDialog
import androidx.compose.ui.test.isPopup
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.longClick
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performTextReplacement
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import androidx.lifecycle.SavedStateHandle
import androidx.test.ext.junit.runners.AndroidJUnit4
import app.tablepro.common.Place
import app.tablepro.ffi.ObjectKindTag
import app.tablepro.model.browse.RowSources
import app.tablepro.model.browse.Shop
import app.tablepro.model.browse.TableAddress
import app.tablepro.model.browse.TableChanges
import app.tablepro.model.browse.TableViewModel
import app.tablepro.model.browse.end
import app.tablepro.model.grid.RowLayout
import app.tablepro.theme.TableProTheme
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.annotation.Config

@RunWith(AndroidJUnit4::class)
@Config(qualifiers = "w411dp-h914dp")
class TableScreenTest {
    @get:Rule(order = 0)
    val shop = Shop()

    @get:Rule(order = 1)
    val compose = createComposeRule()

    private lateinit var table: TableViewModel
    private val changes = TableChanges()
    private val asked = mutableListOf<String>()

    @After
    fun end() = table.end()

    @Test
    fun `pages turn, and any of them can be asked for`() {
        show("customers")
        waitFor("1–100")
        compose.onNodeWithContentDescription("Previous page").assertIsNotEnabled()

        compose.onNodeWithContentDescription("Next page").performClick()
        waitFor("101–200")

        compose.onNodeWithContentDescription("Rows 101–200. Page options", useUnmergedTree = true).performClick()
        compose.onNodeWithText("Count rows").performClick()
        waitFor("of 3")
        compose.onNode(hasSetTextAction()).performTextReplacement("3")
        compose.onNodeWithText("Go").performClick()
        waitFor("201–250 of 250")
        compose.onNodeWithContentDescription("Next page").assertIsNotEnabled()
    }

    @Test
    @Config(qualifiers = "w1280dp-h800dp")
    fun `in a wide window the options are a menu that sorts`() {
        show("customers")
        waitFor("1–100")

        compose.onNodeWithContentDescription("More options").performClick()
        compose.onNodeWithText("Sort").performClick()
        compose.onNode(hasText("name") and hasAnyAncestor(isPopup())).performClick()

        compose.waitUntil("the rows are sorted", WAIT) {
            table.uiState.value.view.sort
                ?.ascending == true
        }
    }

    @Test
    fun `the options for pages stay open when a phone is put on its side`() {
        var isUpright by mutableStateOf(true)
        make("customers")
        compose.setContent {
            // One pixel for each dp here.
            val size = if (isUpright) IntSize(411, 914) else IntSize(914, 411)
            val window = LocalWindowInfo.current
            val turned =
                object : WindowInfo by window {
                    override val containerSize = size
                }
            CompositionLocalProvider(LocalWindowInfo provides turned) { TableProTheme { Content("customers") } }
        }
        waitFor("1–100")
        compose.onNodeWithText("1–100").performClick()
        waitFor("Rows on a page")

        isUpright = false
        compose.waitForIdle()
        compose.onNodeWithText("Rows on a page").assertIsDisplayed()
    }

    @Test
    fun `picked rows are deleted by name, after a question`() {
        show("orders")
        waitFor("1–3 of 3")

        compose.onAllNodesWithText("total", substring = true)[0].performTouchInput { longClick() }
        compose.onNodeWithText("1 selected").assertIsDisplayed()
        compose.onNodeWithContentDescription("Delete").performClick()
        waitFor("Delete 1 row from orders?")
        compose.onNodeWithText("Delete row").performClick()

        waitFor("1–2 of 2")
        runBlocking { assertEquals(2, shop.read("SELECT total FROM orders").size) }
    }

    @Test
    fun `the next page begins at its top, and a refresh stays where it is`() {
        show("customers")
        waitFor("1–100")
        val list = compose.onNode(hasScrollToNodeAction() and hasAnyDescendant(hasText("Customer", substring = true)))
        list.performScrollToNode(hasText("Customer 90", substring = true))

        compose.runOnUiThread { table.refresh() }
        compose.waitUntil("the page is read again", WAIT) { compose.runOnIdle { !table.uiState.value.isReading } }
        compose.onNodeWithText("Customer 90", substring = true).assertIsDisplayed()

        compose.onNodeWithContentDescription("Next page").performClick()
        waitFor("101–200")
        compose.waitUntil("the first row of the page is shown", WAIT) {
            compose.onAllNodesWithText("Customer 101", substring = true).fetchSemanticsNodes().isNotEmpty()
        }
        compose.onNodeWithText("Customer 101", substring = true).assertIsDisplayed()
    }

    @Test
    fun `rows are picked from the menu too`() {
        show("orders")
        waitFor("1–3 of 3")
        compose.onNodeWithContentDescription("More options").performClick()
        compose.onNodeWithText("Select rows").performClick()

        compose.onNodeWithText("0 selected").assertIsDisplayed()
        compose.onNodeWithContentDescription("Copy").assertIsNotEnabled()
        compose.onAllNodesWithText("total", substring = true)[0].performClick()

        compose.onNodeWithText("1 selected").assertIsDisplayed()
        compose.onNodeWithContentDescription("Copy").assertIsEnabled()
    }

    @Test
    @Config(qualifiers = "w914dp-h411dp-land")
    fun `on a phone on its side the pages are in the bar at the top`() {
        show("customers")
        waitFor("1–100")

        val next = compose.onNodeWithContentDescription("Next page").getUnclippedBoundsInRoot()
        val tabs = compose.onNodeWithText("Structure").getUnclippedBoundsInRoot()
        assertTrue("$next is above $tabs", next.bottom <= tabs.top)
        compose.onNodeWithText("customers").assertIsDisplayed()
        compose.onNodeWithContentDescription("Add row").performClick()
        assertEquals(listOf("add"), asked)
    }

    @Test
    @Config(fontScale = 2f)
    fun `at the largest text the title keeps its room and the page sizes are one under the other`() {
        show("customers")
        waitFor("1–100")

        compose.onNodeWithText("customers").assertIsDisplayed()
        compose.onNodeWithContentDescription("Page options", substring = true, useUnmergedTree = true).performClick()
        compose.onNode(hasText("500") and hasAnyAncestor(isPopup() or isDialog())).assertExists()
        val sizes = listOf("50", "100", "500").map { compose.onNodeWithText(it).getUnclippedBoundsInRoot().top }
        assertEquals(sizes.sorted().distinct(), sizes)
    }

    @Test
    fun `an empty table offers its first row, and a view offers none`() {
        runBlocking { shop.run("DELETE FROM orders") }
        show("orders")
        waitFor("No rows in orders")
        compose.onNodeWithContentDescription("Next page").assertDoesNotExist()

        compose.onNode(hasText("Add row")).performClick()

        assertEquals(listOf("add"), asked)
    }

    @Test
    fun `the structure lists columns, indexes and foreign keys`() {
        show("orders")
        compose.onNodeWithText("Structure").performClick()

        waitFor("customer_id")
        listOf("orders_by_total", "Foreign keys", "customer_id → customers (id)").forEach {
            compose.onNode(hasScrollToNodeAction()).performScrollToNode(hasText(it, substring = true))
        }
    }

    @Test
    fun `a table that cannot be read says why and is tried again`() {
        show("refunds")
        waitFor("Couldn’t read the table")

        runBlocking { shop.run("CREATE TABLE refunds (id INTEGER PRIMARY KEY)") }
        compose.onNodeWithText("Try again").performClick()

        waitFor("No rows in refunds")
    }

    private fun waitFor(text: String) =
        compose.waitUntil("$text is shown", WAIT) {
            compose.onAllNodesWithText(text, useUnmergedTree = true).fetchSemanticsNodes().isNotEmpty()
        }

    private fun show(name: String) {
        make(name)
        compose.setContent { TableProTheme { Content(name) } }
    }

    private fun make(name: String) {
        table =
            TableViewModel(
                TableAddress(shop.connectionId, database = null, schema = null, name),
                ObjectKindTag.TABLE,
                newestFirst = false,
                SavedStateHandle(),
                shop.sessions,
                RowSources(),
                changes,
                shop.saves(changes),
            )
    }

    @Composable
    private fun Content(name: String) {
        val uiState by table.uiState.collectAsState()
        val structure by table.structure.collectAsState()
        TableScreen(
            name = name,
            place = Place("Shop"),
            uiState = uiState,
            structure = structure,
            layout = RowLayout.Cards,
            actions =
                TableActions(
                    onAddRow = { asked += "add" },
                    onRetry = table::retry,
                    onSort = table::sort,
                    onDescribe = table::describe,
                    onDelete = table::askToDelete,
                    pages =
                        PageActions(
                            onPrevious = table::previous,
                            onNext = table::next,
                            onGoTo = table::goToPage,
                            onResize = table::resize,
                            onCount = table::count,
                        ),
                    delete = SaveActions(table::confirmDelete, table::stopDelete, table::dismissDelete),
                ),
        )
    }

    private companion object {
        const val WAIT = 10_000L
    }
}
