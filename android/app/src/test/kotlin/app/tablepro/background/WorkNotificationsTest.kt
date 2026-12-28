package app.tablepro.background

import android.app.Application
import android.app.Notification
import android.app.NotificationManager
import androidx.core.content.getSystemService
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import app.tablepro.model.background.RunningWrite
import app.tablepro.model.query.ENDLESS
import app.tablepro.model.query.Shop
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Shadows.shadowOf

@RunWith(AndroidJUnit4::class)
class WorkNotificationsTest {
    @get:Rule
    val shop = Shop()

    private val context = ApplicationProvider.getApplicationContext<Application>()
    private val manager = checkNotNull(context.getSystemService<NotificationManager>())
    private val notifications by lazy { WorkNotifications(context, shop.queries) }

    @Test
    fun `one query is named by its connection, has a clock and can be stopped`() =
        runBlocking {
            val query = shop.query()
            val run = with(shop) { query.start(ENDLESS) }

            val shown = notifications.running(RunningWork(listOf(query)))

            assertEquals("Query running", shown.title)
            assertEquals("Shop", shown.text)
            assertTrue(shown.extras.getBoolean(Notification.EXTRA_SHOW_CHRONOMETER))
            assertEquals(listOf("Stop"), shown.actions.map { it.title })
            query.stop()
            run.join()
        }

    @Test
    fun `several are counted`() {
        val shown = notifications.running(RunningWork(listOf(shop.query("a"), shop.query("b"))))

        assertEquals("2 queries running", shown.title)
        assertFalse(shown.extras.getBoolean(Notification.EXTRA_SHOW_CHRONOMETER))
    }

    @Test
    fun `a write says what it is, and only one that may end half way can be stopped`() {
        val rows = notifications.running(RunningWork(writes = listOf(write(RunningWrite.Kind.Rows) {})))
        val file = notifications.running(RunningWork(writes = listOf(write(RunningWrite.Kind.File, stop = null))))

        assertEquals("Saving rows" to 1, rows.title to rows.actions.size)
        assertEquals("Saving a database file" to 0, file.title to file.actions.orEmpty().size)
    }

    private fun write(
        kind: RunningWrite.Kind,
        stop: (() -> Unit)?,
    ) = RunningWrite(kind, shop.id, stop)

    @Test
    fun `each end is told once, with nothing of the statement or its values`() =
        runBlocking {
            allow()
            shop.sessions.hold(shop.id)
            ends("SELECT id FROM orders")
            ends("DELETE FROM orders WHERE id = 1")
            ends("SELECT * FROM secret_table")

            val shown = manager.activeNotifications.map { it.notification }
            assertEquals(setOf("Query finished", "Query failed"), shown.map { it.title }.toSet())
            assertEquals(1, shown.count { "3 rows" in it.text })
            assertEquals(1, shown.count { "1 row changed" in it.text })
            assertTrue(shown.none { "SELECT" in it.text || "DELETE" in it.text || "secret_table" in it.text })
            assertEquals("Shop", shown.single { it.title == "Query failed" }.text)

            notifications.clearEnded()
            assertTrue(manager.activeNotifications.isEmpty())
        }

    @Test
    fun `nothing is shown to somebody who said no`() =
        runBlocking {
            ends("SELECT 1")

            assertTrue(manager.activeNotifications.isEmpty())
        }

    private fun allow() = shadowOf(context).grantPermissions(android.Manifest.permission.POST_NOTIFICATIONS)

    private suspend fun ends(sql: String) {
        val query = shop.query(sql)
        with(shop) { query.run(sql) }
        notifications.ended(query)
    }

    private val Notification.title get() = extras.getCharSequence(Notification.EXTRA_TITLE).toString()
    private val Notification.text get() = extras.getCharSequence(Notification.EXTRA_TEXT).toString()
}
