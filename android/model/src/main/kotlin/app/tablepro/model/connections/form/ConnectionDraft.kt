package app.tablepro.model.connections.form

import app.tablepro.ffi.AuthModeTag
import app.tablepro.ffi.ConnectionRecord
import app.tablepro.ffi.DriverInfo
import app.tablepro.ffi.EndpointInfo
import app.tablepro.ffi.SafeModeTag
import app.tablepro.ffi.SshAuthTag
import app.tablepro.ffi.SshSettings
import app.tablepro.ffi.TlsModeTag
import app.tablepro.ffi.TlsSettings
import app.tablepro.ffi.safeModeEnforced
import app.tablepro.interop.Environment
import app.tablepro.model.connections.ConnectionColor
import app.tablepro.model.files.FileOrigin
import java.io.File
import java.io.Serializable

public enum class FormField {
    Name,
    File,
    FileKey,
    Host,
    Port,
    Database,
    CaFile,
    SshHost,
    SshPort,
    SshUsername,
    SshKey,
}

public enum class FieldProblem {
    Required,

    /** Not a number from 1 to 65535. */
    NotAPort,

    /** A host with a space, a slash or a scheme in it. */
    NotAHost,
}

public enum class SshLogin { Password, PrivateKey }

/** A certificate or a key the connection uses. It waits in the app's staging folder while [isNew]. */
public data class DraftFile(
    public val path: String,
    public val name: String,
    public val isNew: Boolean,
    /** What tells one key from another, as `ssh-keygen -l` shows it. */
    public val detail: String? = null,
    public val hasOwnPassphrase: Boolean = false,
) : Serializable

public sealed interface DraftDatabase : Serializable {
    /** A copy of a file the person picked. */
    public data class Picked(
        public val path: String,
        public val name: String,
        public val sizeBytes: Long,
        public val uri: String,
        /** What was in the original, see [FileOrigin.digest]. */
        public val digest: String,
        public val isWritable: Boolean,
        /** The app that made it may keep changes in a log that did not come along. */
        public val hasLog: Boolean,
        /** Encrypted, or no database at all. */
        public val needsKey: Boolean,
    ) : DraftDatabase {
        internal fun origin() = FileOrigin(uri, name, digest, isWritable)
    }

    /** An empty database, made when the connection is saved. */
    public data object Empty : DraftDatabase {
        private fun readResolve(): Any = Empty
    }

    /** The file of a connection that was saved before. It stays that connection's file. */
    public data class Saved(
        public val path: String,
    ) : DraftDatabase {
        public val name: String get() = File(path).name
    }
}

/**
 * A connection as the form has it: text stays as it was typed, so a problem can name its field. It goes into saved
 * state, so it never holds a password.
 */
