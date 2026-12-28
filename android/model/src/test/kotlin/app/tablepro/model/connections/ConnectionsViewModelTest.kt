package app.tablepro.model.connections

import androidx.lifecycle.SavedStateHandle
import app.cash.turbine.test
import app.tablepro.ffi.ConnectionRecord
import app.tablepro.interop.DatabaseSession
import app.tablepro.interop.Environment
import app.tablepro.interop.Prompter
import app.tablepro.interop.TableProCore
import app.tablepro.interop.TableProException
import app.tablepro.interop.hostCore
import app.tablepro.interop.sqliteConnection
import app.tablepro.model.MainDispatcherRule
import app.tablepro.model.background.RunningWrites
import app.tablepro.model.files.AppFiles
import app.tablepro.model.files.DatabaseCopies
import app.tablepro.model.files.FileKind
import app.tablepro.model.files.FolderDocuments
import app.tablepro.model.session.SessionState
import app.tablepro.model.session.SessionStore
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File
import kotlin.time.Duration.Companion.seconds

class ConnectionsViewModelTest {
    @get:Rule
    val main = MainDispatcherRule()

    @get:Rule
    val folder = TemporaryFolder()

    private val starting = CompletableDeferred<TableProCore>()
    private val process = CoroutineScope(SupervisorJob() + Dispatchers.Default)
    private val noQuestions = Prompter { error("nothing should be asked") }
    private val documents = FolderDocuments()
    private val sessions =
        SessionStore<DatabaseSession>(process) { id, _ -> starting.await().sessions.connect(id, noQuestions) }
    private lateinit var files: AppFiles

    @Before
    fun start() {
        files = AppFiles(folder.newFolder("storage"), folder.newFolder("staging"), documents)
    }

    @After
    fun stop() = process.cancel()

    @Test
    fun `the list loads once the core has started and follows the library`() =
        runBlocking<Unit> {
            val core = hostCore(folder.newFolder())
            viewModel().uiState.test {
                assertSame(ConnectionsUiState.Loading, awaitItem())

                starting.complete(core)
                assertEquals(ConnectionsUiState.Loaded(emptyList()), awaitItem())

                val file = sqliteConnection("People", File(folder.root, "people.sqlite"))
                core.library.save(file, environment = Environment.Production)
                assertEquals(
                    listOf(
                        ConnectionItem(
                            file.id,
                            "People",
                            "sqlite",
                            "SQLite",
                            "people.sqlite",
                            isFile = true,
                            database = file.database,
                            environment = Environment.Production,
                        ),
                    ),
                    loaded(awaitItem()).connections,
                )
                core.library.save(server(file))
                assertEquals(
                    ConnectionItem(
                        SERVER_ID,
                        "Shop",
                        "postgres",
                        "PostgreSQL",
                        "[::1]:5432",
                        color = ConnectionColor.Teal,
                    ),
                    loaded(awaitItem()).connections.single { it.id == SERVER_ID },
                )
            }
        }

    @Test
    fun `the connection opened last comes first`() =
        runBlocking<Unit> {
            val core = hostCore(folder.newFolder()).also(starting::complete)
            val ids = listOf("A", "B", "C").map { save(core, it).id }
            val connections = viewModel()

            sessions.connect(ids[1])
            connections.reach { it.connections.firstOrNull()?.id == ids[1] }
            // The core keeps the time to the millisecond.
            delay(5)
            sessions.connect(ids[2])

            val shown = connections.reach { it.connections.firstOrNull()?.id == ids[2] }
            assertEquals(listOf("C", "B", "A"), shown.connections.map { it.name })
        }

    @Test
    fun `a search looks at every word in the name, the engine and the address`() =
        runBlocking<Unit> {
            val core = hostCore(folder.newFolder()).also(starting::complete)
            val file = save(core, "People")
            core.library.save(server(file))
            val connections = viewModel()

            connections.search("postgres ::1")
            assertEquals(listOf("Shop"), connections.reach { it.query == "postgres ::1" }.shown.map { it.name })

            connections.search("nothing")
            val filtered = connections.reach { it.query == "nothing" }
            assertEquals(0 to 2, filtered.shown.size to filtered.connections.size)
        }

