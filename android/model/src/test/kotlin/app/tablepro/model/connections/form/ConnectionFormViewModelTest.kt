package app.tablepro.model.connections.form

import androidx.lifecycle.SavedStateHandle
import app.tablepro.ffi.TlsModeTag
import app.tablepro.interop.DatabaseSession
import app.tablepro.interop.Environment
import app.tablepro.interop.Prompter
import app.tablepro.interop.SavedConnection
import app.tablepro.interop.TableProCore
import app.tablepro.interop.TableProException
import app.tablepro.interop.hostCore
import app.tablepro.model.MainDispatcherRule
import app.tablepro.model.background.RunningWrites
import app.tablepro.model.files.AppFiles
import app.tablepro.model.files.DatabaseCopies
import app.tablepro.model.files.FileException
import app.tablepro.model.files.FileProblem
import app.tablepro.model.files.FolderDocuments
import app.tablepro.model.prompts.PromptQueue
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
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File
import java.net.ServerSocket
import kotlin.time.Duration.Companion.seconds

class ConnectionFormViewModelTest {
    @get:Rule
    val main = MainDispatcherRule()

    @get:Rule
    val folder = TemporaryFolder()

    private val process = CoroutineScope(SupervisorJob() + Dispatchers.Default)
    private val noQuestions = Prompter { error("nothing should be asked") }
    private val prompts = PromptQueue()
    private lateinit var core: TableProCore
    private lateinit var storage: File
    private lateinit var staging: File
    private lateinit var files: AppFiles
    private lateinit var copies: DatabaseCopies
    private lateinit var sessions: SessionStore<DatabaseSession>

    @Before
    fun start() {
        core = hostCore(folder.newFolder("core"))
        storage = folder.newFolder("storage")
        staging = folder.newFolder("staging")
        val documents = FolderDocuments()
        files = AppFiles(storage, staging, documents)
        sessions = SessionStore(process) { id, _ -> core.sessions.connect(id, noQuestions) }
        copies = DatabaseCopies(CompletableDeferred(core), sessions, files, documents, RunningWrites())
    }

    @After
    fun stop() = process.cancel()

    @Test
    fun `a server is saved once its fields are right`() =
        runBlocking<Unit> {
            val form = form(NEW_SERVER)
            form.editing()

            form.save()
            assertEquals(mapOf(FormField.Host to FieldProblem.Required), form.editing().problems)

            form.change { it.copy(host = "db.example.com", environment = Environment.Production) }
            assertEquals(emptyMap<FormField, FieldProblem>(), form.editing().problems)
            form.save()

            val saved = form.saved()
            assertEquals("db.example.com" to true, saved.name to saved.isNew)
            assertEquals(Environment.Production, connections().single().environment)
        }

    @Test
    fun `a picked database is copied into the app and opens from there`() =
        runBlocking<Unit> {
            val form = form(NEW_FILE)
            val document = database("Shop.db")

            form.pickDatabase(document)
            val picked = form.reach { it.copying == null && it.draft.file != null }.draft.file as DraftDatabase.Picked
            assertFalse(picked.needsKey)
            form.save()

            val saved = form.saved()
            val path = connections().single().record.database
            assertEquals("Shop", saved.name)
            assertTrue(path.startsWith(storage.path))
            assertEquals(document, files.origin(path)?.uri)
            core.sessions.connect(saved.connectionId, noQuestions).close()
        }

    @Test
    fun `a second copy of a file gets a name of its own`() =
        runBlocking<Unit> {
            val document = database("Shop.db")

            repeat(2) {
                val form = form(NEW_FILE)
                form.pickDatabase(document)
                form.reach { it.draft.file != null }
                form.save()
                form.saved()
            }

            assertEquals(setOf("Shop", "Shop 2"), connections().map { it.record.name }.toSet())
        }

    @Test
    fun `an encrypted database is saved with the key that opens it, and no other`() =
        runBlocking<Unit> {
            val form = form(NEW_FILE)
            form.pickDatabase(database("Secret.db", key = "right"))
            form.reach { (it.draft.file as? DraftDatabase.Picked)?.needsKey == true }

            form.setSecret(SecretField.Database, "wrong")
            form.save()
            val refused = form.reach { it.refused.isNotEmpty() }.refused
            assertEquals("driver.file_key_refused", (refused[FormField.FileKey] as TableProException).code)

            form.setSecret(SecretField.Database, "right")
            form.save()

            core.sessions.connect(form.saved().connectionId, noQuestions).close()
        }

    @Test
    fun `a new database is named after its connection`() =
        runBlocking<Unit> {
            val form = form(NEW_FILE)
            form.editing()

            form.makeNewDatabase()
            form.change { it.copy(name = "Notes") }
            form.save()
            form.saved()

            assertTrue(File(connections().single().record.database).name.startsWith("Notes."))
        }

    @Test
    fun `a file that is no database says so at its field`() =
        runBlocking<Unit> {
            val form = form(NEW_FILE)

            form.pickDatabase(folder.newFile("notes.txt").apply { writeText("notes") }.path)

            val refused = form.reach { it.refused.isNotEmpty() }
            assertEquals("driver.not_a_database", (refused.refused[FormField.File] as TableProException).code)
            assertNull(refused.draft.file)
        }

