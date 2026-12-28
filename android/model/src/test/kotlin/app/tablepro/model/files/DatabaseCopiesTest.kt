package app.tablepro.model.files

import app.tablepro.interop.DatabaseSession
import app.tablepro.interop.Prompter
import app.tablepro.interop.TableProCore
import app.tablepro.interop.TableProException
import app.tablepro.interop.hostCore
import app.tablepro.interop.sqliteConnection
import app.tablepro.model.background.RunningWrites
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
        copies = DatabaseCopies(CompletableDeferred(core), sessions, files, documents, RunningWrites())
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
    fun `a change that kept the original's size and date is noticed`() =
        runBlocking<Unit> {
            val document = File(database("shop.db", "CREATE TABLE first (id INTEGER)"))
            val connection = kept(document.path)
            val modified = document.lastModified()

            document.writeBytes(document.readBytes().also { it[it.lastIndex] = 1 })
            document.setLastModified(modified)

            assertFalse(copies.saveBack(connection.id, connection.path, replaceChanged = false))
        }

    @Test
    fun `a file with bytes kept at the end of its pages is saved back whole`() =
        runBlocking<Unit> {
            val document = File(database("apple.db", "SELECT 1"))
            // As every database macOS and iOS make: 12 bytes of each page are kept, and the first cell begins before them.
            document.writeBytes(emptyWithReservedBytes())
            core.sessions.openFile(document.path).use { run(it, "CREATE TABLE first (id INTEGER)") }
            val connection = kept(document.path)

            assertTrue(copies.saveBack(connection.id, connection.path, replaceChanged = false))

            assertEquals(listOf("first"), tables(document.path))
        }

    @Test
    fun `an original that was not touched is not called unfinished`() =
        runBlocking<Unit> {
            val document = database("shop.db", "CREATE TABLE first (id INTEGER)")
            val connection = kept(document)
            documents.failure = FileException(FileProblem.NoSpace)

            assertThrows(FileException::class.java) {
                runBlocking { copies.saveBack(connection.id, connection.path, replaceChanged = false) }
            }

            assertFalse(copies.isOriginalUnfinished(connection.id, connection.path))
            assertEquals(listOf("first"), tables(document))
        }

    @Test
    fun `an original left half written is known until it is whole again`() =
        runBlocking<Unit> {
            val document = database("shop.db", "CREATE TABLE first (id INTEGER)")
            val connection = kept(document)
            saveHalfBack(connection)
            assertTrue(copies.isOriginalUnfinished(connection.id, connection.path))

            // Nobody else changed it, so there is nothing to ask.
            assertTrue(copies.saveBack(connection.id, connection.path, replaceChanged = false))

            assertFalse(copies.isOriginalUnfinished(connection.id, connection.path))
            assertEquals(listOf("first"), tables(document))
        }

    @Test
    fun `half of a write over an older version is known as half`() =
        runBlocking<Unit> {
            val many = "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 5000)"
            val document = database("shop.db", "CREATE TABLE t AS $many SELECT i, 'row ' || i AS name FROM n")
            val connection = kept(document)
            core.sessions.connect(connection.id, noQuestions).use { run(it, "DELETE FROM t WHERE i % 3 = 0") }
            val before = File(document).readBytes()
            saveHalfBack(connection)

            val half = File(document).readBytes()
            File(document).writeBytes(half + before.drop(half.size))

            assertTrue(copies.isOriginalUnfinished(connection.id, connection.path))
            assertTrue(copies.saveBack(connection.id, connection.path, replaceChanged = false))
        }

    @Test
    fun `another database put in the place of half a write is not written over without a question`() =
        runBlocking<Unit> {
            val document = database("shop.db", "CREATE TABLE first (id INTEGER)")
            val connection = kept(document)
            saveHalfBack(connection)

            File(document).delete()
            database("shop.db", "CREATE TABLE theirs (id INTEGER)")

            assertFalse(copies.isOriginalUnfinished(connection.id, connection.path))
            assertFalse(copies.saveBack(connection.id, connection.path, replaceChanged = false))
            assertEquals(listOf("theirs"), tables(document))
        }

    @Test
    fun `a file that can't be read without its key is not written over without a question`() =
        runBlocking<Unit> {
            val document = database("shop.db", "CREATE TABLE first (id INTEGER)")
            val connection = kept(document)
            saveHalfBack(connection)

            File(document).delete()
            core.sessions.openFile(document, create = true, key = "theirs").use {
                run(it, "CREATE TABLE theirs (id INTEGER)")
            }

            assertFalse(copies.saveBack(connection.id, connection.path, replaceChanged = false))
        }

    @Test
    fun `an original emptied by a write that never ended is known as half`() =
        runBlocking<Unit> {
            val document = database("shop.db", "CREATE TABLE first (id INTEGER)")
            val connection = kept(document)
            saveHalfBack(connection)

            File(document).writeBytes(ByteArray(0))

            assertTrue(copies.isOriginalUnfinished(connection.id, connection.path))
            assertTrue(copies.saveBack(connection.id, connection.path, replaceChanged = false))
            assertEquals(listOf("first"), tables(document))
        }

    @Test
    fun `room made from the app's own caches does not take away what is written`() =
        runBlocking<Unit> {
            val document = database("shop.db", "CREATE TABLE first (id INTEGER)")
            val connection = kept(document)
            documents.makeRoom = { staging.listFiles().orEmpty().forEach { it.deleteRecursively() } }

            assertTrue(copies.saveBack(connection.id, connection.path, replaceChanged = false))

            assertEquals(listOf("first"), tables(document))
        }

    @Test
    fun `what was on its way out when the app ended is taken away`() =
        runBlocking<Unit> {
            val left = files.newOutgoing().apply { writeText("half") }

            copies.discardUnended()

            assertFalse(left.exists())
        }

    @Test
    fun `half a copy does not stay, now or after the app ended`() =
        runBlocking<Unit> {
            val connection = kept(database("shop.db", "CREATE TABLE first (id INTEGER)"))
            val target = folder.newFile("copy.db")
            documents.failure = FileException(FileProblem.NoSpace, isPartial = true)
            assertThrows(FileException::class.java) {
                runBlocking { copies.saveCopy(connection.id, target.path) }
            }
            assertFalse(target.exists())

            target.writeText("half")
            files.startCopy(target.path)
            copies.discardUnended()

            assertFalse(target.exists())
            assertEquals(emptyList<String>(), files.unendedCopies())
        }

    @Test
    fun `a file picked to be written over stays when nothing was written`() =
        runBlocking<Unit> {
            val connection = kept(database("shop.db", "CREATE TABLE first (id INTEGER)"))
            val target = folder.newFile("theirs.db").apply { writeText("theirs") }
            documents.failure = FileException(FileProblem.NoSpace)

            assertThrows(FileException::class.java) {
                runBlocking { copies.saveCopy(connection.id, target.path) }
            }

            assertEquals("theirs", target.readText())
        }

    @Test
    fun `the empty document of a copy that could not be made does not stay`() =
        runBlocking<Unit> {
            val connection = kept(database("shop.db", "CREATE TABLE first (id INTEGER)"))
            // It does not open any more.
            File(connection.path).writeText("not a database")
            val target = folder.newFile("copy.db")
            val theirs = folder.newFile("theirs.db").apply { writeText("theirs") }

            for (picked in listOf(target, theirs)) {
                assertThrows(TableProException::class.java) {
                    runBlocking { copies.saveCopy(connection.id, picked.path) }
                }
            }

            assertFalse(target.exists())
            assertEquals("theirs", theirs.readText())
        }

    @Test
    fun `a new database is empty and opens`() =
        runBlocking<Unit> {
            val file = copies.create("Notes.sqlite", SQLITE)

            assertEquals("Notes.sqlite", file.name)
            assertEquals(emptyList<String>(), tables(file.path))
        }

    private fun emptyWithReservedBytes() =
        ByteArray(PAGE).also { page ->
            "SQLite format 3".toByteArray().copyInto(page)

            fun put(
                at: Int,
                vararg bytes: Int,
            ) = bytes.forEachIndexed { index, byte -> page[at + index] = byte.toByte() }
            put(16, PAGE shr 8, 0, 1, 1, RESERVED, 64, 32, 32)
            put(28, 0, 0, 0, 1)
            put(47, 4)
            put(59, 1)
            val end = PAGE - RESERVED
            put(100, 0x0d, 0, 0, 0, 0, end shr 8, end and 0xff)
        }

    private class Kept(
        val id: String,
        val path: String,
    )

    /** The original has half of the app's database after it, as when the app ends in the middle of the write. */
    private fun saveHalfBack(connection: Kept) {
        documents.failure = FileException(FileProblem.Unwritable, isPartial = true)
        assertThrows(FileException::class.java) {
            runBlocking { copies.saveBack(connection.id, connection.path, replaceChanged = false) }
        }
        documents.failure = null
    }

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
        const val PAGE = 4096
        const val RESERVED = 12
    }
}
