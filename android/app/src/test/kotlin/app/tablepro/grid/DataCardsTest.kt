package app.tablepro.grid

import androidx.compose.foundation.layout.Column
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsOff
import androidx.compose.ui.test.assertIsOn
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.longClick
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTouchInput
import androidx.test.ext.junit.runners.AndroidJUnit4
import app.tablepro.model.grid.RowLayout
import app.tablepro.theme.TableProTheme
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.annotation.Config

@RunWith(AndroidJUnit4::class)
@Config(qualifiers = "w411dp-h891dp")
class DataCardsTest {
    @get:Rule(order = 0)
    val sample = SampleRows()

    @get:Rule(order = 1)
    val compose = createComposeRule()

    private val opened = mutableListOf<Int>()
    private val secondCard = compose.onNode(hasText("item  Item 2"))

    @Test
    fun `a tap opens the row`() {
        show()

        secondCard.performClick()

        assertEquals(listOf(1), opened)
    }

    @Test
    fun `a long press starts picking, and then a tap picks`() {
        show()

        secondCard.performTouchInput { longClick() }
        secondCard.assertIsOn()
        compose.onNode(hasText("item  Item 3")).assertIsOff().performClick()

        assertEquals(setOf(1, 2), sample.grid.selection.value.rows)
        assertEquals(emptyList<Int>(), opened)
        compose.onNodeWithText("2 selected").assertIsDisplayed()
        compose.onNodeWithContentDescription("Clear selection").performClick()
        assertEquals(emptySet<Int>(), sample.grid.selection.value.rows)
    }

    @Test
    fun `a narrow window starts with cards`() = assertEquals(RowLayout.Cards, layoutFor(chosen = null))

    @Test
    @Config(qualifiers = "w800dp-h600dp")
    fun `a wide window starts with a grid`() = assertEquals(RowLayout.Grid, layoutFor(chosen = null))

    @Test
    @Config(qualifiers = "w800dp-h600dp")
    fun `a choice counts in every window`() = assertEquals(RowLayout.Cards, layoutFor(RowLayout.Cards))

    private fun layoutFor(chosen: RowLayout?): RowLayout {
        lateinit var layout: RowLayout
        compose.setContent { layout = rowLayout(chosen) }
        compose.waitForIdle()
        return layout
    }

    private fun show() {
        compose.setContent {
            TableProTheme {
                Column {
                    SelectionBar(sample.grid)
                    DataCards(sample.grid, onOpenRow = { opened += it })
                }
            }
        }
        compose.waitUntil { secondCard.isDisplayed() }
    }
}
