package app.tablepro.model.workspace

import app.tablepro.ffi.SessionHealthTag
import app.tablepro.interop.DatabaseSession
import app.tablepro.interop.Prompter
import app.tablepro.interop.TableProCore
import app.tablepro.interop.hostCore
import app.tablepro.interop.sqliteConnection
import app.tablepro.model.MainDispatcherRule
import app.tablepro.model.session.SessionStore
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File
import kotlin.time.Duration.Companion.seconds

class WorkspaceViewModelTest {
    @get:Rule
    val main = MainDispatcherRule()

    @get:Rule
    val folder = TemporaryFolder()

    private val process = CoroutineScope(SupervisorJob() + Dispatchers.Default)
    private val noQuestions = Prompter { error("nothing should be asked") }
    private lateinit var core: TableProCore
    private lateinit var sessions: SessionStore<DatabaseSession>
    private lateinit var file: File

    @Before
    fun start() {
        core = hostCore(folder.newFolder())
        sessions = SessionStore(process) { id, database -> core.sessions.connect(id, noQuestions, database) }
        file = File(folder.root, "people.sqlite")
    }

    @After
    fun stop() = process.cancel()

    @Test
    fun `opening a workspace connects and shows the connection's name`() =
        runBlocking<Unit> {
            core.sessions.openFile(file.path, create = true).close()
            val workspace = open()

            val state = workspace.reach { it.connection != null && it.status is WorkspaceStatus.Connected }

            assertEquals("People", state.connection?.name)
            assertEquals("people.sqlite", state.connection?.address)
            assertEquals(WorkspaceStatus.Connected(SessionHealthTag.Online), state.status)
        }

    @Test
    fun `an open connection says what it reached, until that is closed`() =
        runBlocking<Unit> {
            core.sessions.openFile(file.path, create = true).close()
            val workspace = open()
            workspace.reach { it.status is WorkspaceStatus.Connected }

            workspace.showInfo()
            val server = workspace.reach { it.info != null }.info?.server
            assertEquals("SQLite", server?.product)
            assertTrue(server?.version.orEmpty(), server?.version.orEmpty().startsWith("3."))

            workspace.closeInfo()
            workspace.reach { it.info == null }
        }

    @Test
    fun `a connection that fails says why, and connects on the next try`() =
        runBlocking<Unit> {
            val workspace = open()
            val failed = workspace.reach { it.status is WorkspaceStatus.Failed }.status as WorkspaceStatus.Failed
            assertTrue(failed.error.code, failed.error.code.startsWith("driver."))

            core.sessions.openFile(file.path, create = true).close()
            workspace.connect()

            workspace.reach { it.status is WorkspaceStatus.Connected }
        }

    private suspend fun open(): WorkspaceViewModel {
        val record = core.library.save(sqliteConnection("People", file))
        return WorkspaceViewModel(record.id, CompletableDeferred(core), sessions)
    }

    private suspend fun WorkspaceViewModel.reach(state: (WorkspaceUiState) -> Boolean) =
        withTimeout(10.seconds) { uiState.first(state) }
}
