package app.tablepro.grid

import android.content.ClipboardManager
import android.content.Context
import android.view.accessibility.AccessibilityManager
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.input.InputMode
import androidx.compose.ui.input.InputModeManager
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.platform.LocalInputModeManager
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.InjectionScope
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.click
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.isDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.performMouseInput
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.pressKey
import androidx.compose.ui.test.requestFocus
import androidx.compose.ui.test.rightClick
import androidx.compose.ui.test.swipeLeft
import androidx.compose.ui.test.withKeyDown
import androidx.compose.ui.unit.dp
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import app.tablepro.model.grid.GridCell
import app.tablepro.model.grid.GridSort
import app.tablepro.theme.TableProTheme
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Shadows.shadowOf

@RunWith(AndroidJUnit4::class)
@OptIn(ExperimentalTestApi::class)
class DataGridTest {
    @get:Rule(order = 0)
    val sample = SampleRows()

    @get:Rule(order = 1)
    val compose = createComposeRule()

    private val context = ApplicationProvider.getApplicationContext<Context>()
    private val rows = compose.onNode(SemanticsMatcher.keyIsDefined(SemanticsProperties.CollectionInfo))
    private val opened = mutableListOf<Int>()
    private val sorts = mutableListOf<GridSort?>()
    private val selection get() = sample.grid.selection.value

    @Test
    fun `a tap moves the current cell and a second one opens the row`() {
        show()

        rows.performTouchInput { click(at(row = 2)) }
        settle()
        assertEquals(GridCell(2, 0), selection.current)
        assertEquals(emptyList<Int>(), opened)

        rows.performTouchInput { click(at(row = 2)) }
        settle()
        assertEquals(listOf(2), opened)
    }

    @Test
    fun `a long press picks a row and a drag picks up to where it goes`() {
        show()

        rows.performTouchInput {
            down(at(row = 1))
            advanceEventTime(viewConfiguration.longPressTimeoutMillis + 100)
            moveTo(at(row = 2))
            moveTo(at(row = 4))
        }
        compose.waitForIdle()
        rows.performTouchInput { up() }

        assertEquals(setOf(1, 2, 3, 4), selection.rows)

        rows.performTouchInput { click(at(row = 3)) }
        settle()
        assertEquals("a tap takes a row out while rows are picked", setOf(1, 2, 4), selection.rows)
    }

    @Test
    fun `the arrows move the cell, Shift picks rows and Enter opens one`() {
        show()
        rows.performTouchInput { click(at(row = 0)) }
        settle()

        rows.performKeyInput {
            pressKey(Key.DirectionDown)
            pressKey(Key.DirectionRight)
        }
        assertEquals(GridCell(1, 1), selection.current)

        rows.performKeyInput { withKeyDown(Key.ShiftLeft) { pressKey(Key.DirectionDown) } }
        assertEquals(setOf(1, 2), selection.rows)

        rows.performKeyInput {
            pressKey(Key.Escape)
            pressKey(Key.Enter)
        }
        assertEquals(emptySet<Int>(), selection.rows)
        assertEquals(listOf(2), opened)
    }

    @Test
    fun `a keyboard that comes to the grid sees where it is`() {
        lateinit var keyboard: InputModeManager
        show { keyboard = LocalInputModeManager.current }
        compose.runOnIdle { keyboard.requestInputMode(InputMode.Keyboard) }
        rows.requestFocus()
        assertEquals(GridCell(0, 0), selection.current)

        rows.performKeyInput { pressKey(Key.Enter) }
        assertEquals(listOf(0), opened)
    }

    @Test
    fun `a key brings the cell it goes to on the screen`() {
        lateinit var state: DataGridState
        show { state = it }
        rows.performTouchInput { click(at(row = 0)) }
        settle()

        rows.performKeyInput {
            withKeyDown(Key.CtrlLeft) { pressKey(Key.MoveEnd) }
            pressKey(Key.MoveEnd)
        }
        compose.waitForIdle()

        assertEquals(GridCell(199, 3), selection.current)
        assertEquals(
            199,
            state.list.layoutInfo.visibleItemsInfo
                .last()
                .index,
        )
        assertEquals("the last column shows whole", state.maxOffset, state.offset)
    }

