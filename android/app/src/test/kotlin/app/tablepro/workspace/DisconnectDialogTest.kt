package app.tablepro.workspace

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.test.ext.junit.runners.AndroidJUnit4
import app.tablepro.model.query.TransactionEnd
import app.tablepro.model.workspace.DisconnectQuestion
import app.tablepro.theme.TableProTheme
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class DisconnectDialogTest {
    @get:Rule
    val compose = createComposeRule()

    private val answers = mutableListOf<String>()

    @Test
    fun `an open transaction is committed or rolled back by the person`() {
        show(DisconnectQuestion.Transactions(count = 1, canCommit = true))
        compose.onNodeWithText("Shop", substring = true).assertIsDisplayed()
        compose.onNodeWithText("Commit").performClick()
        compose.onNodeWithText("Roll back").performClick()
        compose.onNodeWithText("Cancel").performClick()

        assertEquals(listOf("end true", "end false", "cancel"), answers)
    }

    @Test
    fun `a failed transaction cannot be committed`() {
        show(DisconnectQuestion.Transactions(count = 2, canCommit = false))

        compose.onNodeWithText("Commit").assertDoesNotExist()
    }

    @Test
    fun `a query that runs is stopped only on purpose`() {
        show(DisconnectQuestion.Running)
        compose.onNodeWithText("Stop and disconnect").performClick()

        assertEquals(listOf("disconnect"), answers)
    }

    @Test
    fun `a commit nobody knows the end of is not called rolled back`() {
        show(DisconnectQuestion.NotEnded(TransactionEnd.Lost(isUnknown = true)))

        compose.onNodeWithText("It’s not known whether the transaction was committed.", substring = true).assertExists()
        compose.onNodeWithText("rolled back", substring = true).assertDoesNotExist()
    }

    private fun show(question: DisconnectQuestion) =
        compose.setContent {
            TableProTheme {
                DisconnectDialog(
                    connectionName = "Shop",
                    question = question,
                    actions =
                        DisconnectActions(
                            onDisconnect = { answers += "disconnect" },
                            onEnd = { answers += "end $it" },
                            onDismiss = { answers += "cancel" },
                        ),
                )
            }
        }
}
