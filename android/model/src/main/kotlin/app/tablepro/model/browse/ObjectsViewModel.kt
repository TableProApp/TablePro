package app.tablepro.model.browse

import androidx.lifecycle.SavedStateHandle
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import app.tablepro.ffi.DatabaseLayoutTag
import app.tablepro.ffi.KeyKindTag
import app.tablepro.ffi.KeyListingInfo
import app.tablepro.ffi.ObjectEntry
import app.tablepro.ffi.ObjectKindTag
import app.tablepro.ffi.ObjectScopeArg
import app.tablepro.ffi.SchemaEntry
import app.tablepro.interop.DatabaseSession
import app.tablepro.interop.TableProException
import app.tablepro.model.session.SessionStore
import app.tablepro.model.session.reconnectIfLost
import app.tablepro.model.session.whenBack
import dagger.assisted.Assisted
import dagger.assisted.AssistedFactory
import dagger.assisted.AssistedInject
import dagger.hilt.android.lifecycle.HiltViewModel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.WhileSubscribed
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlin.time.Duration.Companion.milliseconds
import kotlin.time.Duration.Companion.seconds

/** The databases or the schemas a person can switch between, those the server keeps for itself last. */
public data class Places(
    public val names: List<String>,
    /** How many of [names], at the end, are the server's own. */
    public val systemCount: Int,
    /** Null when the connection names none, so nothing is listed until one is picked. */
    public val current: String?,
)

public data class ObjectSection(
    public val kind: ObjectKindTag,
    public val objects: List<ObjectEntry>,
    /** What each key of a key-value store holds, in the order of [objects]. */
    public val keyKinds: List<KeyKindTag>? = null,
)

public sealed interface ObjectList {
    public data object Loading : ObjectList

    /** There are databases or schemas, and none is picked. */
    public data object NoPlace : ObjectList

    public data class Failed(
        public val error: TableProException,
    ) : ObjectList

    public data class Loaded(
        /** What matches the search, by kind. */
        public val sections: List<ObjectSection>,
        /** Nothing is there, with or without the search. */
        public val isEmpty: Boolean,
        /** There are more keys than the core lists at once. A search finds the others. */
        public val isCut: Boolean = false,
        public val isSearching: Boolean = false,
        public val isRefreshing: Boolean = false,
        /** Why the last refresh failed. The list before it stays. */
        public val refreshError: TableProException? = null,
    ) : ObjectList
}

public data class ObjectsUiState(
    /** Null for an engine that has none, such as a file. */
    public val databases: Places? = null,
    public val schemas: Places? = null,
    /** The one the connection was saved with, where each database is a session of its own. */
    public val savedDatabase: String? = null,
    /** The engine's databases are the schemas of one session, as in MySQL. */
    internal val databasesAreSchemas: Boolean = false,
    /** A key-value store, where the server does the search. */
    public val hasKeys: Boolean = false,
    public val search: String = "",
    public val list: ObjectList = ObjectList.Loading,
) {
    /** Where a new query begins. Null for the database the connection was saved with. */
    public val queryDatabase: String? get() = databases?.current?.takeIf { it != savedDatabase }

    /** The database whose session has these objects. Null for the one the connection was saved with. */
    public val sessionDatabase: String? get() = queryDatabase.takeUnless { databasesAreSchemas }
}

