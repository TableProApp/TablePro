package app.tablepro.interop

/**
 * Owns a generated object that one coroutine may close while another uses it. [borrow] refuses a closed one with
 * [refusal], and the object is freed once the last borrower has given it back. UniFFI refuses only a call on a closed
 * object: one passed to the core as an argument reaches Rust as a freed address (uniffi-rs#3034).
 */
internal class Handle<T : AutoCloseable>(
    private val value: T,
    private val refusal: () -> Exception = { IllegalStateException("used after close") },
) : AutoCloseable {
    private var borrowers = 0

    @get:Synchronized
    var isClosed = false
        private set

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
        if (isClosed) throw refusal()
        borrowers += 1
        return value
    }

    @Synchronized
    fun giveBack() {
        borrowers -= 1
        if (isClosed && borrowers == 0) value.close()
    }

    @Synchronized
    override fun close() {
        if (isClosed) return
        isClosed = true
        if (borrowers == 0) value.close()
    }
}
