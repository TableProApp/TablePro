package app.tablepro.interop

/**
 * Owns a generated object that is passed to the core as an argument. UniFFI hands Rust a freed address when such an
 * object is closed (uniffi-rs#3034), so [borrow] refuses a closed one and [close] waits for the last borrower.
 */
internal class Handle<T : AutoCloseable>(
    private val value: T,
) : AutoCloseable {
    private var borrowers = 0
    private var closed = false

    inline fun <R> borrow(use: (T) -> R): R {
        val borrowed = take()
        try {
            return use(borrowed)
        } finally {
            giveBack()
        }
    }

    @Synchronized
    fun take(): T {
        check(!closed) { "used after close" }
        borrowers += 1
        return value
    }

    @Synchronized
    fun giveBack() {
        borrowers -= 1
        if (closed && borrowers == 0) value.close()
    }

    @Synchronized
    override fun close() {
        if (closed) return
        closed = true
        if (borrowers == 0) value.close()
    }
}
