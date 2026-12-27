package app.tablepro.interop.secrets

import java.security.GeneralSecurityException

/** Seals bytes to a name: what was sealed under one name does not open under another. */
internal interface SecretCipher {
    @Throws(GeneralSecurityException::class)
    fun seal(
        secret: ByteArray,
        name: ByteArray,
    ): ByteArray

    @Throws(GeneralSecurityException::class)
    fun open(
        sealed: ByteArray,
        name: ByteArray,
    ): ByteArray
}
