package app.tablepro.model.files

import app.tablepro.interop.DatabaseSession
import app.tablepro.interop.TableProCore
import app.tablepro.interop.TableProException
import app.tablepro.model.session.SessionStore
import kotlinx.coroutines.Deferred
import java.io.File
import java.io.RandomAccessFile

public sealed interface PickedDatabase {
    public val file: StagedFile

    /** [hasLog] means the app that made it writes to a log beside it, which the picker does not bring. */
    public class Readable(
        override val file: StagedFile,
        public val hasLog: Boolean,
    ) : PickedDatabase

    /** Encrypted, or no database at all: from the outside both look the same. */
    public class Locked(
        override val file: StagedFile,
    ) : PickedDatabase
}

/** Brings database files into the app, and what changed in them back out. */
public class DatabaseCopies(
    private val core: Deferred<TableProCore>,
    private val sessions: SessionStore<DatabaseSession>,
    private val files: AppFiles,
    private val documents: Documents,
) {
    /** Copies a picked document here and looks at whether it is a database. One that surely is none is refused. */
    public suspend fun pick(
        uri: String,
        engineId: String,
    ): PickedDatabase {
        val staged = files.stage(uri)
        return try {
            val hasLog = usesLog(staged.file)
            checkKey(staged.file.path, engineId, key = null)
            PickedDatabase.Readable(staged, hasLog)
        } catch (error: TableProException) {
            if (error.code == KEY_REQUIRED) return PickedDatabase.Locked(staged)
            files.remove(staged.file.path)
            throw error
        }
    }

    /** Opens the file once, so a wrong key shows before anything is saved. */
    public suspend fun checkKey(
        path: String,
        engineId: String,
        key: String?,
    ): Unit =
        core
            .await()
            .sessions
            .openFile(path, key = key, driverId = engineId)
            .close()

    /** Makes an empty database, which waits to be kept. */
    public suspend fun create(
        name: String,
        engineId: String,
    ): File {
        val file = files.stageNew(name)
        core
            .await()
            .sessions
            .openFile(file.path, create = true, driverId = engineId)
            .close()
        return file
    }

    /** Writes the connection's whole database to the document [uri], with changes no other app has seen yet. */
    public suspend fun saveCopy(
        connectionId: String,
        uri: String,
    ) {
        val copy = files.stageNew("copy")
        try {
            sessions.hold(connectionId).use { sessions.connect(connectionId).backUpFile(copy.path) }
            documents.write(copy, uri)
        } finally {
            files.remove(copy.path)
        }
    }

    /**
     * Writes the database back to the document it was copied from. False leaves that document alone, because it is not
     * the one the copy was made from any more, and [replaceChanged] writes over it.
     */
    public suspend fun saveBack(
        connectionId: String,
        path: String,
        replaceChanged: Boolean,
    ): Boolean {
        val origin = files.origin(path) ?: throw FileException(FileProblem.Gone)
        if (!replaceChanged && origin.differsFrom(documents.describe(origin.uri))) return false
        saveCopy(connectionId, origin.uri)
        val now = documents.describe(origin.uri)
        files.setOrigin(path, origin.copy(sizeBytes = now.sizeBytes, modifiedMs = now.modifiedMs))
        return true
    }

    // Two bytes of SQLite's header say it: https://www.sqlite.org/fileformat2.html#file_format_version_numbers
    private fun usesLog(file: File): Boolean =
        RandomAccessFile(file, "r").use { database ->
            if (database.length() < HEADER_BYTES) return false
            database.seek(READ_VERSION_AT)
            database.read() == LOGGED
        }

    private companion object {
        const val KEY_REQUIRED = "driver.file_key_required"
        const val HEADER_BYTES = 100
        const val READ_VERSION_AT = 19L
        const val LOGGED = 2
    }
}
