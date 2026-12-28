package app.tablepro.browse

import androidx.activity.compose.LocalOnBackPressedDispatcherOwner
import androidx.compose.runtime.Composable
import androidx.compose.ui.input.InputMode
import androidx.compose.ui.input.InputModeManager
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.platform.LocalInputModeManager
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsNotFocused
import androidx.compose.ui.test.assertTextContains
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasAnyDescendant
import androidx.compose.ui.test.hasScrollToNodeAction
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.StateRestorationTester
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performTextClearance
import androidx.compose.ui.test.performTextReplacement
import androidx.compose.ui.test.pressKey
import androidx.compose.ui.test.requestFocus
import androidx.compose.ui.test.withKeyDown
import androidx.lifecycle.SavedStateHandle
import androidx.test.ext.junit.runners.AndroidJUnit4
import app.tablepro.common.Place
import app.tablepro.ffi.PlannedStatement
import app.tablepro.ffi.ValueKind
import app.tablepro.interop.TableProException
import app.tablepro.model.browse.EditField
import app.tablepro.model.browse.FieldDraft
import app.tablepro.model.browse.PageView
import app.tablepro.model.browse.RowAddress
import app.tablepro.model.browse.RowSources
import app.tablepro.model.browse.RowUiState
import app.tablepro.model.browse.RowViewModel
import app.tablepro.model.browse.SaveStep
import app.tablepro.model.browse.Shop
import app.tablepro.model.browse.TableAddress
import app.tablepro.model.browse.TableChanges
import app.tablepro.model.browse.end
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
class RowScreenTest {
    @get:Rule(order = 0)
    val shop = Shop()

    @get:Rule(order = 1)
    val compose = createComposeRule()

    private lateinit var row: RowViewModel
    private lateinit var goBack: () -> Unit
    private lateinit var inputs: InputModeManager
    private val asked = mutableListOf<String>()

    @After
    fun end() {
        if (::row.isInitialized) row.end()
    }

    @Test
    fun `a change goes from the field to the database`() {
        show("customers", place = 1)
        waitFor("Row 2")
        compose.onNodeWithContentDescription("Edit row").performClick()
        waitFor("Edit row 2")
        compose.onNodeWithText("Save").assertIsNotEnabled()

        field("Customer 2").performTextReplacement("Ada")
        compose.onNodeWithText("Save").assertIsEnabled().performClick()

        waitFor("Row 2")
        scrollTo("ADA")
        runBlocking { assertEquals(listOf("Ada"), shop.read("SELECT name FROM customers WHERE id = 2")) }
    }

    @Test
    fun `the form begins in its first field that can be changed, and says that it opened`() {
        show("customers", place = 1)
        openForm()

        field("Customer 2").assertIsFocused()
        compose.onNode(SemanticsMatcher.expectValue(SemanticsProperties.PaneTitle, "Edit row 2")).assertExists()
    }

    @Test
    fun `with a keyboard, closing or saving the form goes back to the button that opened it`() {
        show("customers", place = 1)
        openForm()
        useKeyboard()
        compose.onNodeWithContentDescription("Close").performClick()
        waitFor("Row 2")
        compose.onNodeWithContentDescription("Edit row").assertIsFocused().performClick()

        waitFor("Edit row 2")
        field("Customer 2").performTextReplacement("Ada")
        compose.onNodeWithText("Save").performClick()

        waitFor("Row 2")
        compose.onNodeWithContentDescription("Edit row").assertIsFocused()
    }

    @Test
    fun `Tab goes from field to field, and Enter begins a new line`() {
        val text = textField(0, "note", "a")
        show(editing(text, textField(1, "remark", "b")))

        val note = compose.onAllNodes(hasSetTextAction())[0]
        note.requestFocus()
        note.performKeyInput {
            pressKey(Key.MoveEnd)
            pressKey(Key.Enter)
            pressKey(Key.Tab)
        }
        field("b").assertIsFocused().performKeyInput { withKeyDown(Key.ShiftLeft) { pressKey(Key.Tab) } }

        note.assertIsFocused().assertTextContains("a\n")
    }

    @Test
    fun `turning the device does not take somebody back to the first field`() {
        val state = editing(textField(0, "note", "a"), textField(1, "remark", "b"))
        val window = StateRestorationTester(compose)
        window.setContent { TableProTheme { RowScreen("customers", Place("Shop"), state, RowActions()) } }
        field("a").assertIsFocused()

        window.emulateSavedInstanceStateRestore()

        field("a").assertIsNotFocused()
    }

