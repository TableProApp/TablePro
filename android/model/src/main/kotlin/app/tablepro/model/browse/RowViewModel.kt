package app.tablepro.model.browse

import androidx.lifecycle.SavedStateHandle
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import app.tablepro.ffi.EditLock
import app.tablepro.interop.DatabaseSession
import app.tablepro.interop.ResultSet
import app.tablepro.interop.TableEditor
import app.tablepro.interop.TableProException
import app.tablepro.model.grid.GridCopied
import app.tablepro.model.grid.copied
import app.tablepro.model.session.SessionStore
import app.tablepro.model.session.reconnectIfLost
import dagger.assisted.Assisted
import dagger.assisted.AssistedFactory
import dagger.assisted.AssistedInject
import dagger.hilt.android.lifecycle.HiltViewModel
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** Which row a page is about. */
public data class RowAddress(
    /** Null for rows that are only looked at, such as a query's. */
    public val table: TableAddress?,
    /** Where the rows are open already, see [RowSources]. They are read again when they are not. */
    public val sourceId: String?,
    /** The page the row is on. */
    public val view: PageView,
    /** The row's place on that page. Null for a new row. */
    public val place: Int?,
)

public sealed interface RowUiState {
    public data object Loading : RowUiState

    public data class Failed(
        public val error: TableProException,
    ) : RowUiState

    /** The rows it was among were read again, and it is not one of them. */
    public data object Gone : RowUiState

    public data class Viewing(
        /** Counted from 1, over the whole table. */
        public val number: Long,
        public val hasPrevious: Boolean,
        public val hasNext: Boolean,
        public val fields: List<RowField>,
        /** Whether it is a row of a table at all, or of a query. */
        public val isInTable: Boolean,
        /** Why a row of a table cannot be changed. Null when it can. */
        public val lock: EditLock?,
        /** The delete under way. */
        public val delete: SaveStep? = null,
    ) : RowUiState

    public data class Editing(
        /** Null for a new row. */
        public val number: Long?,
        public val fields: List<EditField>,
        public val step: SaveStep? = null,
    ) : RowUiState {
        public val hasChanges: Boolean get() = fields.any { it.draft != null }
    }

    /** Saved or deleted, with nothing left to show. */
    public data object Done : RowUiState
}

