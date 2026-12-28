package app.tablepro.prompts

import androidx.compose.runtime.getValue
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.test.ext.junit.runners.AndroidJUnit4
import app.tablepro.ffi.PromptFieldInfo
import app.tablepro.ffi.PromptPurposeTag
import app.tablepro.ffi.PromptReasonTag
import app.tablepro.ffi.PromptRequest
import app.tablepro.interop.PromptReply
import app.tablepro.model.prompts.PromptQueue
import app.tablepro.model.prompts.Question
import app.tablepro.theme.TableProTheme
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class PromptDialogTest {
    @get:Rule
    val compose = createComposeRule()

    private val scope = CoroutineScope(Dispatchers.Unconfined)
    private val queue = PromptQueue()
    private val asked = mutableSetOf<Question>()
    private val replies = mutableListOf<PromptReply>()

    @After
    fun tearDown() = scope.cancel()

    @Test
    fun `a password goes back, and can be kept`() {
        ask(password(PromptReasonTag.NotStored))

        compose.onNodeWithText("For app@db.example.com").assertIsDisplayed()
        compose.onNode(hasSetTextAction()).performTextInput("s3cret")
        compose.onNodeWithText("Save it on this device").performClick()
        compose.onNodeWithText("Connect").performClick()

        assertEquals(listOf(listOf("s3cret")), asked.map { it.typed })
        assertTrue(replies.single() is PromptReply.Submitted)
    }

    @Test
    fun `a wrong password is asked for again in an empty field`() {
        ask(password(PromptReasonTag.NotStored), password(PromptReasonTag.Rejected))

        compose.onNode(hasSetTextAction()).performTextInput("wrong")
        compose.onNodeWithText("Connect").performClick()

        compose.onNodeWithText("That didn’t work for app@db.example.com. Try again.").assertIsDisplayed()
        compose.onNodeWithText("Connect").performClick()
        assertEquals(listOf(listOf("wrong"), listOf("")), asked.map { it.typed })
    }

    @Test
    fun `an SSH server names its own question`() {
        ask(
            PromptRequest(
                PromptPurposeTag.SshKeyboardInteractive("Two-factor login", "Open your authenticator app."),
                "deploy@bastion",
                listOf(PromptFieldInfo("Verification code:", secret = false)),
                offerRemember = false,
            ),
        )

        compose.onNodeWithText("Two-factor login").assertIsDisplayed()
        compose.onNodeWithText("Open your authenticator app.").assertIsDisplayed()
        compose.onNodeWithText("Verification code:").assertIsDisplayed()
        compose.onNodeWithText("Save it on this device").assertDoesNotExist()
    }

    @Test
    fun `an unknown server shows its key and is only trusted on purpose`() {
        ask(
            PromptRequest(
                PromptPurposeTag.SshHostKey("bastion.example.com", "ssh-ed25519", "SHA256:abc"),
                "bastion.example.com",
                emptyList(),
                offerRemember = false,
            ),
        )

        compose.onNodeWithText("SHA256:abc").assertIsDisplayed()
        compose.onNodeWithText("Cancel").performClick()

        assertEquals(listOf(PromptReply.Dismissed), replies)
    }

    private fun password(reason: PromptReasonTag) =
        PromptRequest(
            PromptPurposeTag.DatabasePassword(reason),
            "app@db.example.com",
            listOf(PromptFieldInfo("Password", secret = true)),
            offerRemember = true,
        )

    private fun ask(vararg requests: PromptRequest) {
        scope.launch { requests.forEach { replies += queue.on("1").ask(it) } }
        compose.setContent {
            val questions by queue.questions.collectAsStateWithLifecycle()
            asked += questions
            TableProTheme { questions.firstOrNull()?.let { PromptDialog(it) } }
        }
    }
}
