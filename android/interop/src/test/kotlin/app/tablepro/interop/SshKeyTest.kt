package app.tablepro.interop

import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.BeforeClass
import org.junit.ClassRule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File
import java.util.concurrent.TimeUnit

/** Keys as `ssh-keygen` writes them, made for this run. */
class SshKeyTest {
    @Test
    fun `a key without a passphrase gets one of the app's own`() =
        runBlocking<Unit> {
            val plain = generated(passphrase = "")

            val key = SshKey.read(plain)

            assertNotNull(key.passphrase)
            assertFalse(plain.trim() == key.text.trim())
            assertEquals("ssh-ed25519", key.algorithm)
            assertTrue(key.fingerprint.orEmpty().startsWith("SHA256:"))
            assertEquals("SshKey", "$key")
        }

    @Test
    fun `a key with a passphrase stays as it came`() =
        runBlocking<Unit> {
            val locked = generated(passphrase = "correct horse")

            val key = SshKey.read(locked)

            assertNull(key.passphrase)
            assertEquals(locked.trim(), key.text.trim())
        }

    @Test
    fun `what is no key is refused with a code`() {
        val error = assertThrows(TableProException::class.java) { runBlocking { SshKey.read("hello") } }

        assertEquals("ssh.not_a_private_key", error.code)
    }

    private fun generated(passphrase: String): String {
        val file = File(folder.newFolder(), "id_ed25519")
        val made =
            ProcessBuilder("ssh-keygen", "-q", "-t", "ed25519", "-N", passphrase, "-C", "test", "-f", file.path)
                .inheritIO()
                .start()
        check(made.waitFor(20, TimeUnit.SECONDS) && made.exitValue() == 0) { "ssh-keygen failed" }
        return file.readText()
    }

    companion object {
        @get:ClassRule
        @JvmStatic
        val folder = TemporaryFolder()

        @BeforeClass
        @JvmStatic
        fun loadCore() {
            hostCore(folder.newFolder())
        }
    }
}