/** One row of a page: its values, and changing them. */
@HiltViewModel(assistedFactory = RowViewModel.Factory::class)
public class RowViewModel
    @AssistedInject
    constructor(
        @Assisted private val address: RowAddress,
        private val savedState: SavedStateHandle,
        private val sessions: SessionStore<DatabaseSession>,
        private val sources: RowSources,
        private val changes: TableChanges,
    ) : ViewModel() {
        private val mutableUiState = MutableStateFlow<RowUiState>(RowUiState.Loading)
        public val uiState: StateFlow<RowUiState> = mutableUiState.asStateFlow()

        private val hold = address.table?.let { sessions.hold(it.connectionId, it.database) }
        private val save = RowSave(viewModelScope)
        private val drafts = SavedDrafts(savedState)
        private var source: RowSource? = null
        private var editor: TableEditor? = null
        private var place = savedState[PLACE] ?: address.place ?: 0

        init {
            onWorkEnd {
                editor?.close()
                source?.close()
                hold?.close()
            }
            load()
        }

        public fun retry() {
            address.table?.let { sessions.reconnectIfLost(it.connectionId, it.database) }
            load()
        }

        public fun previous(): Unit = move(place - 1)

        public fun next(): Unit = move(place + 1)

        /** Reads more of a value that was cut. */
        public fun showMore(column: Int): Unit =
            reading { source ->
                val field =
                    (uiState.value as? RowUiState.Viewing)?.fields?.find { it.column == column } ?: return@reading
                val longer = source.rows.readMore(place.toLong(), field)
                updateViewing { state ->
                    state.copy(fields = state.fields.map { if (it.column == column) longer else it })
                }
            }

        /** The whole value, however much of it is shown. */
        public suspend fun copy(column: Int): GridCopied? =
            source?.let { source ->
                copied { source.rows.cellText(place.toLong(), column).orEmpty() }
            }

        public fun edit(): Unit =
            reading { source ->
                savedState[IS_EDITING] = true
                startEditing(source)
            }

        /** Leaves the form, and what was typed with it. */
        public fun discard() {
            drafts.clear()
            savedState[IS_EDITING] = false
            if (address.place == null) mutableUiState.value = RowUiState.Done else reading(::show)
        }

        /** [draft] is null to take a change back. */
        public fun change(
            column: Int,
            draft: FieldDraft?,
        ) {
            updateField(column) { field -> field.copy(draft = draft?.takeIf { it != field.start }, problem = null) }
            (uiState.value as? RowUiState.Editing)?.let { drafts.keep(it.fields) }
        }

        /** Says whether the column can hold what was typed, once the person is done with the field. */
        public fun check(column: Int): Unit =
            reading {
                val field = (uiState.value as? RowUiState.Editing)?.fields?.find { it.column == column }
                val draft = field?.draft ?: return@reading
                val editor = editor ?: return@reading
                val problem = problemOf { editor.check(column, draft.toEdit(), isNewRow = address.place == null) }
                updateField(column) { if (it.draft == draft) it.copy(problem = problem) else it }
            }

        public fun save(): Unit = save(isConfirmed = false)

        public fun confirmSave(): Unit = save(isConfirmed = true)

        /** Stops a save or a delete under way, which still says how it ended. */
        public fun stopSaving(): Unit = save.stop()

        public fun dismissStep() {
            updateEditing { it.copy(step = null) }
            updateViewing { it.copy(delete = null) }
        }

        /** After a save nobody knows the end of: reads the row again, and keeps what was typed beside it. */
        public fun checkAgain(): Unit = load()

        public fun askToDelete(): Unit = delete(isConfirmed = false)

        public fun confirmDelete(): Unit = delete(isConfirmed = true)

        private fun load() {
            viewModelScope.launch {
                // What is on the screen stays until the row was read again.
                mutableUiState.update { if (it is RowUiState.Failed) RowUiState.Loading else it }
                try {
                    // Rows open already are the ones the person picked from. After a save they are out of date.
                    val open = if (source == null) address.sourceId?.let(sources::retain) else null
                    val next = open ?: address.table?.let { readRows(it) }
                    if (next == null) {
                        mutableUiState.value = RowUiState.Gone
                        return@launch
                    }
                    source?.close()
                    source = next
                    openEditor()
                    when {
                        address.place == null -> startEditing(next)
                        !find(next.rows) -> mutableUiState.value = RowUiState.Gone
                        savedState.get<Boolean>(IS_EDITING) == true -> startEditing(next)
                        else -> show(next)
                    }
                } catch (error: TableProException) {
                    mutableUiState.value = RowUiState.Failed(error)
                }
            }
        }

        private suspend fun openEditor() {
            val table = address.table ?: return
            val next = session(table).openTableEditor(table.table)
            editor?.close()
            editor = next
        }

        private suspend fun session(table: TableAddress) = sessions.connect(table.connectionId, table.database)

        /** A new row needs the table's columns only, so it reads one row. */
        private suspend fun readRows(table: TableAddress): RowSource {
            val view = address.view
            val size = if (address.place == null) 1 else view.size
            val page = session(table).readTablePage(table.table, size, view.offset, view.columnSort)
            try {
                page.run
                    .outcome()
                    .error()
                    ?.let { throw it }
                val rows = checkNotNull(page.run.resultSet(0)) { "a table page has one result set" }
                return RowSource(rows, page.visibleColumns, onClose = page::close)
            } catch (error: Exception) {
                page.close()
                throw error
            }
        }

        /** Rows read again may have moved, so the row is known by its key. Without one it is known by its place. */
        private suspend fun find(rows: ResultSet): Boolean {
            val keys = keyColumns()
            val count = rows.rowCount().toInt()
            val known = savedState.get<ArrayList<String>>(KEY)
            if (known != null && keys.isNotEmpty() && (place >= count || rows.key(place, keys) != known)) {
                place = (0 until count).firstOrNull { rows.key(it, keys) == known } ?: return false
            }
            if (place >= count) return false
            remember(rows)
            return true
        }

        private suspend fun remember(rows: ResultSet) {
            savedState[PLACE] = place
            savedState[KEY] = rows.key(place, keyColumns())
        }

        private fun keyColumns() =
            editor
                ?.columns
                .orEmpty()
                .withIndex()
                .filter { it.value.primaryKey }
                .map { it.index }

        private suspend fun ResultSet.key(
            row: Int,
            columns: List<Int>,
        ) = columns.mapTo(ArrayList()) { cellText(row.toLong(), it).orEmpty() }

        private fun move(to: Int): Unit =
            reading { source ->
                val state = uiState.value as? RowUiState.Viewing ?: return@reading
                val isThere = if (to < place) state.hasPrevious else state.hasNext
                if (!isThere) return@reading
                place = to
                remember(source.rows)
                show(source)
            }

        private suspend fun show(source: RowSource) {
            val keys = keyColumns().mapNotNull { editor?.columns?.get(it)?.name }.toSet()
            mutableUiState.value =
                RowUiState.Viewing(
                    number = address.view.offset + place + 1,
                    hasPrevious = place > 0,
                    hasNext = place + 1 < source.rows.rowCount(),
                    fields = source.rows.readFields(place.toLong(), source.columnCount, keys),
                    isInTable = address.table != null,
                    lock = editor?.lock(source.rows),
                )
        }

        private suspend fun startEditing(source: RowSource) {
            val editor = editor ?: return
            val isNew = address.place == null
            editor.lock(source.rows)?.let {
                if (!isNew) return show(source)
            }
            val row = place.toLong().takeUnless { isNew }
            val fields = withContext(Dispatchers.Default) { editor.fields(source.rows, row) }
            mutableUiState.value =
                RowUiState.Editing(number = row?.let { address.view.offset + it + 1 }, fields = drafts.restore(fields))
        }

        private fun save(isConfirmed: Boolean) {
            val state = uiState.value as? RowUiState.Editing ?: return
            if (state.step is SaveStep.Saving) return
            reading { source ->
                val editor = editor ?: return@reading
                try {
                    val problems = editor.take(state.fields, source.rows)
                    if (problems.isNotEmpty()) {
                        updateEditing { it.copy(step = null, fields = it.fields.with(problems)) }
                        return@reading
                    }
                    if (!editor.pending().hasChanges) return@reading discard()
                    val question = if (isConfirmed) null else editor.question()
                    updateEditing { it.copy(step = question ?: SaveStep.Saving) }
                    if (question == null) settle(save.save(editor, source.rows))
                } catch (error: TableProException) {
                    updateEditing { it.copy(step = SaveStep.Failed(error)) }
                }
            }
        }

        /** Gives the editor what was typed, from the start each time. Returns the codes of what no column can hold. */
        private suspend fun TableEditor.take(
            fields: List<EditField>,
            rows: ResultSet,
        ): Map<Int, String> =
            withContext(Dispatchers.Default) {
                this@take.discard()
                val isNew = address.place == null
                val row = if (isNew) rows.rowCount() else place.toLong()
                if (isNew) insertRow()
                fields.filter { it.lock == null }.mapNotNull { field ->
                    val problem =
                        problemOf {
                            // What nobody touched in a new row can still be missing.
                            if (isNew) check(field.column, field.current.toEdit(), isNewRow = true)
                            field.draft?.let { setCell(rows, row, field.column, it.toEdit()) }
                        }
                    problem?.let { field.column to it }
                }
            }.toMap()

        private fun settle(result: RowSave.Result) {
            when (result) {
                RowSave.Result.NotSent -> {
                    updateEditing { it.copy(step = null) }
                }

                is RowSave.Result.Stopped -> {
                    updateEditing { it.copy(step = result.step) }
                    if (result.step is SaveStep.Unknown) address.table?.let(changes::tell)
                }

                RowSave.Result.Saved -> {
                    drafts.clear()
                    savedState[IS_EDITING] = false
                    address.table?.let(changes::tell)
                    if (address.place == null) mutableUiState.value = RowUiState.Done else load()
                }
            }
        }

        private fun delete(isConfirmed: Boolean) {
            val table = address.table ?: return
            if ((uiState.value as? RowUiState.Viewing)?.delete is SaveStep.Saving) return
            if (isConfirmed) updateViewing { it.copy(delete = SaveStep.Saving) }
            reading { source ->
                val editor = editor ?: return@reading
                val step =
                    try {
                        editor.discard()
                        editor.deleteRows(source.rows, listOf(place.toLong()))
                        if (!isConfirmed) return@reading updateViewing { it.copy(delete = editor.question()) }
                        when (val result = save.save(editor, source.rows)) {
                            is RowSave.Result.Stopped -> {
                                result.step
                            }

                            RowSave.Result.NotSent -> {
                                null
                            }

                            RowSave.Result.Saved -> {
                                changes.tell(table)
                                mutableUiState.value = RowUiState.Done
                                return@reading
                            }
                        }
                    } catch (error: TableProException) {
                        SaveStep.Failed(error)
                    }
                updateViewing { it.copy(delete = step) }
            }
        }

        private fun reading(work: suspend (RowSource) -> Unit) {
            val source = source ?: return
            viewModelScope.launch {
                try {
                    work(source)
                } catch (error: TableProException) {
                    mutableUiState.value = RowUiState.Failed(error)
                }
            }
        }

        private fun updateField(
            column: Int,
            change: (EditField) -> EditField,
        ) = updateEditing { state ->
            state.copy(fields = state.fields.map { if (it.column == column) change(it) else it })
        }

        private inline fun updateEditing(change: (RowUiState.Editing) -> RowUiState): Unit =
            mutableUiState.update { if (it is RowUiState.Editing) change(it) else it }

        private inline fun updateViewing(change: (RowUiState.Viewing) -> RowUiState): Unit =
            mutableUiState.update { if (it is RowUiState.Viewing) change(it) else it }

        @AssistedFactory
        public interface Factory {
            public fun create(address: RowAddress): RowViewModel
        }

        private companion object {
            const val PLACE = "place"
            const val KEY = "key"
            const val IS_EDITING = "is_editing"
        }
    }

private fun List<EditField>.with(problems: Map<Int, String>) = map { it.copy(problem = problems[it.column]) }