    @Test
    fun `a certificate must be one`() =
        runBlocking<Unit> {
            val form = form(NEW_SERVER)

            form.pasteCaFile("hello")
            val refused = form.reach { it.refused.isNotEmpty() }.refused[FormField.CaFile]
            assertEquals(FileProblem.NotACertificate, (refused as FileException).problem)

            form.pasteCaFile("-----BEGIN CERTIFICATE-----\nMIIB\n-----END CERTIFICATE-----")
            assertNotNull(form.reach { it.draft.caFile != null }.draft.caFile)
        }

    @Test
    fun `an edit that was thrown away leaves no file`() =
        runBlocking<Unit> {
            val form = form(NEW_FILE)
            form.pickDatabase(database("Shop.db"))
            form.reach { it.draft.file != null }

            form.makeNewDatabase()

            withTimeout(10.seconds) { while (stagedFiles().isNotEmpty()) delay(10) }
        }

    @Test
    fun `text comes back after Android ends the app, and passwords do not`() =
        runBlocking<Unit> {
            val savedState = SavedStateHandle()
            val before = form(NEW_SERVER, savedState)
            before.editing()
            before.change { it.copy(host = "db.example.com") }
            before.setSecret(SecretField.Database, "hunter2")

            assertTrue(savedState.keys().none { "hunter2" in savedState.get<Any>(it).toString() })
            val after = form(NEW_SERVER, savedState)

            val form = after.editing()
            assertEquals("db.example.com", form.draft.host)
            assertTrue(form.lostSecrets && form.isChanged)
            assertEquals("", after.secrets.database)
        }

    @Test
    fun `the port changes the encryption only until someone picks one`() =
        runBlocking<Unit> {
            val form = form(NEW_SERVER)
            form.editing()

            form.chooseTlsMode(TlsModeTag.DISABLE)
            form.change { it.copy(port = "6543") }

            assertEquals(TlsModeTag.DISABLE, form.editing().draft.tlsMode)
        }

    @Test
    fun `a test says what the server's address did, and any change clears it`() =
        runBlocking<Unit> {
            val closedPort = ServerSocket(0).use { it.localPort }
            val form = form(NEW_SERVER)
            form.editing()
            form.change { it.copy(host = "127.0.0.1", port = "$closedPort") }
            form.setSecret(SecretField.Database, "any")

            form.test()
            val failed = form.reach { it.test is TestStatus.Failed }.test as TestStatus.Failed
            assertEquals("transport.refused", failed.error.code)

            form.change { it.copy(host = "localhost") }
            assertEquals(TestStatus.Idle, form.editing().test)
        }

    @Test
    fun `a database file passes a test before it is saved`() =
        runBlocking<Unit> {
            val form = form(NEW_FILE)
            form.pickDatabase(database("Shop.db"))
            form.reach { it.draft.file != null }

            form.test()

            assertEquals(TestStatus.Passed(emptyList()), form.reach { it.test is TestStatus.Passed }.test)
        }

    @Test
    fun `an edit starts from what is saved and never shows the password`() =
        runBlocking<Unit> {
            val new = form(NEW_SERVER)
            new.editing()
            new.change { it.copy(name = "Shop", host = "db.example.com") }
            new.setSecret(SecretField.Database, "hunter2")
            new.save()
            val id = new.saved().connectionId

            val edit = form(FormTarget.Edit(id))
            assertEquals("Shop" to false, edit.editing().run { draft.name to isChanged })
            assertEquals("", edit.secrets.database)
            edit.change { it.copy(name = "Shop 2") }
            assertTrue(edit.editing().isChanged)
            edit.save()
            edit.saved()

            assertEquals(listOf("Shop 2"), connections().map { it.record.name })
        }

    @Test
    fun `a connection that was deleted is gone`() =
        runBlocking<Unit> {
            val form = form(FormTarget.Edit("0b7cb1a5-3f3c-4f0a-a3f0-9d1f8f0f6a51"))

            withTimeout(10.seconds) { form.uiState.first { it == ConnectionFormUiState.Gone } }
        }

    private fun form(
        target: FormTarget,
        savedState: SavedStateHandle = SavedStateHandle(),
    ) = ConnectionFormViewModel(
        target,
        savedState,
        CompletableDeferred(core),
        files,
        copies,
        sessions,
        prompts,
        process,
    )

    private suspend fun ConnectionFormViewModel.editing() = reach { true }

    private suspend fun ConnectionFormViewModel.reach(state: (ConnectionFormUiState.Editing) -> Boolean) =
        withTimeout(10.seconds) {
            uiState.first { it is ConnectionFormUiState.Editing && state(it) } as ConnectionFormUiState.Editing
        }

    private suspend fun ConnectionFormViewModel.saved() =
        withTimeout(10.seconds) {
            uiState.first { it is ConnectionFormUiState.Saved } as ConnectionFormUiState.Saved
        }

    private suspend fun connections(): List<SavedConnection> = core.library.connections.first()

    /** Each has a folder of its own. */
    private fun stagedFiles() = staging.listFiles().orEmpty().toList()

    private suspend fun database(
        name: String,
        key: String? = null,
    ): String {
        val path = File(folder.root, name).path
        val session = core.sessions.openFile(path, create = true, key = key)
        // A database without a page is an empty file, which nothing encrypts.
        session.openEditor().apply { run("CREATE TABLE items (id INTEGER)").use { it.outcome() } }.close()
        session.close()
        return path
    }

    private companion object {
        val NEW_SERVER = FormTarget.New("postgres")
        val NEW_FILE = FormTarget.New("sqlite")
    }
}
