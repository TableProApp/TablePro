package app.tablepro.interop

import app.tablepro.ffi.CellEdit
import app.tablepro.ffi.EditColumnInfo
import app.tablepro.ffi.EditLock
import app.tablepro.ffi.EditStart
import app.tablepro.ffi.PendingSummary
import app.tablepro.ffi.RowSaveOutcome
import app.tablepro.ffi.SavePreview
import app.tablepro.ffi.ResultSet as CoreResultSet
import app.tablepro.ffi.TableEditor as CoreTableEditor

/** The unsaved edits of one table, and the statements that save them. Rows are given by their place in a [ResultSet]. */
public class TableEditor internal constructor(
    editor: CoreTableEditor,
) : AutoCloseable {
    private val handle = Handle(editor)

    public val columns: List<EditColumnInfo> = editor.columns()

    /** Why no row of [rows] can be changed. Null when they can. */
    public fun lock(rows: ResultSet): EditLock? = use(rows) { editor, set -> editor.lockFor(set) }

    public fun editStart(
        rows: ResultSet,
        row: Long,
        column: Int,
    ): EditStart = use(rows) { editor, set -> editor.editStart(set, row.toULong(), column.toUInt()) }

    public fun setCell(
        rows: ResultSet,
        row: Long,
        column: Int,
        edit: CellEdit,
    ): PendingSummary = use(rows) { editor, set -> editor.setCell(set, row.toULong(), column.toUInt(), edit) }

    /** Reads [edit] as a save will, and throws the core's reason when the column cannot hold it. */
    public fun check(
        column: Int,
        edit: CellEdit,
        isNewRow: Boolean,
    ): Unit = translated { handle.borrow { it.check(column.toUInt(), edit, isNewRow) } }

    /** Adds a row. Its place is after the last of the rows it is saved with. */
    public fun insertRow(): PendingSummary = translated { handle.borrow { it.insertRow() } }

    /** Marks rows for the next save to delete. */
    public fun deleteRows(
        rows: ResultSet,
        places: List<Long>,
    ): PendingSummary = use(rows) { editor, set -> editor.deleteRows(set, places.map(Long::toULong)) }

    public fun pending(): PendingSummary = handle.borrow { it.pending() }

    public fun discard(): PendingSummary = translated { handle.borrow { it.discard() } }

    /** The statements a save would run now, and whether Safe Mode asks first. */
    public fun preview(): SavePreview = translated { handle.borrow { it.preview() } }

    /**
     * Saves every pending change in one transaction. [confirmed] answers Safe Mode's question. Cancelling the caller
     * still returns whether the rows were saved, which only `RowSaveOutcome.Unknown` leaves open.
     */
    public suspend fun save(
        rows: ResultSet,
        confirmed: Boolean,
    ): RowSaveOutcome = use(rows) { editor, set -> coreCall { cancel -> editor.save(set, confirmed, cancel) } }

    override fun close(): Unit = handle.close()

    private inline fun <T> use(
        rows: ResultSet,
        work: (CoreTableEditor, CoreResultSet) -> T,
    ): T = translated { handle.borrow { editor -> rows.handle.borrow { set -> work(editor, set) } } }
}
