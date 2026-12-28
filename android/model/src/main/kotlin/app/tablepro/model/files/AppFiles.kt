package app.tablepro.model.files

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.withContext
import java.io.File
import java.io.IOException
import java.util.Properties
import java.util.UUID

public enum class FileKind(
    internal val folder: String,
) {
    Database("databases"),
    SshKey("ssh-keys"),
    Certificate("certificates"),
}

/** Where a database file came from, and what was there when it was last read or written. */
public data class FileOrigin(
    public val uri: String,
    public val name: String,
    /** The [InputStream.digest] of it. */
    public val digest: String,
    public val isWritable: Boolean,
    /** A write to it began and did not end, so it may hold half of what it should. */
    public val isUnfinished: Boolean = false,
)

/**
 * The files the app keeps for its connections. The core opens files by path and Android gives a picked document none, so
 * the app works on a copy.
 *
 * A picked file waits in [staging], where Android may clean up, until its connection is saved. Then it moves to
 * [storage]. Each has a folder of its own, since SQLite puts its log beside the database.
 */
public class AppFiles(
    storage: Lazy<File>,
    staging: Lazy<File>,
    private val documents: Documents,
) {
    // Android makes these folders when it is first asked where they are, which must not hold up the start.
    private val storage by storage
    private val staging by staging

    public constructor(storage: File, staging: File, documents: Documents) :
        this(lazyOf(storage), lazyOf(staging), documents)

    /** Copies the document [uri] here, under its own name. */
    public suspend fun stage(uri: String): StagedFile =
        onDisk {
            val info = documents.describe(uri)
            val target = newFile(safeName(info.name))
            try {
                documents.read(uri, target, info.sizeBytes)
            } catch (error: Throwable) {
                target.parentFile!!.deleteRecursively()
                throw error
            }
            StagedFile(target, FileOrigin(uri, info.name, target.digest(), info.isWritable))
        }

    /** Reads a document that is a key or a certificate. Nothing of it stays here. */
    public suspend fun readText(uri: String): PickedText =
        onDisk {
            // Asked first, so nobody waits for a film they picked by mistake.
            if ((documents.describe(uri).sizeBytes ?: 0) > TEXT_LIMIT_BYTES) throw FileException(FileProblem.TooLarge)
            val picked = stage(uri)
            try {
                if (picked.file.length() > TEXT_LIMIT_BYTES) throw FileException(FileProblem.TooLarge)
                PickedText(picked.origin.name, picked.file.readText())
            } finally {
                remove(picked.file.path)
            }
        }

    /** Writes [text] to a file here, for something that was pasted. */
    public suspend fun stageText(
        name: String,
        text: String,
    ): File = onDisk { newFile(safeName(name)).apply { writeText(text) } }

    /** An empty place for a file that is still to be made. */
    public suspend fun stageNew(name: String): File = onDisk { newFile(safeName(name)) }

    /**
     * An empty place for a file on its way out. Not in [staging]: Android empties the caches when it makes room for a
     * document, and would take away what is about to be written there.
     */
    internal suspend fun newOutgoing(): File = onDisk { File(newFolder(outgoing()), "copy") }

    /** Moves a staged file to stay, and gives its new path. */
    public suspend fun keep(
        path: String,
        kind: FileKind,
        origin: FileOrigin? = null,
    ): String =
        onDisk {
            val folder = File(path).parentFile!!
            val home = File(storage, "${kind.folder}/${folder.name}")
            home.parentFile!!.mkdirs()
            if (!folder.renameTo(home)) throw FileException(FileProblem.Gone)
            if (origin != null) {
                val isWritable = documents.keepAccess(origin.uri) && origin.isWritable
                writeOrigin(home, origin.copy(isWritable = isWritable))
            }
            File(home, File(path).name).path
        }

    /** Undoes [keep], when what the file was kept for could not be saved. */
    public suspend fun putBack(path: String): Unit =
        onDisk {
            val home = File(path).parentFile!!
            forgetOrigin(home)
            home.renameTo(File(staging, home.name))
        }

    /** Deletes a file with its folder. One the app does not own stays. */
    public suspend fun remove(path: String): Unit =
        withContext(NonCancellable + Dispatchers.IO) {
            if (!owns(path)) return@withContext
            val folder = File(path).parentFile!!
            forgetOrigin(folder)
            folder.deleteRecursively()
        }

    public suspend fun origin(path: String): FileOrigin? =
        withContext(Dispatchers.IO) { if (owns(path)) origin(File(path).parentFile!!) else null }

    internal suspend fun setOrigin(
        path: String,
        origin: FileOrigin,
    ): Unit = onDisk { writeOrigin(File(path).parentFile!!, origin) }

    /** Remembers a document that is about to get a copy, so half of one does not stay when the app ends meanwhile. */
    internal suspend fun startCopy(uri: String): Unit =
        onDisk {
            documents.keepAccess(uri)
            copies().mkdirs()
            copyNote(uri).writeText(uri)
        }

    internal suspend fun endCopy(uri: String): Unit =
        onDisk {
            copyNote(uri).delete()
            if (origins(File(storage, FileKind.Database.folder)).none { it.uri == uri }) documents.releaseAccess(uri)
        }

    /** The documents whose copy never ended. */
    internal suspend fun unendedCopies(): List<String> = onDisk { copies().listFiles().orEmpty().map(File::readText) }

    /** Takes away what was on its way out when the app ended. */
    internal suspend fun discardOutgoing(): Unit = onDisk { outgoing().deleteRecursively() }

    private fun outgoing() = File(storage, "outgoing")

    private fun copies() = File(storage, "copies")

    private fun copyNote(uri: String) = File(copies(), uri.byteInputStream().digest())

    private fun owns(path: String): Boolean =
        listOf(storage, staging).any { root -> File(path).parentFile?.parentFile?.startsWith(root) == true }

    private fun newFile(name: String): File {
        discardAbandoned()
        return File(newFolder(staging), name)
    }

    private fun newFolder(parent: File): File {
        val folder = File(parent, UUID.randomUUID().toString())
        if (!folder.mkdirs()) throw FileException(FileProblem.NoSpace)
        return folder
    }

    // A form that was swiped away never says it is done with its file.
    private fun discardAbandoned() {
        val old = System.currentTimeMillis() - ABANDONED_AFTER_MS
        staging.listFiles { file -> file.lastModified() < old }?.forEach(File::deleteRecursively)
    }

    private fun originFile(folder: File) = File(folder.parentFile, "${folder.name}.$ORIGIN")

    private fun origin(folder: File): FileOrigin? = originFile(folder).takeIf(File::isFile)?.let(::readOrigin)

    private fun origins(kind: File): List<FileOrigin> =
        kind.listFiles { file -> file.extension == ORIGIN }.orEmpty().mapNotNull(::readOrigin)

    private fun forgetOrigin(folder: File) {
        val origin = origin(folder) ?: return
        originFile(folder).delete()
        // The same document may have been picked for another connection.
        if (origins(folder.parentFile!!).none { it.uri == origin.uri }) documents.releaseAccess(origin.uri)
    }

    private fun readOrigin(file: File): FileOrigin? {
        val stored = Properties().apply { file.inputStream().use(::load) }
        return FileOrigin(
            uri = stored.getProperty(URI) ?: return null,
            name = stored.getProperty(NAME).orEmpty(),
            digest = stored.getProperty(DIGEST).orEmpty(),
            isWritable = stored.getProperty(WRITABLE).toBoolean(),
            isUnfinished = stored.getProperty(UNFINISHED).toBoolean(),
        )
    }

    private fun writeOrigin(
        folder: File,
        origin: FileOrigin,
    ) {
        val stored = Properties()
        stored[URI] = origin.uri
        stored[NAME] = origin.name
        stored[DIGEST] = origin.digest
        stored[WRITABLE] = origin.isWritable.toString()
        stored[UNFINISHED] = origin.isUnfinished.toString()
        // It is there in full or as it was, and on the disk before the write it tells of begins.
        val next = File(folder.parentFile, "${folder.name}.next")
        next.outputStream().use {
            stored.store(it, null)
            it.fd.sync()
        }
        if (!next.renameTo(originFile(folder))) throw FileException(FileProblem.NoSpace)
    }

    private suspend fun <T> onDisk(work: suspend () -> T): T =
        withContext(Dispatchers.IO) {
            try {
                work()
            } catch (error: FileException) {
                throw error
            } catch (error: IOException) {
                throw FileException(if (error.isNoSpace) FileProblem.NoSpace else FileProblem.Unreadable, error)
            }
        }

    private companion object {
        const val ABANDONED_AFTER_MS = 24 * 60 * 60 * 1000L
        const val TEXT_LIMIT_BYTES = 256 * 1024L
        const val ORIGIN = "origin"
        const val URI = "uri"
        const val NAME = "name"
        const val DIGEST = "digest"
        const val WRITABLE = "writable"
        const val UNFINISHED = "unfinished"
    }
}

public class StagedFile(
    public val file: File,
    public val origin: FileOrigin,
)

/** It may be a private key, so it does not print. */
public class PickedText(
    public val name: String,
    public val text: String,
) {
    override fun toString(): String = "PickedText"
}

/** A name another app gave, as one this app can put in a folder. SQLite adds an ending to it for its log. */
internal fun safeName(name: String): String {
    val clean = name.map { if (it == '/' || it == '\\' || it.isISOControl()) '_' else it }.joinToString("")
    val ending = clean.substringAfterLast('.', "").take(MAX_ENDING)
    val stem =
        clean
            .removeSuffix(".$ending")
            .trim('.', ' ')
            .take(MAX_STEM)
            .ifEmpty { "file" }
    return if (ending.isEmpty()) stem else "$stem.$ending"
}

// A name may have 255 bytes, and a letter can take four.
private const val MAX_STEM = 48
private const val MAX_ENDING = 10
