package app.tablepro.interop

import app.tablepro.ffi.appSshKey

/**
 * A private key to keep in this app's own folder. [text] is always encrypted. [passphrase] opens a key that came without
 * one and goes with the connection's secrets. A key that has its own passphrase leaves it out.
 */
public class SshKey private constructor(
    public val text: String,
    public val passphrase: String?,
    /** As `ssh-keygen -l` shows them. A file can hide both until it is opened. */
    public val algorithm: String?,
    public val fingerprint: String?,
) {
    override fun toString(): String = "SshKey"

    public companion object {
        /** Reads a key as a file or the clipboard gives it. What is no key fails with `ssh.not_a_private_key`. */
        public suspend fun read(text: String): SshKey {
            val key = coreCall { _ -> appSshKey(text) }
            return SshKey(key.text, key.madePassphrase, key.algorithm, key.fingerprint)
        }
    }
}
