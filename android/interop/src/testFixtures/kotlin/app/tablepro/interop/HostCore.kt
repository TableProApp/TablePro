package app.tablepro.interop

import app.tablepro.ffi.AuthModeTag
import app.tablepro.ffi.ConnectionRecord
import app.tablepro.ffi.HostSecrets
import app.tablepro.ffi.ProfileKindTag
import app.tablepro.ffi.SafeModeTag
import app.tablepro.ffi.SecretDeletionTag
import app.tablepro.ffi.SecretItemTag
import app.tablepro.ffi.SecretKindTag
import app.tablepro.ffi.TlsModeTag
import app.tablepro.ffi.TlsSettings
import java.io.File
import java.util.UUID
import java.util.concurrent.ConcurrentHashMap

/** The real core, built for this computer, with its data in [storage] and its secrets in memory. */
public fun hostCore(storage: File): TableProCore = TableProCore.open(storage, "test", MemorySecrets())

/** A saved connection to the SQLite file at [file]. */
public fun sqliteConnection(
    name: String,
    file: File,
): ConnectionRecord =
    ConnectionRecord(
        id = UUID.randomUUID().toString(),
        name = name,
        driverId = "sqlite",
        host = "",
        port = 0u,
        database = file.path,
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

private class MemorySecrets : HostSecrets {
    private val secrets = ConcurrentHashMap<Any, String>()

    override fun load(
        connectionId: String,
        kind: SecretKindTag,
    ): String? = secrets[connectionId to kind]

    override fun store(
        connectionId: String,
        kind: SecretKindTag,
        secret: String,
        label: String,
    ) {
        secrets[connectionId to kind] = secret
    }

    override fun relabel(
        connectionId: String,
        kind: SecretKindTag,
        label: String,
    ) = Unit

    override fun delete(
        connectionId: String,
        kind: SecretKindTag,
    ) {
        secrets -= connectionId to kind
    }

    override fun deleteConnection(connectionId: String) {
        SecretKindTag.entries.forEach { delete(connectionId, it) }
    }

    override fun deleteProfile(
        profileId: String,
        kind: ProfileKindTag,
    ) = SecretDeletionTag.DELETED

    override fun loadItem(item: SecretItemTag): String? = secrets[item]

    override fun storeItem(
        item: SecretItemTag,
        secret: String,
    ) {
        secrets[item] = secret
    }

    override fun deleteItem(item: SecretItemTag) {
        secrets -= item
    }
}
