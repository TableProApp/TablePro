package app.tablepro.interop

import app.tablepro.ffi.KeyWindowInfo
import app.tablepro.ffi.KeyReader as CoreKeyReader

/** The value of one key, read a part at a time into one set of rows. */
public class KeyReader internal constructor(
    reader: CoreKeyReader,
) : AutoCloseable {
    private val handle = Handle(reader)
    private var latest: ResultSet? = null

    /** Reads the next part, and says what the key is. Null when there is no such key. */
    public suspend fun readMore(): KeyWindowInfo? =
        handle.borrow { reader -> coreCall { cancel -> reader.readMore(cancel) } }

    /**
     * What was read so far. The same object until `KeyWindowInfo.restarted` says the key became one of another type:
     * then it is a new one, and the caller closes the old one.
     */
    @Synchronized
    public fun rows(restarted: Boolean = false): ResultSet? {
        if (restarted) latest = null
        return latest ?: handle.borrow { it.rows() }?.let(::ResultSet).also { latest = it }
    }

    override fun close() {
        latest?.close()
        handle.close()
    }
}