    @Test
    fun `Ctrl and C copy the whole value of the current cell`() {
        show()
        rows.performTouchInput { click(at(row = 6)) }
        settle()

        rows.performKeyInput { withKeyDown(Key.CtrlLeft) { pressKey(Key.C) } }

        compose.waitUntil { copied() == "7" }
    }

    @Test
    fun `a right-click offers what can be done with the row`() {
        show()

        rows.performMouseInput { rightClick(at(row = 3)) }

        compose.onNodeWithText("Copy value").assertIsDisplayed()
        compose.onNodeWithText("Open row").performClick()
        assertEquals(listOf(3), opened)
    }

    @Test
    fun `a column's menu sorts by it and takes the sort off`() {
        show(sort = GridSort(column = 1, ascending = true))

        compose.onNodeWithText("item").performClick()
        compose.onNodeWithText("Sort ascending").assertDoesNotExist()
        compose.onNodeWithText("Sort descending").performClick()
        compose.onNodeWithText("item").performClick()
        compose.onNodeWithText("Remove sort").performClick()

        assertEquals(listOf(GridSort(column = 1, ascending = false), null), sorts)
    }

    @Test
    fun `the columns scroll sideways while the key stays`() {
        lateinit var state: DataGridState
        show { state = it }

        rows.performTouchInput { swipeLeft() }
        compose.waitForIdle()

        assertEquals(state.maxOffset, state.offset)
        compose.onNodeWithText("id").assertIsDisplayed()
        compose.onNodeWithText("note").assertIsDisplayed()
    }

    @Test
    fun `a row says its first fields, with a word for NULL`() {
        show()

        compose
            .onNodeWithContentDescription("Row 2, id: 2, item: Item 2, total: 3, note: NULL")
            .performSemanticsAction(SemanticsActions.OnClick)

        assertEquals(listOf(1), opened)
    }

    @Test
    fun `an accessibility service gets each cell with its place`() {
        shadowOf(context.getSystemService(AccessibilityManager::class.java)).setEnabled(true)
        show()

        val cell = compose.onNode(hasContentDescription("Row 2, item: Item 2")).fetchSemanticsNode()

        val place = cell.config[SemanticsProperties.CollectionItemInfo]
        assertEquals(1 to 1, place.rowIndex to place.columnIndex)
        assertFalse("Not selected, while nothing is", SemanticsProperties.Selected in cell.config)
        val pick = cell.config[SemanticsActions.CustomActions].single()
        assertEquals("Select row", pick.label)
        compose.runOnIdle { pick.action() }
        compose.onNode(hasContentDescription("Row 2, item: Item 2")).assertIsSelected()
    }

    @Test
    fun `beside a camera cutout the header and the cells move aside together`() {
        shadowOf(context.getSystemService(AccessibilityManager::class.java)).setEnabled(true)
        show(contentPadding = PaddingValues(start = 40.dp))

        val cell = compose.onNodeWithContentDescription("Row 1, id: 1").getUnclippedBoundsInRoot()
        val name = compose.onNodeWithText("id").getUnclippedBoundsInRoot()

        assertEquals(40.dp, cell.left)
        assertTrue(name.left in cell.left..cell.right)
    }

    private fun show(
        sort: GridSort? = null,
        contentPadding: PaddingValues = PaddingValues(),
        onState: @Composable (DataGridState) -> Unit = {},
    ) {
        compose.setContent {
            TableProTheme {
                val state = rememberDataGridState()
                onState(state)
                DataGrid(
                    sample.grid,
                    onOpenRow = { opened += it },
                    modifier = Modifier.size(320.dp, 480.dp),
                    state = state,
                    sort = sort,
                    onSort = { sorts += it },
                    contentPadding = contentPadding,
                )
            }
        }
        compose.waitUntil { compose.onNodeWithText("id").isDisplayed() }
    }

    /** Longer than a double tap, which a grid has no use for. */
    private fun settle() = compose.mainClock.advanceTimeBy(500)

    private fun copied() =
        context
            .getSystemService(ClipboardManager::class.java)
            .primaryClip
            ?.getItemAt(0)
            ?.text
            ?.toString()
}

private const val ROW_HEIGHT = 48

private fun InjectionScope.at(row: Int) = Offset(40.dp.toPx(), ((row + 0.5f) * ROW_HEIGHT).dp.toPx())
