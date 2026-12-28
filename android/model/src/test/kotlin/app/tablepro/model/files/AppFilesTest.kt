package app.tablepro.model.files

import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File

class AppFilesTest {
    @get:Rule
    val folder = TemporaryFolder()

    private val documents = FolderDocuments()
    private lateinit var storage: File
    private lateinit var staging: File
    private lateinit var files: AppFiles

    @Before
    fun start() {
        storage = folder.newFolder("storage")
        staging = folder.newFolder("staging")
        files = AppFiles(storage, staging, documents)
    }

    @Test
    fun `a picked file waits, stays once it is kept, and goes with its access`() =
        runBlocking<Unit> {
            val document = folder.newFile("notes.sqlite").apply { writeText("notes") }.path
            val staged = files.stage(document)

            val path = files.keep(staged.file.path, FileKind.Database, staged.origin)

            assertFalse(staged.file.exists())
            assertEquals("notes", File(path).readText())
            assertEquals("notes.sqlite", File(path).name)
            assertEquals(staged.origin, files.origin(path))
            assertEquals(setOf(document), documents.kept)

            files.remove(path)
            assertEquals(emptyList<File>(), storage.walk().filter(File::isFile).toList())
            assertEquals(emptySet<String>(), documents.kept)
        }

    @Test
    fun `a document two copies came from stays open to the one that is left`() =
        runBlocking<Unit> {
            val document = folder.newFile("notes.sqlite").path
            val copies =
                List(2) { files.stage(document) }.map { files.keep(it.file.path, FileKind.Database, it.origin) }

            files.remove(copies[0])
            assertEquals(setOf(document), documents.kept)
            files.remove(copies[1])
            assertEquals(emptySet<String>(), documents.kept)
        }

    @Test
    fun `a file of somebody else is never deleted`() =
        runBlocking<Unit> {
            val theirs = File(folder.newFolder("theirs"), "notes.sqlite").apply { writeText("notes") }

            files.remove(theirs.path)

            assertTrue(theirs.exists())
            assertNull(files.origin(theirs.path))
        }

    @Test
    fun `a file that could not be saved goes back to wait`() =
        runBlocking<Unit> {
            val staged = files.stageText("ca.pem", "certificate")

            files.putBack(files.keep(staged.path, FileKind.Certificate))

            assertEquals("certificate", staged.readText())
        }

    @Test
    fun `a file far too large for a key is not read`() {
        val film = folder.newFile("film.mp4").apply { writeBytes(ByteArray(300 * 1024)) }

        val error = assertThrows(FileException::class.java) { runBlocking { files.readText(film.path) } }

        assertEquals(FileProblem.TooLarge, error.problem)
        assertEquals(emptyList<File>(), staging.walk().filter(File::isFile).toList())
    }

    @Test
    fun `a document that is gone says so`() {
        val error = assertThrows(FileException::class.java) { runBlocking { files.stage("/no/such/file") } }

        assertEquals(FileProblem.Gone, error.problem)
    }

    @Test
    fun `a file left behind a day ago makes room for the next`() =
        runBlocking<Unit> {
            val abandoned = files.stageText("old.pem", "old")
            abandoned.parentFile!!.setLastModified(System.currentTimeMillis() - 25 * 60 * 60 * 1000L)

            files.stageText("new.pem", "new")

            assertFalse(abandoned.exists())
        }

    @Test
    fun `a name from another app cannot leave its folder`() {
        assertEquals("_.._secrets.db", safeName("../../secrets.db"))
        assertEquals("file.db", safeName(".db"))
        assertEquals("notes_2.db", safeName("notes\n2.db"))
        assertTrue(safeName("a".repeat(400) + ".sqlite").length < 70)
        assertTrue(safeName("a".repeat(400) + ".sqlite").endsWith(".sqlite"))
    }
}
