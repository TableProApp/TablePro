package app.tablepro.common

import androidx.compose.foundation.layout.width
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.test.ext.junit.runners.AndroidJUnit4
import app.tablepro.interop.Environment
import app.tablepro.theme.TableProTheme
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.annotation.GraphicsMode

// Without the real text engine every letter is one pixel wide.
@RunWith(AndroidJUnit4::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class PlaceLineTest {
    @get:Rule
    val compose = createComposeRule()

    @Test
    fun `what the connection is for is a word where there is room`() {
        show(240.dp)

        compose.onNodeWithText("Production").assertIsDisplayed()
    }

    @Test
    fun `in a narrow bar it is a symbol with a name, and never half a word`() {
        show(100.dp)

        compose.onNodeWithText("Production").assertDoesNotExist()
        compose.onNodeWithContentDescription("Production").assertIsDisplayed()
        compose.onNodeWithText("Shop").assertIsDisplayed()
    }

    @Test
    fun `the word gives way before the schema is cut`() {
        val place = Place("Orders", Environment.Production, "bookshop", "public").text
        show(240.dp, place)

        compose.onNodeWithText("Production").assertDoesNotExist()
        compose.onNodeWithContentDescription("Production").assertIsDisplayed()
        compose.onNodeWithText(place).assertIsDisplayed()
    }

    private fun show(
        width: Dp,
        text: String = "Shop",
    ) = compose.setContent { TableProTheme { PlaceLine(Environment.Production, text, Modifier.width(width)) } }
}
