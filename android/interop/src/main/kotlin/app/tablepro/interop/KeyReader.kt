package app.tablepro.interop

import app.tablepro.ffi.KeyWindowInfo
import app.tablepro.ffi.KeyReader as CoreKeyReader

/** The value of one key, read a part at a time into one set of rows. */
public class KeyReader internal constructor(
    reader: CoreKeyReader,
) : AutoCloseable {
    private val handle = Handle(reader)

    /** Reads the next part, and says what the key is. Null when there is no such key. */
    public suspend fun readMore(): KeyWindowInfo? =
        handle.borrow { reader -> coreCall { cancel -> reader.readMore(cancel) } }

    /**
     * The rows read so far, which later parts are added to. Null for a type the core does not read. After
     * `KeyWindowInfo.restarted` they are other rows, since the key became one of another type. The caller closes them.
     */
    public fun openRows(): ResultSet? = handle.borrow { it.rows() }?.let(::ResultSet)

    override fun close(): Unit = handle.close()
}
