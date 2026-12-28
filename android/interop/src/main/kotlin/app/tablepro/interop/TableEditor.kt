package app.tablepro.interop

import app.tablepro.ffi.CellEdit
import app.tablepro.ffi.EditColumnInfo
import app.tablepro.ffi.EditLock
import app.tablepro.ffi.EditStart
import app.tablepro.ffi.PendingSummary
import app.tablepro.ffi.RowSaveOutcome
import app.tablepro.ffi.SavePreview
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import app.tablepro.ffi.ResultSet as CoreResultSet
import app.tablepro.ffi.TableEditor as CoreTableEditor

/**
 * The unsaved edits of one table, and the statements that save them. Rows are given by their place in a [ResultSet].
 * The core works each call out from the row's values, which can be long, so none of them runs on the caller's thread.
 */
public class TableEditor internal constructor(
    editor: CoreTableEditor,
) : AutoCloseable {
    private val handle = Handle(editor)

    public val columns: List<EditColumnInfo> = editor.columns()

    /** Why no row of [rows] can be changed. Null when they can. */
    public suspend fun lock(rows: ResultSet): EditLock? = use(rows) { editor, set -> editor.lockFor(set) }

    public suspend fun editStart(
        rows: ResultSet,
        row: Long,
        column: Int,
    ): EditStart = use(rows) { editor, set -> editor.editStart(set, row.toULong(), column.toUInt()) }

    public suspend fun setCell(
        rows: ResultSet,
        row: Long,
        column: Int,
        edit: CellEdit,
    ): PendingSummary = use(rows) { editor, set -> editor.setCell(set, row.toULong(), column.toUInt(), edit) }

    /** Reads [edit] as a save will, and throws the core's reason when the column cannot hold it. */
    public suspend fun check(
        column: Int,
        edit: CellEdit,
        isNewRow: Boolean,
    ): Unit = use { it.check(column.toUInt(), edit, isNewRow) }

    /** Adds a row. Its place is after the last of the rows it is saved with. */
    public suspend fun insertRow(): PendingSummary = use { it.insertRow() }

    /** Marks rows for the next save to delete. */
    public suspend fun deleteRows(
        rows: ResultSet,
        places: List<Long>,
    ): PendingSummary = use(rows) { editor, set -> editor.deleteRows(set, places.map(Long::toULong)) }

    public suspend fun pending(): PendingSummary = use { it.pending() }

    public suspend fun discard(): PendingSummary = use { it.discard() }

    /** The statements a save would run now, and whether Safe Mode asks first. */
    public suspend fun preview(): SavePreview = use { it.preview() }

    /**
     * Saves every pending change in one transaction. [confirmed] answers Safe Mode's question. Cancelling the caller
     * still returns whether the rows were saved, which only `RowSaveOutcome.Unknown` leaves open.
     */
    public suspend fun save(
        rows: ResultSet,
        confirmed: Boolean,
    ): RowSaveOutcome =
        handle.borrow { editor ->
            rows.handle.borrow { set -> coreCall { cancel -> editor.save(set, confirmed, cancel) } }
        }

    override fun close(): Unit = handle.close()

    private suspend fun <T> use(work: (CoreTableEditor) -> T): T =
        withContext(Dispatchers.Default) { translated { handle.borrow(work) } }

    private suspend fun <T> use(
        rows: ResultSet,
        work: (CoreTableEditor, CoreResultSet) -> T,
    ): T = use { editor -> rows.handle.borrow { set -> work(editor, set) } }
}
