package app.tablepro.interop

import android.content.Context
import app.tablepro.ffi.Core
import app.tablepro.ffi.DriverInfo
import app.tablepro.ffi.HostConfig
import app.tablepro.ffi.HostSecrets
import app.tablepro.interop.secrets.CoreHostSecrets
import app.tablepro.interop.secrets.KeystoreCipher
import app.tablepro.interop.secrets.SecretFile
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.io.File

/** The shared core. A process starts one and keeps it. */
public class TableProCore private constructor(
    core: Core,
) {
    /** The databases this app opens. */
    public val engines: List<DriverInfo> = core.drivers()
    public val drafts: EditorDrafts = EditorDrafts(translated { core.editorDrafts() })
    public val history: QueryHistory = QueryHistory { core.history() }
    private val unproved = UnprovedAnswers()
    public val library: ConnectionLibrary =
        ConnectionLibrary(translated { core.library() }, drafts, history, unproved)
    public val sessions: Sessions = Sessions(core, library, unproved)

    public companion object {
        /** Loads the native library and opens the app's data, off the caller's thread. */
        public suspend fun start(
            context: Context,
            clientVersion: String,
        ): TableProCore =
            withContext(Dispatchers.IO) {
                CoreLibrary.load(context)
                val secrets =
                    SecretFile(File(context.noBackupFilesDir, "secrets"), KeystoreCipher("app.tablepro.secrets"))
                open(File(context.filesDir, "core"), clientVersion, CoreHostSecrets(secrets))
            }

        internal fun open(
            storage: File,
            clientVersion: String,
            secrets: HostSecrets,
        ): TableProCore {
            storage.mkdirs()
            return translated { TableProCore(Core(HostConfig(clientVersion, storage.path), secrets)) }
        }
    }
}
