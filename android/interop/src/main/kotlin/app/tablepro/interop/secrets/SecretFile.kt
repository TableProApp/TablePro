package app.tablepro.interop.secrets

import java.io.DataInputStream
import java.io.DataOutputStream
import java.io.EOFException
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.nio.file.Files
import java.nio.file.StandardCopyOption.ATOMIC_MOVE
import java.security.GeneralSecurityException

/**
 * Named secrets in one file, each sealed under the file's name and its own. The caller puts the file where backups do
 * not go, since the key stays on the device.
 *
 * A secret that does not open is reported and left alone: the Keystore can fail and work again a moment later.
 *
 * Not DataStore with Tink: the core asks from a thread that may block, which DataStore's coroutines give nothing, and
 * Tink's keyset would be a second key to keep and lose, for speed that a few passwords do not need.
 */
internal class SecretFile(
    private val file: File,
    private val cipher: SecretCipher,
) {
    @Synchronized
    @Throws(IOException::class, GeneralSecurityException::class)
    fun read(name: String): String? = records()[name]?.let { cipher.open(it, boundTo(name)).decodeToString() }

    @Synchronized
    @Throws(IOException::class, GeneralSecurityException::class)
    fun write(
        name: String,
        secret: String,
    ) {
        val sealed = cipher.seal(secret.encodeToByteArray(), boundTo(name))
        val kept =
            try {
                records()
            } catch (_: DamagedFileException) {
                setAside()
                emptyMap()
            }
        save(kept + (name to sealed))
    }

    @Synchronized
    @Throws(IOException::class)
    fun delete(matching: (String) -> Boolean) {
        val records = records()
        val kept = records.filterKeys { !matching(it) }
        if (kept.size < records.size) save(kept)
    }

    private fun boundTo(name: String) = "${file.name}\n$name".encodeToByteArray()

    private fun records(): Map<String, ByteArray> {
        if (!file.exists()) return emptyMap()
        try {
            DataInputStream(file.inputStream().buffered()).use { stream ->
                if (stream.readInt() != FORMAT) throw DamagedFileException(file)
                return (0 until stream.readInt()).associate { stream.readUTF() to stream.readNBytes() }
            }
        } catch (_: EOFException) {
            throw DamagedFileException(file)
        }
    }

    private fun DataInputStream.readNBytes(): ByteArray {
        val length = readInt()
        if (length !in 0..available()) throw DamagedFileException(file)
        return ByteArray(length).also(::readFully)
    }

    // Written beside the old file and moved over it, so a crash leaves one or the other whole.
    private fun save(records: Map<String, ByteArray>) {
        val next = File(file.path + ".new")
        FileOutputStream(next).use { output ->
            val stream = DataOutputStream(output.buffered())
            stream.writeInt(FORMAT)
            stream.writeInt(records.size)
            records.forEach { (name, sealed) ->
                stream.writeUTF(name)
                stream.writeInt(sealed.size)
                stream.write(sealed)
            }
            stream.flush()
            output.fd.sync()
        }
        Files.move(next.toPath(), file.toPath(), ATOMIC_MOVE)
    }

    private fun setAside() {
        Files.move(file.toPath(), File("${file.path}.damaged-${System.currentTimeMillis()}").toPath())
    }

    private companion object {
        const val FORMAT = 1
    }
}

internal class DamagedFileException(
    file: File,
) : IOException("${file.name} is not a file of secrets")
