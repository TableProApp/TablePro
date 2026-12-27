package app.tablepro.workspace

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isSelectable
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.test.ext.junit.runners.AndroidJUnit4
import app.tablepro.ffi.FailureCauseTag
import app.tablepro.ffi.SessionHealthTag
import app.tablepro.interop.TableProException
import app.tablepro.model.workspace.WorkspaceStatus
import app.tablepro.model.workspace.WorkspaceUiState
import app.tablepro.theme.TableProTheme
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class WorkspaceScreenTest {
    @get:Rule
    val compose = createComposeRule()

    private val asked = mutableListOf<String>()

    @Test
    fun `an open connection has its three sections`() {
        show(WorkspaceStatus.Connected(SessionHealthTag.Online))

        compose.onNodeWithText("Shop").assertIsDisplayed()
        compose.onNode(hasText("Objects") and isSelectable()).assertIsSelected()
        compose.onNode(hasText("History") and isSelectable()).performClick()
        compose.onNode(hasText("History") and isSelectable()).assertIsSelected()
    }

    @Test
    fun `a connect that failed can be tried again`() {
        show(WorkspaceStatus.Failed(TableProException.cancelled()))

        compose.onNodeWithText("Couldn’t connect").assertIsDisplayed()
        compose.onNodeWithText("Try again").performClick()

        assertEquals(listOf("connect"), asked)
    }

    @Test
    fun `a lost connection keeps the section and offers to reconnect`() {
        show(WorkspaceStatus.Connected(SessionHealthTag.Failed(FailureCauseTag.entries.first(), reason = null)))

        compose.onNode(hasText("Objects") and isSelectable()).assertIsDisplayed()
        compose.onNodeWithText("Reconnect").performClick()

        assertEquals(listOf("reconnect"), asked)
    }

    private fun show(status: WorkspaceStatus) =
        compose.setContent {
            TableProTheme {
                WorkspaceScreen(
                    WorkspaceUiState("Shop", status),
                    onBack = { asked += "back" },
                    onConnect = { asked += "connect" },
                    onReconnect = { asked += "reconnect" },
                )
            }
        }
}