/** Everything one database of a connection holds. The database and the schema picked last as long as the workspace. */
@HiltViewModel(assistedFactory = ObjectsViewModel.Factory::class)
public class ObjectsViewModel
    @AssistedInject
    constructor(
        @Assisted private val connectionId: String,
        private val savedState: SavedStateHandle,
        private val sessions: SessionStore<DatabaseSession>,
    ) : ViewModel() {
        private val known = MutableStateFlow(ObjectsUiState())
        private val search = savedState.getStateFlow(SEARCH, "")
        private val wanted = MutableStateFlow(Wanted(savedState[DATABASE], savedState[SCHEMA]))
        private var hold: AutoCloseable? = null

        public val uiState: StateFlow<ObjectsUiState> =
            combine(known, search) { known, search -> known.matching(search) }
                .stateIn(viewModelScope, SharingStarted.WhileSubscribed(5.seconds), ObjectsUiState())

        private val database: String? get() = wanted.value.database

        init {
            viewModelScope.launch { wanted.collectLatest(::load) }
            viewModelScope.launch {
                sessions.whenBack(connectionId) { if (known.value.list is ObjectList.Failed) refresh() }
            }
        }

        public fun search(text: String) {
            savedState[SEARCH] = text
            if (known.value.hasKeys) {
                known.update { it.copy(list = (it.list as? ObjectList.Loaded)?.copy(isSearching = true) ?: it.list) }
                wanted.update { it.copy(refresh = false, isTyped = true, revision = it.revision + 1) }
            }
        }

        public fun openDatabase(name: String) {
            val databases = known.value.databases ?: return
            if (name == databases.current) return
            val isSchema = known.value.databasesAreSchemas
            known.update {
                it.copy(
                    databases = databases.copy(current = name),
                    schemas = if (isSchema) it.schemas else null,
                    list = ObjectList.Loading,
                )
            }
            if (isSchema) want(database, schema = name) else want(known.value.queryDatabase, schema = null)
        }

        public fun openSchema(name: String) {
            val schemas = known.value.schemas ?: return
            if (name == schemas.current) return
            known.update { it.copy(schemas = schemas.copy(current = name), list = ObjectList.Loading) }
            want(database, name)
        }

        /** Reads the list from the server again. The one before it stays until then. */
        public fun refresh() {
            known.update {
                val list = it.list as? ObjectList.Loaded
                it.copy(list = list?.copy(isRefreshing = true, refreshError = null) ?: ObjectList.Loading)
            }
            wanted.update { it.copy(refresh = true, isTyped = false, revision = it.revision + 1) }
        }

        /** After a failure: a connection the core gave up needs to be dialled again first. */
        public fun retry() {
            sessions.reconnectIfLost(connectionId, database)
            refresh()
        }

        public fun dismissError(): Unit =
            known.update { it.copy(list = (it.list as? ObjectList.Loaded)?.copy(refreshError = null) ?: it.list) }

        override fun onCleared() {
            hold?.close()
        }

        private fun want(
            database: String?,
            schema: String?,
        ) {
            savedState[DATABASE] = database
            savedState[SCHEMA] = schema
            wanted.update { Wanted(database, schema, revision = it.revision + 1) }
        }

        private suspend fun load(wanted: Wanted) {
            if (wanted.isTyped) delay(TYPING_PAUSE)
            try {
                holdOnly(wanted.database)
                val saved = sessions.connect(connectionId)
                val session = wanted.database?.let { sessions.connect(connectionId, it) } ?: saved
                val state = if (wanted.isTyped) known.value else session.places(wanted, saved.database)
                known.value = state
                val schema = (state.schemas ?: state.databases.takeIf { state.databasesAreSchemas })?.current
                if (state.hasKeys) {
                    val found = session.keys(search.value).toList(isWhole = search.value.isBlank())
                    known.update { it.copy(list = found) }
                } else if (state.list != ObjectList.NoPlace) {
                    val scope = schema?.let(ObjectScopeArg::Schema) ?: ObjectScopeArg.DefaultSchema
                    val objects = session.objects(scope, wanted.refresh)
                    known.update { it.copy(list = objects.toList()) }
                }
            } catch (error: TableProException) {
                known.update { it.copy(list = it.list.failed(error)) }
            }
        }

        /** The new one first, so a session both databases share is never let go of. */
        private fun holdOnly(database: String?) {
            val next = database?.let { sessions.hold(connectionId, it) }
            hold?.close()
            hold = next
        }

        private suspend fun DatabaseSession.places(
            wanted: Wanted,
            savedDatabase: String?,
        ): ObjectsUiState {
            val all = schemas(wanted.refresh)
            val current = (all.find { it.name == wanted.schema } ?: all.start())?.name
            val schemas = Places(all, current).takeIf { all.isNotEmpty() }
            val list = known.value.list
            val next =
                ObjectsUiState(
                    savedDatabase = savedDatabase,
                    list = if (schemas != null && current == null) ObjectList.NoPlace else list,
                )
            if (hasKeys) return next.copy(databases = Places(databases(), database), hasKeys = true)
            return when (databaseLayout) {
                DatabaseLayoutTag.AS_SCHEMAS -> {
                    next.copy(databases = schemas, savedDatabase = null, databasesAreSchemas = true)
                }

                DatabaseLayoutTag.WITH_SCHEMAS -> {
                    next.copy(databases = Places(databases(), database), schemas = schemas)
                }

                DatabaseLayoutTag.SINGLE -> {
                    next.copy(savedDatabase = null, schemas = schemas?.takeIf { it.names.size > 1 })
                }
            }
        }

        @AssistedFactory
        public interface Factory {
            public fun create(connectionId: String): ObjectsViewModel
        }

        private data class Wanted(
            val database: String?,
            val schema: String?,
            val refresh: Boolean = false,
            /** Only the search changed. */
            val isTyped: Boolean = false,
            val revision: Int = 0,
        )

        private companion object {
            const val DATABASE = "database"
            const val SCHEMA = "schema"
            const val SEARCH = "search"
            val TYPING_PAUSE = 300.milliseconds
        }
    }

private fun Places(
    entries: List<SchemaEntry>,
    current: String?,
): Places {
    val (system, own) = entries.partition { it.isSystem }
    return Places((own + system).map(SchemaEntry::name), system.size, current)
}

/** Where to begin: the server's default, or the only one that is not the server's own. */
private fun List<SchemaEntry>.start() = find { it.isDefault } ?: filterNot { it.isSystem }.singleOrNull()

private fun List<ObjectEntry>.toList(): ObjectList =
    ObjectList
        .Loaded(groupBy { it.kind }.toSortedMap().map { (kind, objects) -> ObjectSection(kind, objects) }, isEmpty())

private fun KeyListingInfo.toList(isWhole: Boolean): ObjectList {
    val entries = keys.map { ObjectEntry(schema = null, it.name, ObjectKindTag.KEY, parentTable = null) }
    val section = ObjectSection(ObjectKindTag.KEY, entries, keys.map { it.kind })
    return ObjectList.Loaded(
        listOf(section).filter { entries.isNotEmpty() },
        isEmpty = isWhole && entries.isEmpty(),
        isCut = !complete,
    )
}

private fun ObjectList.failed(error: TableProException): ObjectList =
    if (this is ObjectList.Loaded) {
        copy(isRefreshing = false, isSearching = false, refreshError = error)
    } else {
        ObjectList
            .Failed(error)
    }

private fun ObjectsUiState.matching(search: String): ObjectsUiState {
    val text = search.trim()
    if (hasKeys || list !is ObjectList.Loaded || text.isEmpty()) return copy(search = search)
    val found =
        list.sections.mapNotNull { section ->
            val objects = section.objects.filter { it.name.contains(text, ignoreCase = true) }
            if (objects.isEmpty()) null else section.copy(objects = objects)
        }
    return copy(search = search, list = list.copy(sections = found))
}
