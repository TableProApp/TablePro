package app.tablepro.navigation

import androidx.navigation3.runtime.NavKey
import app.tablepro.ffi.ObjectEntry
import app.tablepro.ffi.ObjectKindTag
import app.tablepro.model.browse.PageView
import app.tablepro.model.browse.RowAddress
import app.tablepro.model.browse.TableAddress
import app.tablepro.model.grid.GridSort
import kotlinx.serialization.Serializable
import java.util.UUID

@Serializable
data object Connections : NavKey

/** One connection beside the list. */
@Serializable
data class ConnectionDetails(
    val connectionId: String,
) : NavKey

/** The engines to choose from. */
@Serializable
data object NewConnection : NavKey

/** The form for a new connection, or for the saved one [connectionId]. */
@Serializable
data class ConnectionForm(
    val engineId: String? = null,
    val connectionId: String? = null,
) : NavKey

@Serializable
data class Workspace(
    val connectionId: String,
) : NavKey

// The screens below are inside a workspace, so they leave the connection out.

@Serializable
data object ObjectList : NavKey

@Serializable
data object QueryList : NavKey

@Serializable
data object HistoryList : NavKey

@Serializable
data class Table(
    /** Null for the database the connection was saved with. */
    val database: String?,
    val schema: String?,
    val name: String,
    val kind: ObjectKindTag,
) : NavKey {
    fun address(connectionId: String) = TableAddress(connectionId, database, schema, name)
}

/** [table] over the form of a new row that may be in it already. The newest rows are first, and nothing changes there. */
@Serializable
data class TableLook(
    val table: Table,
) : NavKey

/** A function, a trigger, or anything else that has a statement and no rows. */
@Serializable
data class Definition(
    val database: String?,
    val schema: String?,
    val name: String,
    val kind: ObjectKindTag,
    val parentTable: String?,
) : NavKey {
    fun entry() = ObjectEntry(schema, name, kind, parentTable)
}

/** A key of a key-value store. */
@Serializable
data class StoredKey(
    val database: String?,
    val key: String,
) : NavKey

/** One row, or a new one when [place] is null. */
@Serializable
data class Row(
    /** Null for rows that are only looked at. */
    val table: Table?,
    val sourceId: String?,
    val offset: Long,
    val size: Int,
    val sortColumn: Int?,
    val sortAscending: Boolean,
    val place: Int?,
    /** Each opening is its own screen: this one may have moved on to another row since. */
    val opening: String = UUID.randomUUID().toString(),
) : NavKey {
    constructor(table: Table?, sourceId: String?, view: PageView, place: Int?) : this(
        table = table,
        sourceId = sourceId,
        offset = view.offset,
        size = view.size,
        sortColumn = view.sort?.column,
        sortAscending = view.sort?.ascending == true,
        place = place,
    )

    fun address(connectionId: String): RowAddress {
        val sort = sortColumn?.let { GridSort(it, sortAscending) }
        return RowAddress(table?.address(connectionId), sourceId, PageView(offset, size, sort), place)
    }
}

/** A query by the id of its draft. */
@Serializable
data class Query(
    val id: String,
) : NavKey

/** What the last run of a query gave. After the process was killed there is nothing, and nothing runs again. */
@Serializable
data class Results(
    val queryId: String,
) : NavKey

// Two taps can land in one frame, before the screen they were meant for is gone. The back stack knows at once, so it
// decides: a second tap neither opens a screen twice nor takes the one below away.

internal fun MutableList<NavKey>.open(screen: NavKey) {
    if (screen !in this) add(screen)
}

/** Opens [screen] beside or over [from], in place of what was opened from there before. */
internal fun MutableList<NavKey>.openFrom(
    from: NavKey,
    screen: NavKey,
) {
    if (from !in this || getOrNull(indexOf(from) + 1) == screen) return
    closeAfter(from)
    add(screen)
}

internal fun MutableList<NavKey>.leave(screen: NavKey) {
    remove(screen)
}

/** Leaves [screen] and all that was opened from it. */
internal fun MutableList<NavKey>.leaveAll(screen: NavKey) {
    val from = indexOf(screen)
    if (from >= 0) subList(from, size).clear()
}

/** Leaves what was opened from [screen], or [screen] itself once nothing is. */
internal fun MutableList<NavKey>.close(screen: NavKey) = if (last() == screen) leaveAll(screen) else closeAfter(screen)

/** Leaves what was opened from [screen]. */
internal fun MutableList<NavKey>.closeAfter(screen: NavKey) {
    val next = indexOf(screen) + 1
    if (next > 0) subList(next, size).clear()
}
