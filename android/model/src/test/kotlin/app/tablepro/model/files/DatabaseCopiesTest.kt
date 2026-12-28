package app.tablepro.model.files

import app.tablepro.interop.DatabaseSession
import app.tablepro.interop.Prompter
import app.tablepro.interop.TableProCore
import app.tablepro.interop.TableProException
import app.tablepro.interop.hostCore
import app.tablepro.interop.sqliteConnection
import app.tablepro.model.session.SessionStore
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File
import kotlin.time.Duration

class DatabaseCopiesTest {
    @get:Rule
    val folder = TemporaryFolder()

    private val process = CoroutineScope(SupervisorJob() + Dispatchers.Default)
    private val noQuestions = Prompter { error("nothing should be asked") }
    private val documents = FolderDocuments()
    private lateinit var core: TableProCore
    private lateinit var files: AppFiles
    private lateinit var staging: File
    private lateinit var copies: DatabaseCopies

    @Before
    fun start() {
        core = hostCore(folder.newFolder("core"))
        staging = folder.newFolder("staging")
        files = AppFiles(folder.newFolder("storage"), staging, documents)
        val sessions =
            SessionStore<DatabaseSession>(process, Duration.ZERO) { id, _ -> core.sessions.connect(id, noQuestions) }
        copies = DatabaseCopies(CompletableDeferred(core), sessions, files, documents)
    }

    @After
    fun stop() = process.cancel()

    @Test
    fun `a database is copied in, and says when its changes may be in a log`() =
        runBlocking<Unit> {
            val plain = database("plain.db", "CREATE TABLE t (id INTEGER)")
            val logged = database("logged.db", "PRAGMA journal_mode = WAL")

            assertFalse((copies.pick(plain, SQLITE) as PickedDatabase.Readable).hasLog)
            assertTrue((copies.pick(logged, SQLITE) as PickedDatabase.Readable).hasLog)
        }

    @Test
    fun `an encrypted file asks for its key, and only the right one opens it`() =
        runBlocking<Unit> {
            val path = File(folder.root, "secret.db").path
            core.sessions.openFile(path, create = true, key = "right").use { run(it, "CREATE TABLE t (id INTEGER)") }

            val picked = copies.pick(path, SQLITE)

            assertTrue(picked is PickedDatabase.Locked)
            val copy = picked.file.file.path
            copies.checkKey(copy, SQLITE, "right")
            val error =
                assertThrows(TableProException::class.java) { runBlocking { copies.checkKey(copy, SQLITE, "wrong") } }
            assertEquals("driver.file_key_refused", error.code)
        }

    @Test
    fun `a file that is surely no database is refused and leaves nothing behind`() {
        val notes = folder.newFile("notes.txt").apply { writeText("not a database") }

        val error = assertThrows(TableProException::class.java) { runBlocking { copies.pick(notes.path, SQLITE) } }

        assertEquals("driver.not_a_database", error.code)
        assertEquals(emptyList<File>(), staging.walk().filter(File::isFile).toList())
    }

    @Test
    fun `a copy saved out has what is still in the log`() =
        runBlocking<Unit> {
            val connection = kept(database("shop.db", "PRAGMA journal_mode = WAL"))
            val target = File(folder.root, "copy.db")
            core.sessions.connect(connection.id, noQuestions).use { open ->
                run(open, "CREATE TABLE added (id INTEGER)")
                assertTrue(File("${connection.path}-wal").length() > 0)

                copies.saveCopy(connection.id, target.path)
            }

            assertEquals(listOf("added"), tables(target.path))
        }

    @Test
    fun `saving back writes the original, unless another app changed it`() =
        runBlocking<Unit> {
            val document = database("shop.db", "CREATE TABLE first (id INTEGER)")
            val connection = kept(document)
            core.sessions.connect(connection.id, noQuestions).use { run(it, "CREATE TABLE second (id INTEGER)") }

            assertTrue(copies.saveBack(connection.id, connection.path, replaceChanged = false))
            assertEquals(listOf("first", "second"), tables(document))

            core.sessions.openFile(document).use { run(it, "CREATE TABLE theirs (id INTEGER)") }
            assertFalse(copies.saveBack(connection.id, connection.path, replaceChanged = false))
            assertTrue("theirs" in tables(document))

            assertTrue(copies.saveBack(connection.id, connection.path, replaceChanged = true))
            assertEquals(listOf("first", "second"), tables(document))
        }

    @Test
    fun `a new database is empty and opens`() =
        runBlocking<Unit> {
            val file = copies.create("Notes.sqlite", SQLITE)

            assertEquals("Notes.sqlite", file.name)
            assertEquals(emptyList<String>(), tables(file.path))
        }

    private class Kept(
        val id: String,
        val path: String,
    )

    private suspend fun kept(document: String): Kept {
        val picked = copies.pick(document, SQLITE).file
        val path = files.keep(picked.file.path, FileKind.Database, picked.origin)
        return Kept(core.library.save(sqliteConnection("Shop", File(path))).id, path)
    }

    private suspend fun database(
        name: String,
        sql: String,
    ): String {
        val path = File(folder.root, name).path
        core.sessions.openFile(path, create = true).use { run(it, sql) }
        return path
    }

    private suspend fun tables(path: String) =
        core.sessions.openFile(path).let { session ->
            session
                .objects()
                .map { it.name }
                .sorted()
                .also { session.close() }
        }

    private suspend fun run(
        session: DatabaseSession,
        sql: String,
    ) {
        val editor = session.openEditor()
        editor.run(sql).use { it.outcome() }
        editor.close()
    }

    private suspend inline fun DatabaseSession.use(work: (DatabaseSession) -> Unit) =
        try {
            work(this)
        } finally {
            close()
        }

    private companion object {
        const val SQLITE = "sqlite"
    }
}
