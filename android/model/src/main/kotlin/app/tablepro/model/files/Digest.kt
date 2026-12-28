package app.tablepro.model.files

import java.io.File
import java.io.InputStream
import java.security.MessageDigest

/** What tells one content of a file from another. */
public fun InputStream.digest(): String {
    val sha = MessageDigest.getInstance("SHA-256")
    val buffer = ByteArray(DEFAULT_BUFFER_SIZE)
    while (true) {
        val count = read(buffer)
        if (count < 0) break
        sha.update(buffer, 0, count)
    }
    return sha.digest().joinToString("") { "%02x".format(it) }
}

internal fun File.digest(): String = inputStream().use(InputStream::digest)