    @Test
    fun `deleting closes the session and removes the file, unless a duplicate has it too`() =
        runBlocking<Unit> {
            val core = hostCore(folder.newFolder()).also(starting::complete)
            val record = save(core, "People")
            val connections = viewModel()
            sessions.connect(record.id)

            connections.duplicate(connections.reach { it.connections.size == 1 }.connections.single(), "People")
            val both = connections.reach { it.connections.size == 2 }.connections
            assertEquals(setOf("People", "People 2"), both.map { it.name }.toSet())
            withTimeout(10.seconds) { connections.outcome.first { it == CommandOutcome.Duplicated("People 2") } }
            connections.outcomeShown()

            connections.toggleSelected(record.id)
            connections.reach { it.selected == setOf(record.id) }
            connections.delete(both.filter { it.id == record.id })
            val left = connections.reach { it.connections.size == 1 }
            assertFalse(left.isSelecting)
            assertSame(SessionState.Closed, sessions.state(record.id).value)
            assertTrue(File(record.database).exists())

            connections.delete(left.connections)
            connections.reach { it.connections.isEmpty() }
            withTimeout(10.seconds) { while (File(record.database).exists()) delay(10) }
        }

    @Test
    fun `saving back asks again once the original changed`() =
        runBlocking<Unit> {
            val core = hostCore(folder.newFolder()).also(starting::complete)
            save(core, "People")
            val connections = viewModel()
            val item = connections.reach { it.connections.size == 1 }.connections.single()
            assertTrue(connections.canSaveBack(item))

            connections.saveBack(item)
            assertEquals(CommandOutcome.SavedBack("People"), connections.outcome.first { it != null })
            connections.outcomeShown()

            File(folder.root, "People.sqlite").appendText("changed")
            connections.saveBack(item)
            assertEquals(CommandOutcome.OriginalChanged(item), connections.outcome.first { it != null })
        }

    @Test
    fun `a copy that has nowhere to go says which command failed`() =
        runBlocking<Unit> {
            val core = hostCore(folder.newFolder()).also(starting::complete)
            save(core, "People")
            val connections = viewModel()
            val item = connections.reach { it.connections.size == 1 }.connections.single()
            File(folder.root, "People.sqlite").delete()

            connections.saveBack(item)

            val failed = connections.outcome.first { it != null } as CommandOutcome.Failed
            assertEquals(ConnectionCommand.SaveBack to "People", failed.command to failed.name)
        }

    @Test
    fun `a core that cannot start is shown, not thrown`() =
        runBlocking<Unit> {
            val error = TableProException.cancelled()
            starting.completeExceptionally(error)

            val state = viewModel().uiState.first { it != ConnectionsUiState.Loading }

            assertEquals(error.code, (state as ConnectionsUiState.Failed).error.code)
        }

    @Test
    fun `a library that could not be read is read again on the next try`() =
        runBlocking<Unit> {
            val storage = folder.newFolder()
            starting.complete(hostCore(storage))
            val inTheWay = File(storage, "connections.json").also { it.mkdirs() }
            val connections = viewModel()
            connections.uiState.first { it is ConnectionsUiState.Failed }

            inTheWay.delete()
            connections.retry()

            withTimeout(10.seconds) { connections.uiState.first { it == ConnectionsUiState.Loaded(emptyList()) } }
        }

    private fun viewModel() =
        ConnectionsViewModel(
            SavedStateHandle(),
            starting,
            sessions,
            files,
            DatabaseCopies(starting, sessions, files, documents, RunningWrites()),
            process,
        )

    /** A database the app copied in from a document of the same name. */
    private suspend fun save(
        core: TableProCore,
        name: String,
    ): ConnectionRecord {
        val document = File(folder.root, "$name.sqlite")
        core.sessions.openFile(document.path, create = true).close()
        val staged = files.stage(document.path)
        val path = files.keep(staged.file.path, FileKind.Database, staged.origin)
        return core.library.save(sqliteConnection(name, File(path)))
    }

    private fun server(like: ConnectionRecord) =
        like.copy(
            id = SERVER_ID,
            name = "Shop",
            driverId = "postgres",
            host = "::1",
            port = 5432u,
            database = "",
            color = "teal",
        )

    private suspend fun ConnectionsViewModel.reach(state: (ConnectionsUiState.Loaded) -> Boolean) =
        withTimeout(10.seconds) {
            uiState.first { it is ConnectionsUiState.Loaded && state(it) } as ConnectionsUiState.Loaded
        }

    private fun loaded(state: ConnectionsUiState) = state as ConnectionsUiState.Loaded

    private companion object {
        const val SERVER_ID = "0b7cb1a5-3f3c-4f0a-a3f0-9d1f8f0f6a51"
    }
}