    @Test
    fun `the key says why it cannot be typed in`() {
        show("customers", place = 0)
        waitFor("Row 1")
        compose.onNodeWithContentDescription("Edit row").performClick()

        waitFor("Rows are found by their key, so it can’t be changed here.")
        scrollTo("The server fills this in.")
    }

    @Test
    fun `null and undo are in the field's menu, and typing takes null back`() {
        show("customers", place = 0)
        waitFor("Row 1")
        compose.onNodeWithContentDescription("Edit row").performClick()
        waitFor("Edit row 1")

        compose.onNodeWithContentDescription("Options for email").performClick()
        compose.onNodeWithText("Set to NULL").performClick()
        compose.onNodeWithText("Changed").assertExists()
        assertEquals(FieldDraft.Null, draft("email"))

        compose.onNodeWithContentDescription("Options for email").performClick()
        compose.onNodeWithText("Undo change").performClick()
        compose.waitForIdle()
        assertEquals(null, draft("email"))

        field("c1@example.com").performTextClearance()
        compose.waitForIdle()
        assertEquals(FieldDraft.Text(""), draft("email"))
    }

    @Test
    fun `back asks before it loses what was typed`() {
        show("customers", place = 0)
        waitFor("Row 1")
        compose.onNodeWithContentDescription("Edit row").performClick()
        waitFor("Edit row 1")
        field("Customer 1").performTextReplacement("Ada")

        compose.waitForIdle()
        compose.runOnUiThread { goBack() }
        compose.onNodeWithText("Discard changes to this row?").assertIsDisplayed()
        compose.onNodeWithText("Keep editing").performClick()
        field("Ada").assertExists()

        compose.runOnUiThread { goBack() }
        compose.onNodeWithText("Discard").performClick()
        waitFor("Row 1")
        assertEquals("the page is still there", emptyList<String>(), asked)
    }

    @Test
    fun `a value the column cannot hold says so at its field`() {
        val amount =
            EditField(
                column = 0,
                name = "amount",
                typeName = "int4",
                kind = ValueKind.INTEGER,
                start = FieldDraft.Text("5"),
                draft = FieldDraft.Text("x"),
                takesNull = true,
                takesEmpty = false,
                takesDefault = false,
                problem = "edit.invalid_integer",
            )
        show(editing(amount))

        compose.onNodeWithText("Enter a whole number.", useUnmergedTree = true).assertExists()
        compose.onNode(hasSetTextAction()).assert(
            SemanticsMatcher.expectValue(SemanticsProperties.Error, "Enter a whole number."),
        )
    }

    @Test
    fun `safe mode shows what will run before it does`() {
        val statement = PlannedStatement("UPDATE customers SET name = ? WHERE id = ?", listOf("'Ada'", "1"))
        show(editing(step = SaveStep.Asking(deletes = 0, listOf(statement))))

        compose
            .onNodeWithText("Safe Mode asks before every change to Shop. This statement will run:")
            .assertIsDisplayed()
        compose.onNodeWithText("Values: 'Ada', 1").assertIsDisplayed()
    }

    @Test
    fun `a save nobody knows the end of offers to look, not to save again`() {
        show(editing(isUnsure = true))

        compose.onNodeWithText("It’s not known whether this was saved").assertIsDisplayed()
        compose.onNodeWithText("Check").performClick()

        assertEquals(listOf("check"), asked)
    }

    @Test
    fun `a new row nobody knows was saved is looked for in the table, and saved again only on purpose`() {
        show(editing(isNew = true, isUnsure = true, step = SaveStep.AskingAgain))

        compose.onNodeWithText("Save this row again?").assertIsDisplayed()
        compose.onNodeWithText("Save again").performClick()
        compose.onNodeWithText("Look in the table").performClick()

        assertEquals(listOf("confirm", "look"), asked)
    }

    @Test
    fun `what a new row can't do without says so instead of NULL`() {
        val name =
            EditField(
                column = 0,
                name = "name",
                typeName = "text",
                kind = ValueKind.TEXT,
                start = FieldDraft.Text(""),
                takesNull = false,
                takesEmpty = true,
                takesDefault = false,
                isRequired = true,
            )
        show(editing(name, isNew = true))

        compose.onNodeWithText("Required", useUnmergedTree = true).assertExists()
        compose.onNodeWithText("NULL").assertDoesNotExist()
    }

