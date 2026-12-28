package app.tablepro.model.browse

import app.tablepro.ffi.CellEdit
import app.tablepro.ffi.EditColumnInfo
import app.tablepro.ffi.EditStart
import app.tablepro.ffi.ValueKind
import app.tablepro.interop.ResultSet
import app.tablepro.interop.TableEditor
import app.tablepro.interop.TableProException

public sealed interface FieldValue {
    /** The database's NULL. */
    public data object Null : FieldValue

    /** The driver could not read the value. */
    public data object Unreadable : FieldValue

    public data class Text(
        /** JSON is laid out on lines. */
        public val text: String,
        /** The value goes on, and [RowViewModel.showMore] reads more of it. */
        public val isCut: Boolean,
        /** This is all the page shows. The clipboard still gets the whole value. */
        public val isLongest: Boolean = false,
    ) : FieldValue
}

public data class RowField(
    /** The column's place in the rows. */
    public val column: Int,
    public val name: String,
    /** As the server spells it. Empty when the engine names none. */
    public val typeName: String,
    public val kind: ValueKind,
    public val isKey: Boolean,
    public val value: FieldValue,
)

/** What a person put in a field. */
public sealed interface FieldDraft {
    public data class Text(
        public val text: String,
    ) : FieldDraft

    public data object Null : FieldDraft

    /** What the server fills in by itself. */
    public data object Default : FieldDraft

    public data class Toggle(
        public val value: Boolean,
    ) : FieldDraft
}

/** Why a field cannot be typed in, while others of the row can. */
public enum class FieldLock {
    /** The key of a saved row, which is how it is found. */
    Key,

    /** The server fills it in, such as a generated column. */
    Filled,

    /** No text writes a value of this type back. */
    Kind,

    /** Too long to edit on a phone. */
    Long,
}

public data class EditField(
    public val column: Int,
    public val name: String,
    public val typeName: String,
    public val kind: ValueKind,
    /** What is in the database, or what a new row begins with. */
    public val start: FieldDraft,
    /** What it is changed to. Null when it was not touched. */
    public val draft: FieldDraft? = null,
    public val lock: FieldLock? = null,
    public val takesNull: Boolean,
    public val takesEmpty: Boolean,
    public val takesDefault: Boolean,
    /** What an enum allows. */
    public val labels: List<String> = emptyList(),
    /** Any number of [labels] at once, with commas between. */
    public val takesMany: Boolean = false,
    /** The core's code for why the column cannot hold the draft. */
    public val problem: String? = null,
    /** A new row needs a value here, for the server fills in none. */
    public val isRequired: Boolean = false,
    /** What was typed here was too long to keep while Android had ended the app. */
    public val wasDropped: Boolean = false,
) {
    public val current: FieldDraft get() = draft ?: start
}

internal const val MAX_EDITED_CHARS = 100_000
private const val HEAD_CHARS = 1_000
private const val MAX_SHOWN_CHARS = 20_000

/** One row, each value cut at [HEAD_CHARS], for a value can be as long as a book. */
internal suspend fun ResultSet.readFields(
    row: Long,
    columnCount: Int,
    keys: Set<String>,
): List<RowField> {
    val kinds = window(row..row, 0 until columnCount, maxChars = 0)
    return columns().take(columnCount).mapIndexed { index, column ->
        val value =
            if (kinds.kind(row, index) == ValueKind.UNDECODABLE) {
                FieldValue.Unreadable
            } else {
                readValue(row, index, column.valueKind, HEAD_CHARS)
            }
        RowField(index, column.name, column.typeName, column.valueKind, column.name in keys, value)
    }
}

internal suspend fun ResultSet.readMore(
    row: Long,
    field: RowField,
): RowField {
    val value = readValue(row, field.column, field.kind, MAX_SHOWN_CHARS)
    val longest = (value as? FieldValue.Text)?.takeIf { it.isCut }?.copy(isCut = false, isLongest = true)
    return field.copy(value = longest ?: value)
}

private suspend fun ResultSet.readValue(
    row: Long,
    column: Int,
    kind: ValueKind,
    maxChars: Int,
): FieldValue {
    val head = cellTextHead(row, column, maxChars) ?: return FieldValue.Null
    val text = if (kind == ValueKind.JSON) layOutJson(head.text) else head.text
    return FieldValue.Text(text, head.cut)
}

/** What the editor offers for the saved row at [row], or for a new one when it is null. */
internal suspend fun TableEditor.fields(
    rows: ResultSet,
    row: Long?,
): List<EditField> {
    val read = rows.columns()
    return columns.mapIndexed { index, info ->
        val start = if (row == null) null else editStart(rows, row, index)
        val lock = if (row == null) info.lockInNewRow() else info.lock((start as? EditStart.Editable)?.text)
        EditField(
            column = index,
            name = info.name,
            typeName = read.getOrNull(index)?.typeName.orEmpty(),
            kind = info.kind,
            start =
                when {
                    row == null -> info.newRow.toDraft()
                    lock != null -> rows.lockedDraft(row, index)
                    else -> start.toDraft().orToggle(info.kind)
                },
            lock = lock,
            takesNull = info.nullable,
            takesEmpty = info.takesEmpty,
            takesDefault = if (row == null) info.newRow == CellEdit.Default else info.takesDefault,
            labels = info.labels,
            takesMany = info.multiple,
            isRequired = row == null && lock == null && !info.nullable && info.newRow != CellEdit.Default,
        )
    }
}

private fun EditColumnInfo.lockInNewRow() =
    when {
        editableInNewRow -> null
        newRow == CellEdit.Default -> FieldLock.Filled
        else -> FieldLock.Kind
    }

/** [text] is null when the core has none that writes the value back. */
private fun EditColumnInfo.lock(text: String?) =
    when {
        primaryKey -> FieldLock.Key
        !editable && !editableInNewRow && newRow == CellEdit.Default -> FieldLock.Filled
        !editable || text == null -> FieldLock.Kind
        text.length > MAX_EDITED_CHARS -> FieldLock.Long
        else -> null
    }

/** To be read beside the fields that can be changed. */
private suspend fun ResultSet.lockedDraft(
    row: Long,
    column: Int,
): FieldDraft = cellTextHead(row, column, HEAD_CHARS)?.let { FieldDraft.Text(it.text) } ?: FieldDraft.Null

private fun EditStart?.toDraft(): FieldDraft =
    if (this is EditStart.Editable && !isNull) FieldDraft.Text(text) else FieldDraft.Null

/** Engines without a type for it write a boolean as a number or a letter. */
private fun FieldDraft.orToggle(kind: ValueKind): FieldDraft =
    if (kind != ValueKind.BOOL || this !is FieldDraft.Text) {
        this
    } else {
        when (text.lowercase()) {
            "1", "t", "true" -> FieldDraft.Toggle(true)
            "0", "f", "false" -> FieldDraft.Toggle(false)
            else -> this
        }
    }

private fun CellEdit.toDraft(): FieldDraft = if (this == CellEdit.Default) FieldDraft.Default else FieldDraft.Null

internal fun FieldDraft.toEdit(): CellEdit =
    when (this) {
        is FieldDraft.Text -> CellEdit.Text(text)
        FieldDraft.Null -> CellEdit.Null
        FieldDraft.Default -> CellEdit.Default
        is FieldDraft.Toggle -> CellEdit.Toggle(value)
    }

/** Null when the column can hold the draft. */
internal inline fun problemOf(check: () -> Unit): String? =
    try {
        check()
        null
    } catch (error: TableProException) {
        error.code
    }
