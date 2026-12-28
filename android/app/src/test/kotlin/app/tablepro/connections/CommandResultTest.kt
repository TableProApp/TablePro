package app.tablepro.connections

import androidx.compose.material3.SnackbarHost
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.test.ext.junit.runners.AndroidJUnit4
import app.tablepro.common.failure
import app.tablepro.common.rememberMessages
import app.tablepro.model.connections.CommandOutcome
import app.tablepro.model.connections.ConnectionCommand
import app.tablepro.model.connections.ConnectionItem
import app.tablepro.model.files.FileException
import app.tablepro.model.files.FileProblem
import app.tablepro.theme.TableProTheme
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class CommandResultTest {
    @get:Rule
    val compose = createComposeRule()

    private val notes = ConnectionItem("2", "Notes", "sqlite", "SQLite", "notes.sqlite", isFile = true)
    private val replaced = mutableListOf<String>()
    private var outcome by mutableStateOf<CommandOutcome?>(null)

    @Test
    fun `a copy that was saved says so, and the message outlasts the result`() {
        show(CommandOutcome.CopySaved("Notes"))

        compose.onNodeWithText("Copy of “Notes” saved").assertIsDisplayed()
        assertEquals(null, outcome)
    }

    @Test
    fun `an original that changed is only replaced on purpose`() {
        show(CommandOutcome.OriginalChanged(notes))

        compose.onNodeWithText("The original file has changed").assertIsDisplayed()
        assertEquals(emptyList<String>(), replaced)
        compose.onNodeWithText("Replace file").performClick()

        assertEquals(listOf("Notes"), replaced)
        assertEquals(null, outcome)
    }

    @Test
    fun `an original left half written says so, and is written again on purpose`() {
        show(CommandOutcome.OriginalUnfinished(notes, FileException(FileProblem.NoSpace, isPartial = true)))

        compose.onNodeWithText("The original file is incomplete").assertIsDisplayed()
        compose.onNodeWithText("All of it is still in this app.", substring = true).assertIsDisplayed()
        compose.onNodeWithText("Save back again").performClick()

        assertEquals(listOf("Notes"), replaced)
    }

    @Test
    fun `a failure names the connection and stays until it is closed`() {
        show(CommandOutcome.Failed(ConnectionCommand.Delete, "Notes", failure("storage.write")))

        compose.onNodeWithText("Couldn’t delete “Notes”").assertIsDisplayed()
        compose.onNodeWithText("Close").performClick()

        assertEquals(null, outcome)
    }

    private fun show(result: CommandOutcome) {
        outcome = result
        compose.setContent {
            val messages = rememberMessages()
            TableProTheme {
                SnackbarHost(messages.host)
                CommandResult(outcome, messages, onShow = { outcome = null }, onReplace = { replaced += it.name })
            }
        }
    }
}
