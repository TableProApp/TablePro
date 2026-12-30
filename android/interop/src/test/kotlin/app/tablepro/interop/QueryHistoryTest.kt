package app.tablepro.interop

import app.tablepro.ffi.HistoryOutcomeTag
import app.tablepro.ffi.HistoryRun
import app.tablepro.ffi.HistoryRunDetails
import app.tablepro.ffi.HistorySourceTag
import app.tablepro.ffi.HistoryStatusTag
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File

class QueryHistoryTest {
    @get:Rule
    val folder = TemporaryFolder()

    private lateinit var core: TableProCore
    private lateinit var shop: DatabaseSession
    private lateinit var shopId: String

    @Before
    fun start() =
        runBlocking<Unit> {
            core = hostCore(folder.newFolder("core"))
            val file = File(folder.root, "shop.sqlite")
            core.sessions.openFile(file.path, create = true).close()
            shopId = core.library.save(sqliteConnection("Shop", file)).id
            shop = core.sessions.connect(shopId, { error("nothing should be asked") })
        }

    @After
    fun stop() = runBlocking<Unit> { shop.close() }

    @Test
    fun `pages come newest first, one after another`() =
        runBlocking<Unit> {
            repeat(5) { record("SELECT $it", atMs = 1_000L * it) }

            val first = search(limit = 3)
            val rest = core.history.search(shopId, "", HistoryStatusTag.ANY, first.next, limit = 3)

            assertEquals(listOf("SELECT 4", "SELECT 3", "SELECT 2"), first.entries.map { it.sql })
            assertEquals(listOf("SELECT 1", "SELECT 0"), rest.entries.map { it.sql })
            assertNull(rest.next)
        }

    @Test
    fun `a search finds words, and failures alone`() =
        runBlocking<Unit> {
            record("SELECT * FROM orders")
            record("SELECT * FROM missing", outcome = HistoryOutcomeTag.Failed("no such table: missing"))

            assertEquals(listOf("SELECT * FROM orders"), search(text = "orders select").entries.map { it.sql })
            assertEquals(
                listOf(HistoryOutcomeTag.Failed("no such table: missing")),
                search(status = HistoryStatusTag.FAILED).entries.map { it.outcome },
            )
        }

    @Test
    fun `an entry can go alone, or with the rest of its connection`() =
        runBlocking<Unit> {
            record("SELECT 1")
            record("SELECT 2")
            val before = core.history.changes.value

            core.history.delete(search(text = "1").entries.single().id)
            assertEquals(listOf("SELECT 2"), search().entries.map { it.sql })
            core.history.clear(shopId)

            assertTrue(search().entries.isEmpty())
            assertEquals(before + 2, core.history.changes.value)
        }

    @Test
    fun `what a session began is written down after it was closed`() =
        runBlocking<Unit> {
            val recorder = core.history.recorder(shop)
            shop.close()

            recorder.use { it.record(run("SELECT 1", atMs = 1_000)) }

            assertEquals(listOf("SELECT 1"), search().entries.map { it.sql })
        }

    private suspend fun record(
        sql: String,
        atMs: Long = 1_000,
        outcome: HistoryOutcomeTag = HistoryOutcomeTag.Succeeded,
    ) = core.history.recorder(shop).use { it.record(run(sql, atMs, outcome)) }

    private fun run(
        sql: String,
        atMs: Long,
        outcome: HistoryOutcomeTag = HistoryOutcomeTag.Succeeded,
    ) = HistoryRun(
        sql = sql,
        executedAtMs = atMs,
        durationUs = 1,
        rowsAffected = null,
        outcome = outcome,
        details =
            HistoryRunDetails(
                database = null,
                schema = null,
                source = HistorySourceTag.EDITOR,
                statementType = null,
                firstRowUs = null,
                serverUs = null,
                fingerprint = null,
            ),
    )

    private suspend fun search(
        text: String = "",
        status: HistoryStatusTag = HistoryStatusTag.ANY,
        limit: Int = 10,
    ) = core.history.search(shopId, text, status, after = null, limit)
}
