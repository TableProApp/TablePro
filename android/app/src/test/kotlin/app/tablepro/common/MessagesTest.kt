package app.tablepro.common

import androidx.compose.material3.SnackbarHost
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class MessagesTest {
    @get:Rule
    val compose = createComposeRule()

    private lateinit var messages: Messages
    private val asked = mutableListOf<String>()

    @Test
    fun `a newer message takes the place of the last, and its action is done`() {
        show()
        compose.runOnIdle { messages.show("First") }
        compose.runOnIdle { messages.show("Second", "Open") { asked += "open" } }

        compose.onNodeWithText("First").assertDoesNotExist()
        compose.onNodeWithText("Open").performClick()
        compose.waitForIdle()

        assertEquals(listOf("open"), asked)
    }

    @Test
    fun `a message goes when the person goes on`() {
        show()
        compose.runOnIdle { messages.show("Saved", "Open") }
        compose.onNodeWithText("Saved").assertIsDisplayed()

        compose.runOnIdle { messages.clear() }

        compose.onNodeWithText("Saved").assertDoesNotExist()
    }

    private fun show() =
        compose.setContent {
            messages = rememberMessages()
            SnackbarHost(messages.host)
        }
}
