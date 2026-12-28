package app.tablepro.interop

import app.cash.turbine.test
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File

class ConnectionLibraryTest {
    @get:Rule
    val folder = TemporaryFolder()

    private lateinit var core: TableProCore
    private val noQuestions = Prompter { error("nothing should be asked") }

    @Before
    fun start() {
        core = hostCore(folder.newFolder("core"))
    }

    @Test
    fun `a new library is empty, and each change brings a new snapshot`() =
        runBlocking<Unit> {
            val record = sqliteConnection("People", File(folder.root, "people.sqlite"))
            core.library.snapshots.test {
                assertTrue(awaitItem().connections.isEmpty())

                core.library.save(record)
                assertEquals(listOf("People"), awaitItem().connections.map { it.name })

                core.library.setFavorite(record.id, true)
                assertEquals(listOf(record.id), awaitItem().favorites)

                core.library.delete(record.id)
                assertTrue(awaitItem().connections.isEmpty())
            }
        }

    @Test
    fun `saved connections are there for the next start`() =
        runBlocking<Unit> {
            core.library.save(sqliteConnection("People", File(folder.root, "people.sqlite")))

            hostCore(File(folder.root, "core")).library.snapshots.test {
                assertEquals(listOf("People"), awaitItem().connections.map { it.name })
            }
        }

    @Test
    fun `a saved connection opens`() =
        runBlocking<Unit> {
            val file = File(folder.root, "people.sqlite")
            core.sessions.openFile(file.path, create = true).close()
            val record = core.library.save(sqliteConnection("People", file))

            val session = core.sessions.connect(record.id, noQuestions)

            assertEquals("People" to "sqlite", session.name to session.driverId)
            session.close()
        }

    @Test
    fun `opening a connection tells the library when it was opened`() =
        runBlocking<Unit> {
            val file = File(folder.root, "people.sqlite")
            core.sessions.openFile(file.path, create = true).close()
            val record = core.library.save(sqliteConnection("People", file))

            core.library.connections.test {
                assertNull(awaitItem().single().record.lastOpenedMs)
                core.sessions.connect(record.id, noQuestions).close()
                assertNotNull(awaitItem().single().record.lastOpenedMs)
            }
        }

    @Test
    fun `an environment is kept beside the connection until another is picked`() =
        runBlocking<Unit> {
            val record = sqliteConnection("People", File(folder.root, "people.sqlite"))

            suspend fun saved() =
                core.library.connections
                    .first()
                    .single()

            core.library.save(record)
            assertEquals(Environment.None, saved().environment)

            core.library.save(record, environment = Environment.Production)
            core.library.save(record.copy(name = "Everyone"))

            assertEquals("Everyone" to Environment.Production, saved().run { this.record.name to environment })
        }

    @Test
    fun `an unknown connection is refused with the core's code`() {
        val unknown = sqliteConnection("Gone", File(folder.root, "gone.sqlite")).id

        val error =
            assertThrows(TableProException::class.java) { runBlocking { core.sessions.connect(unknown, noQuestions) } }

        assertEquals("storage.connection_not_found", error.code)
    }
}