    @Test
    fun `what was typed for a row that is gone can be copied`() {
        show(RowUiState.Gone(mapOf("name" to FieldDraft.Text("Ada"), "email" to FieldDraft.Null)))

        compose.onNodeWithText("Ada").assertExists()
        compose.onNodeWithText("NULL").assertExists()
        compose.onNodeWithContentDescription("Copy name").assertExists()
        compose.onNodeWithContentDescription("Copy email").assertDoesNotExist()
    }

    @Test
    fun `on a phone the ways to the rows around are at the bottom, and where the row is stays readable`() {
        show(viewing)

        val bar = compose.onNodeWithText("customers · Shop").getUnclippedBoundsInRoot()
        val next = compose.onNodeWithContentDescription("Next row").getUnclippedBoundsInRoot()
        assertTrue("$next is below $bar", next.top > bar.bottom)
    }

    @Test
    fun `a save that was stopped is no error`() {
        show(editing(step = SaveStep.Stopped))

        compose.onNodeWithText("Nothing was saved").assertIsDisplayed()
        compose.onNodeWithText("Error code", substring = true).assertDoesNotExist()
    }

    @Test
    fun `a delete that was stopped is no error`() {
        show(viewing.copy(delete = SaveStep.Stopped))

        compose.onNodeWithText("Nothing was deleted").assertIsDisplayed()
        compose.onNodeWithText("Error code", substring = true).assertDoesNotExist()
    }

    @Test
    fun `a row that was saved but not read again is not called unsaved`() {
        show(RowUiState.Failed(TableProException.timedOut(), wasSaved = true))

        compose.onNodeWithText("The row was saved, but it couldn’t be read again").assertIsDisplayed()
    }

    private val viewing =
        RowUiState.Viewing(2, hasPrevious = true, hasNext = true, emptyList(), isInTable = true, lock = null)

    private fun openForm() {
        waitFor("Row 2")
        compose.onNodeWithContentDescription("Edit row").performClick()
        waitFor("Edit row 2")
    }

    private fun useKeyboard() = compose.runOnUiThread { inputs.requestInputMode(InputMode.Keyboard) }

    private fun textField(
        column: Int,
        name: String,
        text: String,
    ) = EditField(
        column = column,
        name = name,
        typeName = "text",
        kind = ValueKind.TEXT,
        start = FieldDraft.Text(text),
        takesNull = false,
        takesEmpty = false,
        takesDefault = false,
    )

    private fun editing(
        vararg fields: EditField,
        step: SaveStep? = null,
        isNew: Boolean = false,
        isUnsure: Boolean = false,
    ) = RowUiState.Editing(isNew, if (isNew) null else 1, fields.toList(), isUnsure, step)

    private fun draft(name: String) = (row.uiState.value as RowUiState.Editing).fields.single { it.name == name }.draft

    private fun field(text: String) = compose.onNode(hasSetTextAction() and hasText(text))

    private fun scrollTo(text: String) {
        compose.onNode(hasScrollToNodeAction()).performScrollToNode(hasAnyDescendant(hasText(text)) or hasText(text))
    }

    private fun waitFor(text: String) =
        compose.waitUntil("$text is shown", WAIT) {
            compose.onAllNodesWithText(text, useUnmergedTree = true).fetchSemanticsNodes().isNotEmpty()
        }

    private fun show(state: RowUiState) =
        compose.setContent {
            TableProTheme {
                RowScreen(
                    tableName = "customers",
                    place = Place("Shop"),
                    uiState = state,
                    actions =
                        RowActions(
                            form =
                                FormActions(
                                    onCheckAgain = { asked += "check" },
                                    onLook = { asked += "look" },
                                ),
                            save = SaveActions(onConfirm = { asked += "confirm" }, onStop = {}, onDismiss = {}),
                        ),
                )
            }
        }

    private fun show(
        name: String,
        place: Int,
    ) {
        val table = TableAddress(shop.connectionId, database = null, schema = null, name)
        row =
            RowViewModel(
                RowAddress(table, sourceId = null, PageView(), place),
                SavedStateHandle(),
                shop.sessions,
                RowSources(),
                shop.saves(TableChanges()),
            )
        compose.setContent { TableProTheme { Page(name) } }
    }

    @Composable
    private fun Page(name: String) {
        val dispatcher = LocalOnBackPressedDispatcherOwner.current?.onBackPressedDispatcher
        goBack = { dispatcher?.onBackPressed() }
        inputs = LocalInputModeManager.current
        val unsaved = rememberUnsavedChanges()
        UnsavedChangesDialog(unsaved)
        RowScreen(name, Place("Shop"), unsaved, isBeside = false, onClose = { asked += "close" }, row)
    }

    private companion object {
        const val WAIT = 10_000L
    }
}
