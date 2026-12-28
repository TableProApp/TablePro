package app.tablepro.connections.form

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTextReplacement
import androidx.test.ext.junit.runners.AndroidJUnit4
import app.tablepro.common.failure
import app.tablepro.ffi.DriverInfo
import app.tablepro.ffi.NetworkAddress
import app.tablepro.interop.TableProException
import app.tablepro.interop.hostCore
import app.tablepro.model.connections.form.ConnectionDraft
import app.tablepro.model.connections.form.ConnectionFormUiState
import app.tablepro.model.connections.form.DraftDatabase
import app.tablepro.model.connections.form.FormSecrets
import app.tablepro.model.connections.form.TestStatus
import app.tablepro.theme.TableProTheme
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class ConnectionFormScreenTest {
    @get:Rule
    val compose = createComposeRule()

    @get:Rule
    val folder = TemporaryFolder()

    private val done = mutableListOf<String>()
    private var form by mutableStateOf<ConnectionFormUiState?>(null)

    @Test
    fun `a server form checks its fields where they are`() {
        show("postgres")

        field("Host").performTextInput("not a host")
        field("Port").performTextReplacement("99999")
        compose.onNodeWithText("Save").performClick()

        compose.onNodeWithText("Enter only a host name or an IP address").assertIsDisplayed()
        compose.onNodeWithText("Enter a number from 1 to 65535").assertIsDisplayed()
    }

    @Test
    fun `the tunnel's fields are there while it is on`() {
        show("postgres")

        field("SSH host").assertDoesNotExist()
        compose.onNodeWithText("Connect through SSH").performScrollTo().performClick()
        field("SSH host").performScrollTo().assertIsDisplayed()
        field("SSH password").performScrollTo().assertIsDisplayed()
        compose.onNodeWithText("Private key").performScrollTo().performClick()
        compose.onNodeWithText("No key chosen").performScrollTo().assertIsDisplayed()
        field("SSH password").assertDoesNotExist()
    }

    @Test
    fun `an engine with files has no server fields, and an empty database no test`() {
        show("sqlite")

        field("Host").assertDoesNotExist()
        compose.onNodeWithText("Test connection").performScrollTo().assertIsDisplayed()
        edit { it.copy(draft = it.draft.copy(file = DraftDatabase.Empty)) }

        compose.onNodeWithText("TablePro creates an empty database in the app when you save.").assertExists()
        compose.onNodeWithText("Test connection").assertDoesNotExist()
    }

    @Test
    fun `a picked file says that it is a copy and what may be missing`() {
        show("sqlite")
        val picked =
            DraftDatabase.Picked("/files/shop.db", "shop.db", 4096, "content://shop", "digest", true, true, true)

        edit { it.copy(draft = it.draft.copy(file = picked)) }

        compose.onNodeWithText("This is TablePro’s own copy.", substring = true).assertExists()
        compose.onNodeWithText("-wal", substring = true).assertExists()
        field("Encryption key").assertExists()
    }

    @Test
    fun `leaving with changes asks first`() {
        show("postgres")

        field("Host").performTextInput("db.example.com")
        compose.onNodeWithContentDescription("Close").performClick()
        compose.onNodeWithText("Keep editing").performClick()
        assertTrue(done.isEmpty())

        compose.onNodeWithContentDescription("Close").performClick()
        compose.onNodeWithText("Discard").performClick()
        assertEquals(listOf("discard"), done)
    }

    @Test
    fun `leaving an untouched form does not ask`() {
        show("postgres")

        compose.onNodeWithContentDescription("Close").performClick()

        assertEquals(listOf("close"), done)
    }

    @Test
    fun `a test says what came of it`() {
        show("postgres")

        edit { it.copy(test = TestStatus.Passed(emptyList())) }
        compose.onNodeWithText("Connected. These settings work.").performScrollTo().assertIsDisplayed()

        val blocked = failure("transport.local_network_blocked").info.copy(blocked = NetworkAddress("10.0.0.5", 5432u))
        edit { it.copy(test = TestStatus.Failed(TableProException(blocked))) }
        compose.onNodeWithText("Allow").performScrollTo().assertIsDisplayed()
    }

    private fun field(label: String) = compose.onNode(hasText(label) and hasSetTextAction())

    private fun edit(change: (ConnectionFormUiState.Editing) -> ConnectionFormUiState.Editing) {
        form = change(form as ConnectionFormUiState.Editing)
    }

    private fun show(engineId: String) {
        val engine: DriverInfo = hostCore(folder.newFolder()).engines.first { it.id == engineId }
        val start = ConnectionDraft.new(engine)
        form = ConnectionFormUiState.Editing(start, engine, isNew = true)

        fun check() = edit { it.copy(problems = it.draft.problems(engine)) }
        val actions =
            FormActions(
                secrets = FormSecrets(),
                change = { change ->
                    edit { it.copy(draft = change(it.draft), isChanged = change(it.draft) != start) }
                },
                test = ::check,
                save = ::check,
            )
        compose.setContent {
            TableProTheme {
                form?.let {
                    ConnectionFormScreen(
                        it,
                        actions,
                        onClose = { done += "close" },
                        onDiscard = { done += "discard" },
                        onRetry = { done += "retry" },
                    )
                }
            }
        }
    }
}
