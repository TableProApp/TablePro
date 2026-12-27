package app.tablepro.interop

import app.tablepro.ffi.CellEdit
import app.tablepro.ffi.EditColumnInfo
import app.tablepro.ffi.EditLock
import app.tablepro.ffi.EditStart
import app.tablepro.ffi.PendingSummary
import app.tablepro.ffi.RowSaveOutcome
import app.tablepro.ffi.SavePreview
import app.tablepro.ffi.TableEditor as CoreTableEditor

/** The unsaved edits of one table, and the statements that save them. Rows are given by their place in a [ResultSet]. */
public class TableEditor internal constructor(
    private val editor: CoreTableEditor,
) : AutoCloseable {
    public val columns: List<EditColumnInfo> = editor.columns()

    /** Why no row of [rows] can be changed. Null when they can. */
    public fun lock(rows: ResultSet): EditLock? = rows.handle.borrow(editor::lockFor)

    public fun editStart(
        rows: ResultSet,
        row: Long,
        column: Int,
    ): EditStart = translated { rows.handle.borrow { editor.editStart(it, row.toULong(), column.toUInt()) } }

    public fun setCell(
        rows: ResultSet,
        row: Long,
        column: Int,
        edit: CellEdit,
    ): PendingSummary = translated { rows.handle.borrow { editor.setCell(it, row.toULong(), column.toUInt(), edit) } }

    public fun pending(): PendingSummary = editor.pending()

    public fun discard(): PendingSummary = translated { editor.discard() }

    /** The statements a save would run now, and whether Safe Mode asks first. */
    public fun preview(): SavePreview = translated { editor.preview() }

    /**
     * Saves every pending change in one transaction. [confirmed] answers Safe Mode's question. Cancelling the caller
     * still returns whether the rows were saved, which only `RowSaveOutcome.Unknown` leaves open.
     */
    public suspend fun save(
        rows: ResultSet,
        confirmed: Boolean,
    ): RowSaveOutcome = rows.handle.borrow { handle -> coreCall { cancel -> editor.save(handle, confirmed, cancel) } }

    override fun close(): Unit = editor.close()
}
