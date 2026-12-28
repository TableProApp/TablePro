package app.tablepro.model.browse

import androidx.lifecycle.SavedStateHandle
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import app.tablepro.ffi.CombinatorTag
import app.tablepro.ffi.EditLock
import app.tablepro.ffi.FilterOpTag
import app.tablepro.ffi.FilterRuleArg
import app.tablepro.ffi.FilterValueArg
import app.tablepro.ffi.TableFilterArg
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
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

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
        /** What was typed is in the table, and only the row as it is now could not be read. */
        public val wasSaved: Boolean = false,
    ) : RowUiState

    /** The row is not in the table any more. */
    public data class Gone(
        /** What was typed for it, by the name of its column, so it can still be copied. */
        public val typed: Map<String, FieldDraft> = emptyMap(),
    ) : RowUiState

    public data class Viewing(
        /** Counted from 1, over the whole table. Null for a row that is not on the page it was opened from any more. */
        public val number: Long?,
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
        public val isNew: Boolean,
        /** As in [Viewing]. A new row has none either. */
        public val number: Long?,
        public val fields: List<EditField>,
        /** Nobody knows whether the last save went through: the connection or the app ended before the answer. */
        public val isUnsure: Boolean = false,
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
        saves: RowSaves,
    ) : ViewModel() {
        private val mutableUiState = MutableStateFlow<RowUiState>(RowUiState.Loading)
        public val uiState: StateFlow<RowUiState> = mutableUiState.asStateFlow()

        private val hold = address.table?.let { sessions.hold(it.connectionId, it.database) }
        private val save = saves.of(address.table)
        private val drafts = SavedDrafts(savedState)
        private val isNew = address.place == null
        private var preparing: Job? = null
        private var source: RowSource? = null
        private var editor: TableEditor? = null

        /** The one [editor] is on. The connection may have another by now. */
        private var session: DatabaseSession? = null
        private var place = savedState[PLACE] ?: address.place ?: 0

        /** The row was found by its key alone, so what is around it is not known. */
        private var isAlone = false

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
            load(wasSaved = (uiState.value as? RowUiState.Failed)?.wasSaved == true)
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
            endEditing()
            if (isNew) mutableUiState.value = RowUiState.Done else reading(::show)
        }

        /** [draft] is null to take a change back. */
        public fun change(
            column: Int,
            draft: FieldDraft?,
        ) {
            updateField(column) { field ->
                field.copy(draft = draft?.takeIf { it != field.start }, problem = null, wasDropped = false)
            }
            (uiState.value as? RowUiState.Editing)?.let { drafts.keep(it.fields) }
        }

        /** Says whether the column can hold what was typed, once the person is done with the field. */
        public fun check(column: Int): Unit =
            reading {
                val field = (uiState.value as? RowUiState.Editing)?.fields?.find { it.column == column }
                val draft = field?.draft ?: return@reading
                val editor = editor ?: return@reading
                val problem = problemOf { editor.check(column, draft.toEdit(), isNew) }
                updateField(column) { if (it.draft == draft) it.copy(problem = problem) else it }
            }

        public fun save() {
            val isUnsure = (uiState.value as? RowUiState.Editing)?.isUnsure == true
            if (isNew && isUnsure) updateEditing { it.copy(step = SaveStep.AskingAgain) } else save(isConfirmed = false)
        }

        /** Yes to [SaveStep.Asking], or to [SaveStep.AskingAgain], after which Safe Mode still has its say. */
        public fun confirmSave(): Unit =
            save(isConfirmed = (uiState.value as? RowUiState.Editing)?.step is SaveStep.Asking)

        /** Stops a save or a delete under way, which still says how it ended. */
        public fun stopSaving() {
            // Once it is sent, the row may be there, and only the answer says so.
            if (save?.stop() != true) preparing?.cancel()
        }

        public fun dismissStep() {
            updateEditing { it.copy(step = null) }
            updateViewing { it.copy(delete = null) }
        }

        /** After a save nobody knows the end of: reads the row again, and keeps what was typed beside it. */
        public fun checkAgain() {
            address.table?.let { sessions.reconnectIfLost(it.connectionId, it.database) }
            load()
        }

        public fun askToDelete(): Unit = delete(isConfirmed = false)

        public fun confirmDelete(): Unit = delete(isConfirmed = true)

        /** [wasSaved] is for the read after a save, which stands even if the row can't be read again. */
        private fun load(wasSaved: Boolean = false) {
            viewModelScope.launch {
                // What is on the screen stays until the row was read again.
                mutableUiState.update { if (it is RowUiState.Failed) RowUiState.Loading else it }
                try {
                    read()?.let { if (savedState.get<Boolean>(IS_EDITING) == true) startEditing(it) else show(it) }
                } catch (error: TableProException) {
                    mutableUiState.update {
                        if (it is RowUiState.Editing && !wasSaved) {
                            it.copy(step = SaveStep.NotChecked(error))
                        } else {
                            RowUiState.Failed(error, wasSaved)
                        }
                    }
                }
            }
        }

        /** Reads the row, and the editor for its table with it. Null when the row is gone, which the state says then. */
        private suspend fun read(): RowSource? {
            // Rows open already are the ones the person picked from. After a save they are out of date.
            val open = if (source == null) address.sourceId?.let(sources::retain) else null
            val rows = open ?: address.table?.let { readRows(it) }
            if (rows == null) {
                mutableUiState.value = RowUiState.Gone()
                return null
            }
            source?.close()
            source = rows
            isAlone = false
            openEditor()
            if (isNew) {
                savedState[IS_EDITING] = true
            } else if (!find(rows.rows) && !findAlone()) {
                mutableUiState.value = RowUiState.Gone(drafts.all)
                return null
            }
            return source
        }

        private suspend fun openEditor() {
            val table = address.table ?: return
            val session = connect(table)
            val next = session.openTableEditor(table.table)
            editor?.close()
            editor = next
            this.session = session
        }

        private suspend fun connect(table: TableAddress) = sessions.connect(table.connectionId, table.database)

        /** A new row needs the table's columns only, so it reads one row. */
        private suspend fun readRows(
            table: TableAddress,
            filter: TableFilterArg? = null,
        ): RowSource {
            val view = address.view
            val page =
                when {
                    isNew -> connect(table).readTablePage(table.table, limit = 1)
                    filter != null -> connect(table).readTablePage(table.table, limit = 1, filter = filter)
                    else -> connect(table).readTablePage(table.table, view.size, view.offset, view.columnSort)
                }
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

        /** Looks past the page for a row other rows have pushed off it. */
        private suspend fun findAlone(): Boolean {
            val table = address.table ?: return false
            val known = savedState.get<ArrayList<String>>(KEY) ?: return false
            val names = keyColumns().mapNotNull { editor?.columns?.get(it)?.name }
            if (names.isEmpty() || names.size != known.size) return false
            val rules =
                names.zip(known) { name, value -> FilterRuleArg(name, FilterOpTag.EQ, FilterValueArg.Single(value)) }
            val alone = readRows(table, TableFilterArg(CombinatorTag.AND, rules, rawSql = null))
            source?.close()
            source = alone
            isAlone = true
            return find(alone.rows)
        }

        private suspend fun remember(rows: ResultSet) {
            if (!isAlone) savedState[PLACE] = place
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

        private fun number() = (address.view.offset + place + 1).takeUnless { isNew || isAlone }

        private suspend fun show(
            source: RowSource,
            delete: SaveStep? = null,
        ) {
            val keys = keyColumns().mapNotNull { editor?.columns?.get(it)?.name }.toSet()
            mutableUiState.value =
                RowUiState.Viewing(
                    number = number(),
                    hasPrevious = place > 0 && !isAlone,
                    hasNext = place + 1 < source.rows.rowCount() && !isAlone,
                    fields = source.rows.readFields(place.toLong(), source.columnCount, keys),
                    isInTable = address.table != null,
                    lock = editor?.lock(source.rows),
                    delete = delete,
                )
        }

        private suspend fun startEditing(source: RowSource) {
            val editor = editor ?: return
            if (!isNew && editor.lock(source.rows) != null) return show(source)
            val fields = drafts.restore(editor.fields(source.rows, place.toLong().takeUnless { isNew }))
            val wasSent = savedState.get<Boolean>(IS_SENT) == true
            if (wasSent && !isNew) {
                // The row as it is now says how that save ended.
                savedState[IS_SENT] = false
                if (fields.none { it.draft != null || it.wasDropped }) {
                    endEditing()
                    return show(source)
                }
            }
            mutableUiState.value = RowUiState.Editing(isNew, number(), fields, isUnsure = wasSent && isNew)
        }

        private fun endEditing() {
            drafts.clear()
            savedState[IS_EDITING] = false
            savedState[IS_SENT] = false
        }

        /** The rows and the editor of the session that is open now. One that was closed takes no change. */
        private suspend fun current(): RowSource? {
            val table = address.table ?: return null
            if (connect(table) === session) return source
            val before = uiState.value
            return read()?.also { source ->
                if (before is RowUiState.Editing) {
                    startEditing(source)
                    updateEditing { it.copy(step = before.step) }
                } else {
                    show(source, delete = (before as? RowUiState.Viewing)?.delete)
                }
            }
        }

        private fun save(isConfirmed: Boolean) {
            val save = save ?: return
            val state = uiState.value as? RowUiState.Editing ?: return
            if (state.step is SaveStep.Saving) return
            updateEditing { it.copy(step = SaveStep.Saving) }
            val job =
                viewModelScope.launch {
                    try {
                        val source = current() ?: return@launch
                        val editor = editor ?: return@launch
                        val fields = (uiState.value as? RowUiState.Editing)?.fields ?: return@launch
                        val problems = editor.take(fields, source.rows)
                        if (problems.isNotEmpty()) {
                            updateEditing { it.copy(step = null, fields = it.fields.with(problems)) }
                            return@launch
                        }
                        if (!editor.pending().hasChanges) return@launch discard()
                        val question = if (isConfirmed) null else editor.question()
                        if (question != null) return@launch updateEditing { it.copy(step = question) }
                        // Kept before it is sent, for Android may end the app before the answer.
                        savedState[IS_SENT] = true
                        settle(save.save(editor, source.rows))
                    } catch (error: TableProException) {
                        updateEditing { it.copy(step = error.beforeSaving()) }
                    }
                }
            preparing = job
            // Stopped before anything was sent.
            job.invokeOnCompletion { cause ->
                if (cause != null) updateEditing { if (it.step is SaveStep.Saving) it.copy(step = null) else it }
            }
        }

        /** Gives the editor what was typed, from the start each time. Returns the codes of what no column can hold. */
        private suspend fun TableEditor.take(
            fields: List<EditField>,
            rows: ResultSet,
        ): Map<Int, String> {
            discard()
            val row = if (isNew) rows.rowCount() else place.toLong()
            if (isNew) insertRow()
            return fields
                .filter { it.lock == null }
                .mapNotNull { field ->
                    val problem =
                        problemOf {
                            // What nobody touched in a new row can still be missing.
                            if (isNew) check(field.column, field.current.toEdit(), isNewRow = true)
                            field.draft?.let { setCell(rows, row, field.column, it.toEdit()) }
                        }
                    problem?.let { field.column to it }
                }.toMap()
        }

        private fun settle(result: RowSave.Result) {
            when (result) {
                RowSave.Result.NotSent -> {
                    savedState[IS_SENT] = false
                    updateEditing { it.copy(step = null) }
                }

                is RowSave.Result.Stopped -> {
                    val isUnknown = result.step is SaveStep.Unknown
                    // A new row that may be there already stays in doubt, whatever comes of the next try.
                    val wasUnsure = (uiState.value as? RowUiState.Editing)?.isUnsure == true
                    savedState[IS_SENT] = isUnknown || wasUnsure
                    updateEditing {
                        if (isUnknown) it.copy(step = null, isUnsure = true) else it.copy(step = result.step)
                    }
                }

                RowSave.Result.Saved -> {
                    endEditing()
                    if (isNew) mutableUiState.value = RowUiState.Done else load(wasSaved = true)
                }
            }
        }

        private fun delete(isConfirmed: Boolean) {
            val save = save ?: return
            if ((uiState.value as? RowUiState.Viewing)?.delete is SaveStep.Saving) return
            if (isConfirmed) updateViewing { it.copy(delete = SaveStep.Saving) }
            val job =
                viewModelScope.launch {
                    val step =
                        try {
                            val source = current() ?: return@launch
                            val editor = editor ?: return@launch
                            editor.discard()
                            editor.deleteRows(source.rows, listOf(place.toLong()))
                            if (!isConfirmed) {
                                editor.question()
                            } else {
                                when (val result = save.save(editor, source.rows)) {
                                    is RowSave.Result.Stopped -> {
                                        result.step
                                    }

                                    RowSave.Result.NotSent -> {
                                        null
                                    }

                                    RowSave.Result.Saved -> {
                                        mutableUiState.value = RowUiState.Done
                                        return@launch
                                    }
                                }
                            }
                        } catch (error: TableProException) {
                            error.beforeSaving()
                        }
                    updateViewing { it.copy(delete = step) }
                }
            preparing = job
            // Stopped before anything was sent.
            job.invokeOnCompletion { cause -> if (cause != null) updateViewing { it.copy(delete = null) } }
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
            const val IS_SENT = "is_sent"
        }
    }

private fun List<EditField>.with(problems: Map<Int, String>) = map { it.copy(problem = problems[it.column]) }
