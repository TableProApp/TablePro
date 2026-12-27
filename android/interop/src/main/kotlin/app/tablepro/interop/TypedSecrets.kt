package app.tablepro.interop

import app.tablepro.ffi.ConnectionSecrets

/** Passwords the person typed. The generated record prints what it holds, so it stays in this module. */
public class TypedSecrets(
    private val databasePassword: String? = null,
    private val sshPassword: String? = null,
    private val sshPassphrase: String? = null,
) {
    internal fun toCore(): ConnectionSecrets = ConnectionSecrets(databasePassword, sshPassword, sshPassphrase)

    override fun toString(): String = "TypedSecrets"

    public companion object {
        public val None: TypedSecrets = TypedSecrets()
    }
}
