package app.tablepro.interop

import com.sun.jna.Native
import com.sun.jna.Pointer

/** The C functions of `core/crates/ffi/src/window_abi.rs`, which pins the layout [read] relies on in a test. */
internal object WindowAbi {
    init {
        Native.register(WindowAbi::class.java, "tablepro_ffi")
    }

    /** Copies the window, because the core writes the next one over it. Null when its text would pass 4 GiB. */
    fun fetch(
        cursor: Long,
        firstRow: Long,
        rowCount: Int,
        firstColumn: Int,
        columnCount: Int,
        maxChars: Int,
    ): ResultWindow? =
        tablepro_cursor_fetch(cursor, firstRow, rowCount, firstColumn, columnCount, maxChars)?.let(::read)

    fun free(cursor: Long) = tablepro_cursor_free(cursor)

    private fun read(window: Pointer): ResultWindow {
        val rowCount = window.getInt(16)
        val columnCount = window.getInt(24)
        val cells = rowCount * columnCount
        val bitmap = (cells + 7) / 8
        val offsets = window.getPointer(72).getIntArray(0, cells + 1)
        return ResultWindow(
            firstRow = window.getLong(0),
            totalRows = window.getLong(8),
            rowCount = rowCount,
            firstColumn = window.getInt(20),
            columnCount = columnCount,
            isFinished = window.getInt(28) != 0,
            kinds = window.getPointer(40).getByteArray(0, cells),
            nulls = window.getPointer(48).getByteArray(0, bitmap),
            truncated = window.getPointer(56).getByteArray(0, bitmap),
            raw = window.getPointer(64).getLongArray(0, cells),
            offsets = offsets,
            text = window.getPointer(80).getByteArray(0, offsets[cells]),
        )
    }

    @JvmStatic
    @Suppress("ktlint:standard:function-naming")
    private external fun tablepro_cursor_fetch(
        cursor: Long,
        firstRow: Long,
        rowCount: Int,
        firstColumn: Int,
        columnCount: Int,
        maxChars: Int,
    ): Pointer?

    @JvmStatic
    @Suppress("ktlint:standard:function-naming")
    private external fun tablepro_cursor_free(cursor: Long)
}
