package app.tablepro.files

import android.content.ContentResolver
import android.content.Intent
import android.database.Cursor
import android.net.Uri
import android.os.ParcelFileDescriptor
import android.os.storage.StorageManager
import android.provider.DocumentsContract
import android.provider.DocumentsContract.Document
import android.provider.OpenableColumns
import android.system.ErrnoException
import android.system.Os
import android.system.OsConstants
import app.tablepro.model.files.DocumentInfo
import app.tablepro.model.files.Documents
import app.tablepro.model.files.FileException
import app.tablepro.model.files.FileProblem
import app.tablepro.model.files.digest
import app.tablepro.model.files.isNoSpace
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runInterruptible
import java.io.File
import java.io.FileNotFoundException
import java.io.FileOutputStream
import java.io.IOException
import java.io.InputStream

/** The documents Android's picker gives, through the app that owns each one. */
class SystemDocuments(
    private val resolver: ContentResolver,
    private val storage: StorageManager,
) : Documents {
    override suspend fun describe(uri: String): DocumentInfo =
        reaching(FileProblem.Unreadable) {
            // Not every app has every column, and some refuse a query that names one they lack.
            resolver.query(uri.toUri(), null, null, null, null)?.use { row ->
                if (!row.moveToFirst()) throw FileException(FileProblem.Gone)
                DocumentInfo(
                    name = row.text(OpenableColumns.DISPLAY_NAME).orEmpty(),
                    sizeBytes = row.number(OpenableColumns.SIZE),
                    isWritable = (row.number(Document.COLUMN_FLAGS) ?: 0) and WRITABLE != 0L,
                )
            } ?: throw FileException(FileProblem.Gone)
        }

    override suspend fun read(
        uri: String,
        target: File,
        sizeBytes: Long?,
    ): Unit =
        reaching(FileProblem.Unreadable) {
            val document = resolver.openInputStream(uri.toUri()) ?: throw FileException(FileProblem.Gone)
            document.use { source ->
                target.outputStream().use { copy ->
                    if (sizeBytes != null) allocate(copy, sizeBytes)
                    // The size was only what the document's owner said.
                    copy.channel.truncate(source.copyTo(copy))
                }
            }
        }

    override suspend fun digest(uri: String): String =
        reaching(FileProblem.Unreadable) {
            val document = resolver.openInputStream(uri.toUri()) ?: throw FileException(FileProblem.Gone)
            document.use(InputStream::digest)
        }

    override suspend fun write(
        source: File,
        uri: String,
    ) {
        var isPartial = false
        try {
            reaching(FileProblem.Unwritable) {
                source.inputStream().use { whole ->
                    val document =
                        openWhole(uri.toUri())?.also { makeRoom(it, source.length()) }
                            ?: resolver.openFileDescriptor(uri.toUri(), "wt")
                            ?: throw FileException(FileProblem.Gone)
                    isPartial = true
                    ParcelFileDescriptor.AutoCloseOutputStream(document).use { target ->
                        val size = whole.copyTo(target)
                        if (document.isFile) {
                            // A document that was longer would keep its old end.
                            target.channel.truncate(size)
                            target.fd.sync()
                        }
                    }
                }
            }
        } catch (error: FileException) {
            throw if (isPartial) FileException(error.problem, error.cause, isPartial = true) else error
        }
    }

    override suspend fun delete(uri: String) {
        try {
            reaching(FileProblem.Unwritable) { DocumentsContract.deleteDocument(resolver, uri.toUri()) }
        } catch (_: FileException) {
            // It is gone already, or its owner does not let another app delete it.
        } catch (_: UnsupportedOperationException) {
            // As above.
        }
    }

    override fun keepAccess(uri: String): Boolean =
        take(uri, Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION)

    override fun releaseAccess(uri: String) {
        val flags = Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION
        try {
            resolver.releasePersistableUriPermission(uri.toUri(), flags)
        } catch (_: SecurityException) {
            // It was never given, or Android has taken it back.
        }
    }

    /** With what the document has still in it. Null for one its owner only takes in from the start, as cloud apps do. */
    private fun openWhole(uri: Uri): ParcelFileDescriptor? {
        val document =
            try {
                resolver.openFileDescriptor(uri, "rw")
            } catch (_: IOException) {
                null
            } catch (_: IllegalArgumentException) {
                null
            } catch (_: UnsupportedOperationException) {
                null
            } ?: return null
        if (document.isFile) return document
        document.close()
        return null
    }

    /** Refuses a write that will not fit before anything in [document] is lost. Closes it then. */
    private fun makeRoom(
        document: ParcelFileDescriptor,
        sizeBytes: Long,
    ) {
        val file = document.fileDescriptor
        val before = Os.fstat(file).st_size
        val missing = sizeBytes - before
        if (missing <= 0) return
        try {
            storage.allocateBytes(file, sizeBytes)
        } catch (error: IOException) {
            // It also refuses a card or a stick it does not manage, so the space itself decides.
            Os.ftruncate(file, before)
            val space = Os.fstatvfs(file)
            if (space.f_bavail * space.f_frsize >= missing) return
            document.close()
            throw FileException(FileProblem.NoSpace, error)
        }
    }

    private val ParcelFileDescriptor.isFile get() = OsConstants.S_ISREG(Os.fstat(fileDescriptor).st_mode)

    /** Takes the space at once. Android empties other apps' caches for it, which it does not do for a plain write. */
    private fun allocate(
        file: FileOutputStream,
        sizeBytes: Long,
    ) {
        try {
            storage.allocateBytes(file.fd, sizeBytes)
        } catch (error: IOException) {
            throw FileException(FileProblem.NoSpace, error)
        }
    }

    private fun take(
        uri: String,
        flags: Int,
    ): Boolean =
        try {
            resolver.takePersistableUriPermission(uri.toUri(), flags)
            true
        } catch (_: SecurityException) {
            false
        }

    /** Runs another app's code, which can block on its network and says what went wrong in many ways. */
    private suspend fun <T> reaching(
        problem: FileProblem,
        work: () -> T,
    ): T =
        try {
            runInterruptible(Dispatchers.IO) { work() }
        } catch (error: FileException) {
            throw error
        } catch (error: FileNotFoundException) {
            throw FileException(FileProblem.Gone, error)
        } catch (error: IOException) {
            throw FileException(if (error.isNoSpace) FileProblem.NoSpace else problem, error)
        } catch (error: ErrnoException) {
            throw FileException(if (error.errno == OsConstants.ENOSPC) FileProblem.NoSpace else problem, error)
        } catch (error: SecurityException) {
            throw FileException(FileProblem.Gone, error)
        } catch (error: IllegalArgumentException) {
            // What the platform's own provider answers for a document that was deleted.
            throw FileException(FileProblem.Gone, error)
        }

    private fun Cursor.text(column: String): String? = at(column)?.let(::getString)

    private fun Cursor.number(column: String): Long? = at(column)?.let(::getLong)

    private fun Cursor.at(column: String): Int? = getColumnIndex(column).takeIf { it >= 0 && !isNull(it) }

    private fun String.toUri(): Uri = Uri.parse(this)

    private companion object {
        const val WRITABLE = Document.FLAG_SUPPORTS_WRITE.toLong()
    }
}
