package app.tablepro.interop

import app.tablepro.ffi.PromptPurposeTag
import app.tablepro.ffi.PromptReasonTag
import app.tablepro.ffi.PromptRequest
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.ClassRule
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File

/** What the app asks for when a connection has no password stored, on the real core. */
class SecretQuestionsTest {
    @get:Rule
    val folder = TemporaryFolder()

    private val asked = mutableListOf<PromptRequest>()
    private lateinit var file: File
    private lateinit var id: String

    @Before
    fun setUp() =
        runBlocking<Unit> {
            file = File(folder.root, "ledger.sqlite")
            val session = core.sessions.openFile(file.path, create = true, key = "right")
            val editor = session.openEditor()
            // A file without a page has nothing to encrypt.
            editor.run("CREATE TABLE entries (id INTEGER PRIMARY KEY)").use { it.outcome() }
            editor.close()
            session.close()
            id = core.library.save(sqliteConnection("Ledger", file)).id
        }

    @Test
    fun `an encrypted file asks for its key until one opens it`() =
        runBlocking<Unit> {
            core.sessions.connect(id, answering("wrong", "right")).close()

            assertEquals(
                listOf(PromptReasonTag.NotStored, PromptReasonTag.Rejected),
                asked.map { (it.purpose as PromptPurposeTag.FileKey).reason },
            )
            assertEquals(listOf("ledger.sqlite", "ledger.sqlite"), asked.map { it.target })
        }

    @Test
    fun `an answer to keep is not asked for again`() =
        runBlocking<Unit> {
            core.sessions.connect(id, answering("right", remember = true)).close()
            core.sessions.connect(id, answering()).close()

            assertEquals(1, asked.size)
        }

    @Test
    fun `an answer not to keep is asked for again`() =
        runBlocking<Unit> {
            core.sessions.connect(id, answering("right")).close()
            core.sessions.connect(id, answering("right")).close()

            assertEquals(2, asked.size)
        }

    @Test
    fun `dismissing the question cancels the connect`() {
        val error =
            assertThrows(TableProException::class.java) { runBlocking { core.sessions.connect(id, answering()) } }

        assertEquals(TableProException.CANCELLED, error.code)
    }

    @Test
    fun `a server names its login, and an empty password is an answer`() =
        runBlocking<Unit> {
            val shop =
                sqliteConnection("Shop", file)
                    .copy(
                        id = "",
                        driverId = "postgres",
                        host = "127.0.0.1",
                        port = 1u,
                        username = "app",
                        database = "shop",
                    )

            val error =
                assertThrows(TableProException::class.java) {
                    runBlocking { core.sessions.test(shop, TypedSecrets.None, answering("")) }
                }

            assertEquals("transport.refused", error.code)
            val question = asked.single()
            assertTrue(question.purpose is PromptPurposeTag.DatabasePassword)
            assertEquals("app@127.0.0.1", question.target)
            assertEquals(false, question.offerRemember)
        }

    @Test
    fun `a key typed in the form is not asked for when it is wrong`() {
        val error =
            assertThrows(TableProException::class.java) {
                runBlocking {
                    core.sessions.test(
                        sqliteConnection("Ledger", file).copy(id = ""),
                        TypedSecrets(databasePassword = "wrong"),
                        answering(),
                    )
                }
            }

        assertEquals("driver.file_key_refused", error.code)
        assertTrue(asked.isEmpty())
    }

    @Test
    fun `an answer the server never saw is not asked for again`() =
        runBlocking<Unit> {
            val shop = core.library.save(server())

            repeat(2) {
                assertThrows(TableProException::class.java) {
                    runBlocking { core.sessions.connect(shop.id, answering("typed")) }
                }
            }

            assertEquals(1, asked.size)
        }

    @Test
    fun `what was typed for a connection goes with its settings and with itself`() =
        runBlocking<Unit> {
            val shop = core.library.save(server())

            fun connect() =
                assertThrows(TableProException::class.java) {
                    runBlocking { core.sessions.connect(shop.id, answering("typed")) }
                }
            connect()

            // It may be for another server now.
            core.library.save(shop.copy(host = "localhost"))
            connect()

            assertEquals(2, asked.size)
        }

    /** Nothing listens on port 1. */
    private fun server() =
        sqliteConnection("Shop", file)
            .copy(driverId = "postgres", host = "127.0.0.1", port = 1u, username = "app", database = "shop")

    /** Answers with each of [answers], then dismisses. */
    private fun answering(
        vararg answers: String,
        remember: Boolean = false,
    ): Prompter {
        val left = answers.toMutableList()
        return Prompter { request ->
            asked += request
            left.removeFirstOrNull()?.let { PromptReply.Submitted(listOf(it), remember) } ?: PromptReply.Dismissed
        }
    }

    companion object {
        @ClassRule
        @JvmField
        val storage = TemporaryFolder()

        private val core by lazy { hostCore(storage.root) }
    }
}
