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

@RunWith(AndroidJUnit4::class)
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

    private fun show(width: Dp) =
        compose.setContent { TableProTheme { PlaceLine(Environment.Production, "Shop", Modifier.width(width)) } }
}