public data class ConnectionDraft(
    public val engineId: String,
    public val name: String = "",
    public val file: DraftDatabase? = null,
    public val host: String = "",
    public val port: String = "",
    public val database: String = "",
    public val username: String = "",
    public val tlsMode: TlsModeTag = TlsModeTag.DISABLE,
    /** False while the mode still follows what the engine suggests for the port. */
    public val isTlsModeChosen: Boolean = false,
    public val caFile: DraftFile? = null,
    public val usesSsh: Boolean = false,
    public val sshHost: String = "",
    public val sshPort: String = "",
    public val sshUsername: String = "",
    public val sshLogin: SshLogin = SshLogin.Password,
    public val sshKey: DraftFile? = null,
    public val safeMode: SafeModeTag = SafeModeTag.SILENT,
    public val environment: Environment = Environment.None,
    public val color: ConnectionColor? = null,
) : Serializable {
    public val verifiesCertificate: Boolean
        get() = tlsMode in setOf(TlsModeTag.VERIFY_CA, TlsModeTag.VERIFY_FULL, TlsModeTag.STRICT)

    /** The name to save when none was typed. */
    public val suggestedName: String
        get() =
            when (val file = file) {
                is DraftDatabase.Picked -> File(file.name).nameWithoutExtension
                is DraftDatabase.Saved -> File(file.name).nameWithoutExtension
                DraftDatabase.Empty -> ""
                null -> listOf(database, host).map(String::trim).filter(String::isNotEmpty).joinToString("@")
            }

    public fun problems(engine: DriverInfo): Map<FormField, FieldProblem> =
        buildMap {
            if (engine.endpoint is EndpointInfo.File) fileProblems() else networkProblems(engine)
        }

    private fun MutableMap<FormField, FieldProblem>.fileProblems() {
        if (file == null) put(FormField.File, FieldProblem.Required)
        // The new file is named after its connection.
        if (file == DraftDatabase.Empty) require(FormField.Name, name)
    }

    private fun MutableMap<FormField, FieldProblem>.networkProblems(engine: DriverInfo) {
        checkHost(FormField.Host, host)
        checkPort(FormField.Port, port, isRequired = true)
        if (engine.databaseRequired) require(FormField.Database, database)
        if (!usesSsh) return
        checkHost(FormField.SshHost, sshHost)
        checkPort(FormField.SshPort, sshPort, isRequired = false)
        require(FormField.SshUsername, sshUsername)
        if (sshLogin == SshLogin.PrivateKey && sshKey == null) put(FormField.SshKey, FieldProblem.Required)
    }

    private fun MutableMap<FormField, FieldProblem>.require(
        field: FormField,
        text: String,
    ) {
        if (text.isBlank()) put(field, FieldProblem.Required)
    }

    private fun MutableMap<FormField, FieldProblem>.checkHost(
        field: FormField,
        text: String,
    ) {
        require(field, text)
        if (text.trim().any { it.isWhitespace() || it == '/' || it == '@' }) put(field, FieldProblem.NotAHost)
    }

    private fun MutableMap<FormField, FieldProblem>.checkPort(
        field: FormField,
        text: String,
        isRequired: Boolean,
    ) {
        if (isRequired) require(field, text)
        if (text.isNotBlank() && text.toPort() == null) put(field, FieldProblem.NotAPort)
    }

    /**
     * The record to save or test, once [problems] found none. What this form does not show stays as [saved] has it.
     * [filePath] is where the database file is by now.
     */
    internal fun toRecord(
        id: String,
        name: String,
        saved: ConnectionRecord?,
        filePath: String?,
    ): ConnectionRecord {
        val base = saved ?: emptyRecord(engineId)
        val common = base.copy(id = id, name = name, safeMode = safeMode, color = color?.id)
        if (filePath != null) return common.copy(database = filePath)
        return common.copy(
            host = host.trim(),
            port = port.toPort() ?: 0u,
            database = database.trim(),
            username = username.trim(),
            tls = base.tls.copy(mode = tlsMode, caFile = caFile?.path.takeIf { verifiesCertificate }),
            ssh = toSsh(base.ssh),
        )
    }

    private fun toSsh(saved: SshSettings?): SshSettings? {
        if (!usesSsh) return saved?.copy(enabled = false)
        val auth =
            when (sshLogin) {
                SshLogin.PrivateKey -> SshAuthTag.PrivateKey(sshKey?.path, hasPassphrase = true)
                SshLogin.Password -> SshAuthTag.Password
            }
        val base = saved ?: SshSettings(host = "", port = null, username = null, jumpHosts = emptyList(), auth = auth)
        return base.copy(
            host = sshHost.trim(),
            port = sshPort.toPort(),
            username = sshUsername.trim(),
            auth = auth,
            enabled = true,
        )
    }

    public companion object {
        public fun new(engine: DriverInfo): ConnectionDraft {
            val port = (engine.endpoint as? EndpointInfo.Network)?.defaultPort
            return ConnectionDraft(
                engineId = engine.id,
                port = port?.toString().orEmpty(),
                tlsMode = engine.suggestedTlsMode(port),
            )
        }

        internal fun from(
            record: ConnectionRecord,
            engine: DriverInfo,
            environment: Environment,
        ): ConnectionDraft {
            val ssh = record.ssh
            val key = (ssh?.auth as? SshAuthTag.PrivateKey)?.path
            return ConnectionDraft(
                engineId = record.driverId,
                name = record.name,
                file = DraftDatabase.Saved(record.database).takeIf { engine.endpoint is EndpointInfo.File },
                host = record.host,
                port = record.port.toText(),
                database = record.database,
                username = record.username,
                tlsMode = record.tls.mode,
                isTlsModeChosen = true,
                caFile = record.tls.caFile?.let(::savedFile),
                usesSsh = ssh != null && ssh.enabled != false,
                sshHost = ssh?.host.orEmpty(),
                sshPort = ssh?.port?.toText().orEmpty(),
                sshUsername = ssh?.username.orEmpty(),
                sshLogin = if (ssh?.auth is SshAuthTag.PrivateKey) SshLogin.PrivateKey else SshLogin.Password,
                sshKey = key?.let(::savedFile),
                // The level it runs at. The core keeps a stricter one that was stored when this comes back unchanged.
                safeMode = safeModeEnforced(record.safeMode),
                environment = environment,
                color = ConnectionColor.of(record.color),
            )
        }

        private fun savedFile(path: String) = DraftFile(path, File(path).name, isNew = false)

        private fun emptyRecord(engineId: String) =
            ConnectionRecord(
                id = "",
                name = "",
                driverId = engineId,
                host = "",
                port = 0u,
                database = "",
                username = "",
                authMode = AuthModeTag.PASSWORD,
                tls = TlsSettings(TlsModeTag.DISABLE, null, null, null, null),
                ssh = null,
                safeMode = SafeModeTag.SILENT,
                queryTimeoutSecs = null,
                color = null,
                groupId = null,
                lastOpenedMs = null,
                tags = emptyList(),
            )
    }
}

/** A port that takes nothing but TLS belongs to a cloud service, whose certificate anyone can verify. */
internal fun DriverInfo.suggestedTlsMode(port: UShort?): TlsModeTag =
    if (port != null && port in tlsPorts) TlsModeTag.VERIFY_FULL else defaultTlsMode

internal fun String.toPort(): UShort? = trim().toUShortOrNull()?.takeIf { it > 0u }

private fun UShort.toText(): String = if (this == 0.toUShort()) "" else toString()
