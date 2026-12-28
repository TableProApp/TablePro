package app.tablepro.model.connections.form

import app.tablepro.interop.TypedSecrets

/** What was typed into the form's password fields. It lives in memory only, and is gone when Android ends the app. */
public class FormSecrets {
    /** The database's password, or the key of an encrypted file. */
    public var database: String = ""
        internal set
    public var ssh: String = ""
        internal set
    public var sshPassphrase: String = ""
        internal set

    /** Opens the chosen key file when the key had no passphrase of its own. */
    internal var keyFilePassphrase: String? = null

    internal val isEmpty: Boolean
        get() = database.isEmpty() && ssh.isEmpty() && sshPassphrase.isEmpty() && keyFilePassphrase == null

    /** An empty field leaves out its secret, so one already stored stays and one that is not is asked for. */
    internal fun typed(login: SshLogin): TypedSecrets =
        TypedSecrets(
            databasePassword = database.ifEmpty { null },
            sshPassword = ssh.ifEmpty { null }.takeIf { login == SshLogin.Password },
            sshPassphrase =
                (keyFilePassphrase ?: sshPassphrase.ifEmpty { null }).takeIf { login == SshLogin.PrivateKey },
        )

    override fun toString(): String = "FormSecrets"
}

public enum class SecretField { Database, Ssh, SshPassphrase }
