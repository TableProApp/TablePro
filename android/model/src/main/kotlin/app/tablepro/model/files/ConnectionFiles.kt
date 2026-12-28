package app.tablepro.model.files

import app.tablepro.ffi.ConnectionRecord
import app.tablepro.ffi.SshAuthTag
import app.tablepro.interop.ConnectionLibrary
import kotlinx.coroutines.flow.first

/** Deletes the files [before] had, unless a connection still uses them: a duplicate shares the ones it was made from. */
internal suspend fun AppFiles.removeUnused(
    before: ConnectionRecord,
    library: ConnectionLibrary,
) {
    val used =
        library.connections
            .first()
            .flatMap { it.record.files() }
            .toSet()
    before.files().filter { it !in used }.forEach { remove(it) }
}

private fun ConnectionRecord.files(): List<String> =
    listOfNotNull(
        // A server's database is a name, which is never in the app's own folder.
        database.takeIf(String::isNotEmpty),
        tls.caFile,
        (ssh?.auth as? SshAuthTag.PrivateKey)?.path,
    )
