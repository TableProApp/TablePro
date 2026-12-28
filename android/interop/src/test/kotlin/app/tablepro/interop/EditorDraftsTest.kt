package app.tablepro.interop

import app.cash.turbine.test
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File
import java.util.UUID

class EditorDraftsTest {
    @get:Rule
    val folder = TemporaryFolder()

    private lateinit var core: TableProCore
    private lateinit var shop: String
    private val draft = UUID.randomUUID().toString()

    @Before
    fun start() =
        runBlocking<Unit> {
            core = hostCore(folder.newFolder("core"))
            shop = core.library.save(sqliteConnection("Shop", File(folder.root, "shop.sqlite"))).id
        }

    @Test
    fun `the list follows what is written and deleted, for one connection`() =
        runBlocking<Unit> {
            core.drafts.list(shop).test {
                assertTrue(awaitItem().isEmpty())
                core.drafts.write(shop, draft, "SELECT 'Đà Nẵng'")
                assertEquals(listOf("SELECT 'Đà Nẵng'"), awaitItem().map { it.head })
                core.drafts.delete(shop, draft)
                assertTrue(awaitItem().isEmpty())
            }
        }

    @Test
    fun `a draft that is not text says so, and is kept when it is moved aside`() =
        runBlocking<Unit> {
            core.drafts.write(shop, draft, "")
            folder.root
                .walk()
                .first { it.name == "$draft.sql" }
                .writeBytes(byteArrayOf(0x53, -1))

            val error =
                assertThrows(TableProException::class.java) { runBlocking { core.drafts.read(shop, draft) } }
            val kept = File(core.drafts.moveAside(shop, draft))

            assertEquals("storage.draft_not_utf8", error.code)
            assertEquals(2, kept.length())
            assertNull(core.drafts.read(shop, draft))
        }

    @Test
    fun `deleting a connection deletes its drafts`() =
        runBlocking<Unit> {
            core.drafts.write(shop, draft, "SELECT 1")

            core.library.delete(shop)

            assertTrue(
                core.drafts
                    .list(shop)
                    .first()
                    .isEmpty(),
            )
        }
}
