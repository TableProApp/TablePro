package app.tablepro.interop

import app.tablepro.ffi.ConnectionSecrets
import app.tablepro.ffi.SecretKindTag

/** Passwords the person typed. The generated record prints what it holds, so it stays in this module. */
public class TypedSecrets(
    private val databasePassword: String? = null,
    private val sshPassword: String? = null,
    private val sshPassphrase: String? = null,
) {
    internal fun toCore(): ConnectionSecrets = ConnectionSecrets(databasePassword, sshPassword, sshPassphrase)

    internal fun with(
        kind: SecretKindTag,
        secret: String?,
    ): TypedSecrets =
        when (kind) {
            SecretKindTag.DATABASE_PASSWORD -> TypedSecrets(secret, sshPassword, sshPassphrase)
            SecretKindTag.SSH_PASSWORD -> TypedSecrets(databasePassword, secret, sshPassphrase)
            SecretKindTag.SSH_PASSPHRASE -> TypedSecrets(databasePassword, sshPassword, secret)
        }

    override fun toString(): String = "TypedSecrets"

    public companion object {
        public val None: TypedSecrets = TypedSecrets()
    }
}
