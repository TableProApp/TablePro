package app.tablepro.common

import androidx.compose.foundation.layout.Column
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.test.DeviceConfigurationOverride
import androidx.compose.ui.test.WindowInsets
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipeUp
import androidx.core.graphics.Insets
import androidx.core.view.WindowInsetsCompat
import androidx.test.ext.junit.runners.AndroidJUnit4
import app.tablepro.theme.TableProTheme
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.annotation.Config

@RunWith(AndroidJUnit4::class)
@Config(qualifiers = "w914dp-h411dp-land-mdpi")
class FormBarTest {
    @get:Rule
    val compose = createComposeRule()

    private var keyboard by mutableIntStateOf(0)

    @Test
    fun `the bar stays while a form is scrolled`() {
        show()

        compose.onNodeWithText("Field 2").performTouchInput { swipeUp(startY = bottom, endY = bottom - 200) }

        compose.onNodeWithText("Edit row 1").assertIsDisplayed()
    }

    @Test
    fun `it makes room for the field above the keyboard, and is back when that is gone`() {
        show()

        keyboard = 260
        compose.onNodeWithText("Edit row 1").assertIsNotDisplayed()

        keyboard = 0
        compose.onNodeWithText("Edit row 1").assertIsDisplayed()
    }

    private fun show() =
        compose.setContent {
            val insets =
                WindowInsetsCompat
                    .Builder()
                    .setInsets(WindowInsetsCompat.Type.ime(), Insets.of(0, 0, 0, keyboard))
                    .build()
            DeviceConfigurationOverride(DeviceConfigurationOverride.WindowInsets(insets)) { TableProTheme { Form() } }
        }

    @OptIn(ExperimentalMaterial3Api::class)
    @Composable
    private fun Form() {
        val scrolling = formBarScrolling()
        Scaffold(
            modifier = Modifier.nestedScroll(scrolling.nestedScrollConnection),
            topBar = { PageBar("Edit row 1", scrolling = scrolling) },
        ) { insets ->
            Column(Modifier.scrollingContent(insets)) {
                repeat(40) { Text("Field $it") }
            }
        }
    }
}
