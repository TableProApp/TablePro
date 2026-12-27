package app.tablepro.interop

import android.content.Context
import android.system.Os
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import app.tablepro.ffi.RunOutcome
import app.tablepro.interop.secrets.KeystoreCipher
import app.tablepro.interop.secrets.SecretFile
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File
import java.security.GeneralSecurityException
import java.security.KeyStore

/** What only a device has: the Android library, its Keystore and its folders. */
@RunWith(AndroidJUnit4::class)
class DeviceTest {
    private val context = ApplicationProvider.getApplicationContext<Context>()
    private val folder = File(context.cacheDir, "device-test")
    private val file = File(folder, "secrets")

    @Before
    fun prepare() {
        folder.mkdirs()
    }

    @After
    fun clean() {
        folder.deleteRecursively()
        keystore().deleteEntry(ALIAS)
    }

    @Test
    fun the_core_starts_and_opens_a_file() =
        runBlocking<Unit> {
            val core = TableProCore.start(context, "test")
            assertEquals(
                setOf("mongodb", "mysql", "postgres", "redis", "sqlite"),
                core.engines.mapTo(HashSet()) { it.id },
            )
            core.library.snapshots.first()

            val session = core.sessions.openFile(File(folder, "people.sqlite").path, create = true)
            val editor = session.openEditor()
            // A sort this large goes to a temporary file, which needs a folder the app may write.
            val outcome = editor.run(SORT).use { it.outcome() }

            assertTrue("$outcome", outcome is RunOutcome.Completed)
            editor.close()
            session.close()
        }

    @Test
    fun rust_has_a_folder_for_temporary_files() {
        runBlocking { TableProCore.start(context, "test") }

        val temporary = File(checkNotNull(Os.getenv("TMPDIR")), "probe")

        assertTrue(temporary.createNewFile() && temporary.delete())
    }

    @Test
    fun the_keystore_opens_what_it_sealed_in_another_object() {
        SecretFile(file, KeystoreCipher(ALIAS)).write("a", "mật khẩu")

        assertEquals("mật khẩu", SecretFile(file, KeystoreCipher(ALIAS)).read("a"))
    }

    @Test
    fun a_lost_key_is_reported_and_reading_makes_no_new_one() {
        val secrets = SecretFile(file, KeystoreCipher(ALIAS))
        secrets.write("a", "first")
        keystore().deleteEntry(ALIAS)

        assertThrows(GeneralSecurityException::class.java) { secrets.read("a") }

        assertTrue(file.exists() && !keystore().containsAlias(ALIAS))
        secrets.write("a", "second")
        assertEquals("second", secrets.read("a"))
    }

    private fun keystore() = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }

    private companion object {
        const val ALIAS = "app.tablepro.device-test"
        const val SORT =
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 60000) " +
                "SELECT i, hex(randomblob(100)) AS pad FROM n ORDER BY pad"
    }
}
