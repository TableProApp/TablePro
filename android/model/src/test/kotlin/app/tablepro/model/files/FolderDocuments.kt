package app.tablepro.model.files

import java.io.File

/** Documents that are files in a folder of this computer, where a uri is a path. */
class FolderDocuments : Documents {
    val kept = mutableSetOf<String>()

    override suspend fun describe(uri: String): DocumentInfo {
        val file = File(uri)
        if (!file.isFile) throw FileException(FileProblem.Gone)
        return DocumentInfo(file.name, file.length(), file.lastModified(), file.canWrite())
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
        source.copyTo(File(uri), overwrite = true)
    }

    override fun keepAccess(uri: String): Boolean {
        kept += uri
        return true
    }

    override fun releaseAccess(uri: String) {
        kept -= uri
    }
}
