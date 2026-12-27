package app.tablepro.interop.secrets

import app.tablepro.ffi.HostSecretException
import app.tablepro.ffi.SecretItemTag
import app.tablepro.ffi.SecretKindTag
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File
import java.security.GeneralSecurityException
import java.security.SecureRandom
import javax.crypto.Cipher
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.SecretKeySpec

class SecretFileTest {
    @get:Rule
    val folder = TemporaryFolder()

    private val cipher = SoftwareCipher()
    private lateinit var path: File
    private lateinit var secrets: SecretFile

    @Before
    fun open() {
        path = File(folder.root, "secrets")
        secrets = SecretFile(path, cipher)
    }

    @Test
    fun `a secret is there for the next start and not readable in the file`() {
        assertNull(secrets.read("a"))
        secrets.write("a", "mật khẩu")
        secrets.write("b", "second")

        val reopened = SecretFile(path, cipher)

        assertEquals("mật khẩu" to "second", reopened.read("a") to reopened.read("b"))
        assertTrue("second" !in path.readText(Charsets.ISO_8859_1))
    }

    @Test
    fun `a deleted secret is gone and the others stay`() {
        secrets.write("a", "first")
        secrets.write("b", "second")

        secrets.delete { it == "a" }

        assertNull(secrets.read("a"))
        assertEquals("second", secrets.read("b"))
    }

    @Test
    fun `a secret does not open under another name or in another file`() {
        secrets.write("a", "first")
        secrets.write("b", "second")
        val swapped = path.readText(Charsets.ISO_8859_1).replace("\u0001a", "\u0001c").replace("\u0001b", "\u0001a")
        path.writeText(swapped.replace("\u0001c", "\u0001b"), Charsets.ISO_8859_1)
        val moved = File(folder.root, "other").also { path.copyTo(it) }

        assertThrows(GeneralSecurityException::class.java) { secrets.read("a") }
        assertThrows(GeneralSecurityException::class.java) { SecretFile(moved, cipher).read("a") }
    }

    @Test
    fun `a failed read changes nothing, and the secret opens once the key works again`() {
        secrets.write("a", "first")
        val before = path.readBytes()
        cipher.isBroken = true

        assertThrows(GeneralSecurityException::class.java) { secrets.read("a") }

        assertArrayEquals(before, path.readBytes())
        cipher.isBroken = false
        assertEquals("first", secrets.read("a"))
    }

    @Test
    fun `a write that cannot seal keeps what is stored`() {
        secrets.write("a", "first")
        cipher.isBroken = true

        assertThrows(GeneralSecurityException::class.java) { secrets.write("a", "second") }

        cipher.isBroken = false
        assertEquals("first", secrets.read("a"))
    }

    @Test
    fun `a damaged file is reported, and set aside by the next write`() {
        secrets.write("a", "first")
        val damaged = path.readBytes().copyOf(20)
        path.writeBytes(damaged)

        assertThrows(DamagedFileException::class.java) { secrets.read("a") }
        assertArrayEquals(damaged, path.readBytes())

        secrets.write("b", "second")

        assertEquals("second", secrets.read("b"))
        val aside =
            folder.root
                .listFiles()
                .orEmpty()
                .single { it.name.startsWith("secrets.damaged-") }
        assertArrayEquals(damaged, aside.readBytes())
    }

    @Test
    fun `the core hears that a secret could not be read, not that there is none`() {
        val host = CoreHostSecrets(secrets)
        host.store("1", SecretKindTag.DATABASE_PASSWORD, "first", "People")
        cipher.isBroken = true

        assertThrows(HostSecretException.Unavailable::class.java) { host.load("1", SecretKindTag.DATABASE_PASSWORD) }
    }

    @Test
    fun `deleting a connection takes its secrets and no other's`() {
        val host = CoreHostSecrets(secrets)
        host.store("1", SecretKindTag.DATABASE_PASSWORD, "first", "")
        host.store("1", SecretKindTag.SSH_PASSPHRASE, "second", "")
        host.store("12", SecretKindTag.DATABASE_PASSWORD, "third", "")
        host.storeItem(SecretItemTag.AccountRefreshToken, "token")
        host.storeItem(SecretItemTag.AccountRefreshTokenFor("work"), "work token")

        host.deleteConnection("1")

        assertNull(host.load("1", SecretKindTag.DATABASE_PASSWORD))
        assertNull(host.load("1", SecretKindTag.SSH_PASSPHRASE))
        assertEquals("third", host.load("12", SecretKindTag.DATABASE_PASSWORD))
        assertEquals("token", host.loadItem(SecretItemTag.AccountRefreshToken))
        assertEquals("work token", host.loadItem(SecretItemTag.AccountRefreshTokenFor("work")))
    }
}

/** The Keystore's cipher with a key in memory. */
private class SoftwareCipher : SecretCipher {
    var isBroken = false
    private val key = SecretKeySpec(ByteArray(32).also(SecureRandom()::nextBytes), "AES")

    override fun seal(
        secret: ByteArray,
        name: ByteArray,
    ) = cipher(name) { init(Cipher.ENCRYPT_MODE, key) }.run { iv + doFinal(secret) }

    override fun open(
        sealed: ByteArray,
        name: ByteArray,
    ): ByteArray =
        cipher(name) {
            init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(128, sealed, 0, 12))
        }.doFinal(sealed, 12, sealed.size - 12)

    private fun cipher(
        name: ByteArray,
        start: Cipher.() -> Unit,
    ): Cipher {
        if (isBroken) throw GeneralSecurityException("the key is not available")
        return Cipher.getInstance("AES/GCM/NoPadding").apply {
            start()
            updateAAD(name)
        }
    }
}
