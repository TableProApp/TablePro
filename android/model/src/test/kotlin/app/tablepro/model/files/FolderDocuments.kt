package app.tablepro.model.files

import java.io.File

/** Documents that are files in a folder of this computer, where a uri is a path. */
class FolderDocuments : Documents {
    val kept = mutableSetOf<String>()

    /** What Android does while it makes room for a document. */
    var makeRoom: () -> Unit = {}

    /** What the next writes fail with. */
    var failure: FileException? = null

    override suspend fun describe(uri: String): DocumentInfo {
        val file = File(uri)
        if (!file.isFile) throw FileException(FileProblem.Gone)
        return DocumentInfo(file.name, file.length(), file.canWrite())
    }

    override suspend fun read(
        uri: String,
        target: File,
        sizeBytes: Long?,
    ) {
        File(uri).copyTo(target)
    }

    override suspend fun write(
        source: File,
        uri: String,
    ) {
        makeRoom()
        failure?.let { failure ->
            // As far as a write gets that fails half way.
            if (failure.isPartial) File(uri).writeBytes(source.readBytes().copyOf(source.length().toInt() / 2))
            throw failure
        }
        source.copyTo(File(uri), overwrite = true)
    }

    override suspend fun digest(uri: String): String = File(uri).inputStream().use { it.digest() }

    override suspend fun delete(uri: String) {
        File(uri).delete()
    }

    override fun keepAccess(uri: String): Boolean {
        kept += uri
        return true
    }

    override fun releaseAccess(uri: String) {
        kept -= uri
    }
}
