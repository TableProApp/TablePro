package app.tablepro.model.files

import android.system.ErrnoException
import android.system.OsConstants
import java.io.File
import java.io.IOException

/** The documents people reach with the system's picker, in another app or in the cloud. A uri names one. */
public interface Documents {
    public suspend fun describe(uri: String): DocumentInfo

    /** Copies the document to [target], a new file. [sizeBytes] is what its owner said, so a full device shows first. */
    public suspend fun read(
        uri: String,
        target: File,
        sizeBytes: Long?,
    )

    /** The [digest] of what the document holds now. Its size and date are only what its owner last noticed. */
    public suspend fun digest(uri: String): String

    /**
     * Replaces what the document holds with [source]. A [FileException] says with `isPartial` whether what was there is
     * gone already.
     */
    public suspend fun write(
        source: File,
        uri: String,
    )

    /** Deletes the document, as far as its owner lets this app. */
    public suspend fun delete(uri: String)

    /** Asks for access that outlives this process. False when this app will not be able to write the document. */
    public fun keepAccess(uri: String): Boolean

    public fun releaseAccess(uri: String)
}

public data class DocumentInfo(
    public val name: String,
    /** Null when the app that owns the document does not know. */
    public val sizeBytes: Long?,
    public val isWritable: Boolean,
)

public enum class FileProblem {
    /** The document was moved or deleted, or the app may no longer open it. */
    Gone,
    Unreadable,
    Unwritable,
    NoSpace,

    /** Far larger than any key or certificate. */
    TooLarge,

    /** No certificate is in the file or the text. */
    NotACertificate,
}

public class FileException(
    public val problem: FileProblem,
    cause: Throwable? = null,
    /** The file it was written to has part of it, and what it had before is lost. */
    public val isPartial: Boolean = false,
) : IOException(problem.name, cause)

/** Whether the device has no space left, which Android tells apart only in the cause. */
public val IOException.isNoSpace: Boolean
    get() = (cause as? ErrnoException)?.errno == OsConstants.ENOSPC
