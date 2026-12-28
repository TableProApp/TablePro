package app.tablepro.workspace

import android.view.KeyEvent
import android.view.View
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material3.Text
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotDisplayed
import androidx.compose.ui.test.assertIsNotFocused
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isFocused
import androidx.compose.ui.test.isSelectable
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.requestFocus
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.width
import androidx.navigation3.runtime.NavEntry
import androidx.test.ext.junit.runners.AndroidJUnit4
import app.tablepro.common.failure
import app.tablepro.ffi.FailureCauseTag
import app.tablepro.ffi.HostKeyFailure
import app.tablepro.ffi.NetworkAddress
import app.tablepro.ffi.SessionHealthTag
import app.tablepro.interop.TableProException
import app.tablepro.model.workspace.WorkspaceStatus
import app.tablepro.model.workspace.WorkspaceUiState
import app.tablepro.navigation.Connections
import app.tablepro.theme.TableProTheme
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.annotation.Config
import org.robolectric.util.ReflectionHelpers
import org.robolectric.util.ReflectionHelpers.ClassParameter

@RunWith(AndroidJUnit4::class)
class WorkspaceScreenTest {
    @get:Rule
    val compose = createComposeRule()

    private val asked = mutableListOf<String>()
    private lateinit var view: View

    @Test
    fun `an open connection has its three sections`() {
        show(WorkspaceStatus.Connected(SessionHealthTag.Online))

        compose.onNode(hasText("Objects") and isSelectable()).assertIsSelected()
        compose.onNode(hasText("History") and isSelectable()).performClick()
        compose.onNode(hasText("History") and isSelectable()).assertIsSelected()
        compose.onNodeWithText("The History").assertIsDisplayed()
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

        val page = compose.onNodeWithText("The Objects").assertIsDisplayed().getUnclippedBoundsInRoot()
        val notice = compose.onNodeWithText("Reconnect").getUnclippedBoundsInRoot()
        assertTrue("the page does not move for it", page.top < notice.top && page.top == 0.dp)
        compose.onNodeWithText("Reconnect").performClick()

        assertEquals(listOf("reconnect"), asked)
    }

    @Test
    fun `a connect that failed leads to the settings`() {
        show(WorkspaceStatus.Failed(failure("driver.auth")))

        compose.onNodeWithText("Edit connection").performClick()

        assertEquals(listOf("edit"), asked)
    }

    @Test
    fun `a blocked local network names the address and asks for access`() {
        val blocked =
            failure("transport.local_network_blocked").info.copy(blocked = NetworkAddress("192.168.1.20", 5432u))
        show(WorkspaceStatus.Failed(TableProException(blocked)))

        compose.onNodeWithText("192.168.1.20:5432 is on your local network.", substring = true).assertIsDisplayed()
        compose.onNodeWithText("Allow").assertIsDisplayed()
        compose.onNodeWithText("Try again").assertDoesNotExist()
    }

    @Test
    fun `a changed SSH key stops, and is accepted only on purpose`() {
        val hostKey = HostKeyFailure("bastion.example.com", "ssh-ed25519", "SHA256:new", "known_hosts", 1u, true)
        val info = failure("transport.ssh", "ssh.host_key_changed").info.copy(hostKey = hostKey)
        show(WorkspaceStatus.Failed(TableProException(info)))

        compose.onNodeWithText("SHA256:new").assertIsDisplayed()
        compose.onNodeWithText("Try again").assertDoesNotExist()
        compose.onNodeWithText("Accept the new key").performClick()

        assertEquals(listOf("forget"), asked)
    }

    @Test
    fun `a new query is one tap away, but not without a connection`() {
        show(WorkspaceStatus.Connected(SessionHealthTag.Online))
        compose.onNodeWithContentDescription("New query").performClick()

        assertEquals(listOf("new query"), asked)
    }

    @Test
    fun `without a connection there is nothing to write a query for`() {
        show(WorkspaceStatus.Disconnected)

        compose.onNodeWithContentDescription("New query").assertDoesNotExist()
    }

    @Test
    @Config(qualifiers = "w411dp-h914dp")
    fun `on a phone a page has the room of the sections`() {
        show(WorkspaceStatus.Connected(SessionHealthTag.Online), depth = 2)

        val section = compose.onNode(hasText("Queries") and isSelectable()).assertIsNotDisplayed()
        section.requestFocus()
        section.assertIsNotFocused()
    }

    @Test
    @Config(qualifiers = "w914dp-h411dp-land")
    fun `on a phone on its side the sections are beside the pages`() {
        show(WorkspaceStatus.Connected(SessionHealthTag.Online), depth = 2)

        compose.onNode(hasText("Queries") and isSelectable()).assertIsDisplayed()
    }

    @Test
    @Config(qualifiers = "w700dp-h900dp")
    fun `in a rail the button for a new query is an icon in its middle`() {
        show(WorkspaceStatus.Connected(SessionHealthTag.Online))

        // Material also makes one that it never places.
        val button = compose.onAllNodesWithContentDescription("New query")[0].getUnclippedBoundsInRoot()
        val page = compose.onNodeWithText("The Objects").getUnclippedBoundsInRoot()
        assertEquals("only the icon", 56.dp, button.width)
        assertEquals("in the middle", page.left, button.left + button.right)
    }

    @Test
    @Config(qualifiers = "w700dp-h900dp")
    fun `a rail stays beside a page`() {
        show(WorkspaceStatus.Connected(SessionHealthTag.Online), depth = 2)

        compose.onNode(hasText("Queries") and isSelectable()).assertIsDisplayed()
    }

    @Test
    fun `the key for a new query works with nothing focused, and only once connected`() {
        show(WorkspaceStatus.Connected(SessionHealthTag.Online))
        compose.onNode(isFocused()).assertDoesNotExist()

        pressCtrlN()

        assertEquals(listOf("new query"), asked)
    }

    @Test
    fun `without a connection the key for a new query does nothing`() {
        show(WorkspaceStatus.Disconnected)

        pressCtrlN()

        assertEquals(emptyList<String>(), asked)
    }

    /** What the window does with a key that nothing in it took. Sent whole, Robolectric gives something the focus first. */
    private fun pressCtrlN() {
        val key = KeyEvent(0, 0, KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_N, 0, KeyEvent.META_CTRL_ON)
        compose.runOnUiThread {
            val event = ClassParameter.from(KeyEvent::class.java, key)
            ReflectionHelpers.callInstanceMethod<View?>(view.rootView, "dispatchUnhandledKeyEvent", event)
        }
        compose.waitForIdle()
    }

    /** Each section shows its own name, as the page its list would be. */
    private fun pages(
        section: WorkspaceSection,
        depth: Int,
    ) = SectionPages(List(depth) { NavEntry(Connections, it) { Text("The ${section.name}") } }, onBack = {})

    private fun show(
        status: WorkspaceStatus,
        depth: Int = 1,
    ) = compose.setContent {
        view = LocalView.current
        val lists = WorkspaceSection.entries.associateWith { rememberLazyListState() }
        var current by remember { mutableStateOf(WorkspaceSection.Objects) }
        TableProTheme {
            WorkspaceScreen(
                uiState = WorkspaceUiState(shopConnection, status),
                sections =
                    Sections(WorkspaceSection.entries.associateWith { pages(it, depth) }, lists) {
                        asked += "new query"
                    },
                current = current,
                onSelect = { current = it },
                onBack = { asked += "back" },
                onConnect = { asked += "connect" },
                onReconnect = { asked += "reconnect" },
                onForgetHostKey = { asked += "forget" },
                onEdit = { asked += "edit" },
            )
        }
    }
}
