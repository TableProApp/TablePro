package app.tablepro.interop.secrets

import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import java.security.GeneralSecurityException
import java.security.KeyStore
import java.security.KeyStoreException
import java.security.ProviderException
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/**
 * AES-256-GCM under a key that never leaves the Android Keystore.
 *
 * The key asks for no fingerprint or unlock: a reconnect and an export read a password with nobody there, and removing
 * the screen lock would destroy such a key with every password under it.
 */
internal class KeystoreCipher(
    private val alias: String,
) : SecretCipher {
    override fun seal(
        secret: ByteArray,
        name: ByteArray,
    ): ByteArray =
        keystore {
            val cipher = Cipher.getInstance(TRANSFORMATION)
            cipher.init(Cipher.ENCRYPT_MODE, key() ?: createKey())
            cipher.updateAAD(name)
            cipher.iv + cipher.doFinal(secret)
        }

    override fun open(
        sealed: ByteArray,
        name: ByteArray,
    ): ByteArray =
        keystore {
            // A new key could open nothing, so reading never makes one.
            val key = key() ?: throw KeyStoreException("the key $alias is gone")
            val cipher = Cipher.getInstance(TRANSFORMATION)
            cipher.init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(TAG_BITS, sealed, 0, IV_BYTES))
            cipher.updateAAD(name)
            cipher.doFinal(sealed, IV_BYTES, sealed.size - IV_BYTES)
        }

    private fun key(): SecretKey? {
        val keystore = KeyStore.getInstance(PROVIDER).apply { load(null) }
        return keystore.getKey(alias, null) as SecretKey?
    }

    private fun createKey(): SecretKey {
        val purposes = KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT
        val spec =
            KeyGenParameterSpec
                .Builder(alias, purposes)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .build()
        return KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, PROVIDER).run {
            init(spec)
            generateKey()
        }
    }

    // The provider reports a busy or broken Keystore as an unchecked exception.
    private inline fun <T> keystore(work: () -> T): T =
        try {
            work()
        } catch (error: ProviderException) {
            throw GeneralSecurityException("the Keystore failed", error)
        }

    private companion object {
        const val PROVIDER = "AndroidKeyStore"
        const val TRANSFORMATION = "AES/GCM/NoPadding"
        const val IV_BYTES = 12
        const val TAG_BITS = 128
    }
}
