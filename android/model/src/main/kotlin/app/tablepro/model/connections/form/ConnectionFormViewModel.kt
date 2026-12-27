package app.tablepro.model.connections.form

import androidx.lifecycle.SavedStateHandle
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import app.tablepro.ffi.ConnectionRecord
import app.tablepro.ffi.EndpointInfo
import app.tablepro.ffi.SafeModeTag
import app.tablepro.ffi.TlsModeTag
import app.tablepro.ffi.safeModeEnforced
import app.tablepro.interop.DatabaseSession
import app.tablepro.interop.SshKey
import app.tablepro.interop.TableProCore
import app.tablepro.interop.TableProException
import app.tablepro.model.connections.freeName
import app.tablepro.model.files.AppFiles
import app.tablepro.model.files.DatabaseCopies
import app.tablepro.model.files.FileException
import app.tablepro.model.files.FileKind
import app.tablepro.model.files.FileProblem
import app.tablepro.model.files.PickedDatabase
import app.tablepro.model.files.removeUnused
import app.tablepro.model.prompts.PromptQueue
import app.tablepro.model.session.SessionState
import app.tablepro.model.session.SessionStore
import dagger.assisted.Assisted
import dagger.assisted.AssistedFactory
import dagger.assisted.AssistedInject
import dagger.hilt.android.lifecycle.HiltViewModel
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File
import java.io.IOException
import java.util.UUID

public sealed interface FormTarget {
    public data class New(
        public val engineId: String,
    ) : FormTarget

    public data class Edit(
        public val connectionId: String,
    ) : FormTarget
}

/** One form that makes or changes a connection. What an engine needs comes from what the core says about it. */
@HiltViewModel(assistedFactory = ConnectionFormViewModel.Factory::class)
public class ConnectionFormViewModel
    @AssistedInject
    constructor(
        @Assisted private val target: FormTarget,
        private val savedState: SavedStateHandle,
        private val core: Deferred<TableProCore>,
        private val files: AppFiles,
        private val copies: DatabaseCopies,
        private val sessions: SessionStore<DatabaseSession>,
        private val prompts: PromptQueue,
        private val process: CoroutineScope,
    ) : ViewModel() {
        private val state = MutableStateFlow<ConnectionFormUiState>(ConnectionFormUiState.Loading)

        public val uiState: StateFlow<ConnectionFormUiState> = state.asStateFlow()

        /** What the password fields hold, for a screen that is drawn again. */
        public val secrets: FormSecrets = FormSecrets()

        /** Whose questions a test asks. */
        public val promptOwner: String = "form ${UUID.randomUUID()}"

        private var original: ConnectionDraft? = null
        private var saved: ConnectionRecord? = null
        private var tried = false
        private var copying: Job? = null
        private var testing: Job? = null

        init {
            load()
        }

        public fun load() {
            state.value = ConnectionFormUiState.Loading
            viewModelScope.launch {
                try {
                    state.value = open()
                } catch (error: TableProException) {
                    state.value = ConnectionFormUiState.Failed(error)
                }
            }
        }

        private suspend fun open(): ConnectionFormUiState {
            val core = core.await()
            val connection =
                (target as? FormTarget.Edit)?.let { edited ->
                    core.library.connections
                        .first()
                        .find { it.record.id == edited.connectionId }
                        ?: return ConnectionFormUiState.Gone
                }
            val engineId = connection?.record?.driverId ?: (target as FormTarget.New).engineId
            val engine = core.engines.find { it.id == engineId } ?: return ConnectionFormUiState.Gone
            val start =
                connection?.let { ConnectionDraft.from(it.record, engine, it.environment) }
                    ?: ConnectionDraft.new(engine)
            saved = connection?.record
            original = start
            val restored = savedState.get<ConnectionDraft>(DRAFT)?.withFilesThatAreLeft()
            val draft = restored ?: start
            return ConnectionFormUiState.Editing(
                draft = draft,
                engine = engine,
                isNew = connection == null,
                safeModes = SafeModeTag.entries.filter { safeModeEnforced(it) == it },
                isChanged = draft != start,
                lostSecrets = restored != null && secrets.isEmpty && savedState.get<Boolean>(HAD_SECRETS) == true,
            )
        }

        /** The passphrase of a key that was not saved yet went with the other secrets, so the key has to be chosen again. */
        private suspend fun ConnectionDraft.withFilesThatAreLeft(): ConnectionDraft =
            withContext(Dispatchers.IO) {
                val picked = file as? DraftDatabase.Picked
                copy(
                    file = file.takeIf { picked == null || File(picked.path).isFile },
                    caFile = caFile?.takeIf { !it.isNew || File(it.path).isFile },
                    sshKey = sshKey?.takeIf { !it.isNew || !secrets.isEmpty },
                )
            }

        public fun change(edit: (ConnectionDraft) -> ConnectionDraft): Unit =
            editing { form ->
                val edited = edit(form.draft)
                val draft =
                    if (edited.port != form.draft.port && !edited.isTlsModeChosen) {
                        edited.copy(tlsMode = form.engine.suggestedTlsMode(edited.port.toPort()))
                    } else {
                        edited
                    }
                if (draft == form.draft) form else form.with(draft)
            }

        public fun chooseTlsMode(mode: TlsModeTag): Unit = change { it.copy(tlsMode = mode, isTlsModeChosen = true) }

        public fun setSecret(
            field: SecretField,
            text: String,
        ) {
            when (field) {
                SecretField.Database -> secrets.database = text
                SecretField.Ssh -> secrets.ssh = text
                SecretField.SshPassphrase -> secrets.sshPassphrase = text
            }
            editing { it.with(it.draft) }
        }

        private fun ConnectionFormUiState.Editing.with(draft: ConnectionDraft): ConnectionFormUiState.Editing {
            savedState[DRAFT] = draft
            savedState[HAD_SECRETS] = !secrets.isEmpty
            testing?.cancel()
            return copy(
                draft = draft,
                isChanged = draft != original || !secrets.isEmpty,
                problems = if (tried) draft.problems(engine) else emptyMap(),
                test = TestStatus.Idle,
                saveFailure = null,
            )
        }

        public fun pickDatabase(uri: String): Unit =
            copy(FormField.File) {
                val picked = copies.pick(uri, original!!.engineId)
                val origin = picked.file.origin
                val database =
                    DraftDatabase.Picked(
                        path = picked.file.file.path,
                        name = origin.name,
                        sizeBytes = picked.file.file.length(),
                        uri = origin.uri,
                        originalSizeBytes = origin.sizeBytes,
                        originalModifiedMs = origin.modifiedMs,
                        isWritable = origin.isWritable,
                        hasLog = (picked as? PickedDatabase.Readable)?.hasLog == true,
                        needsKey = picked is PickedDatabase.Locked,
                    )
                replacing { draft -> draft.copy(file = database).also { release(draft.file) } }
            }

        public fun makeNewDatabase(): Unit =
            change { draft -> draft.copy(file = DraftDatabase.Empty).also { release(draft.file) } }

        public fun pickCaFile(uri: String): Unit =
            copy(FormField.CaFile) { files.readText(uri).let { takeCaFile(it.name, it.text) } }

        public fun pasteCaFile(text: String): Unit = copy(FormField.CaFile) { takeCaFile(PASTED_CERTIFICATE, text) }

        private suspend fun takeCaFile(
            name: String,
            text: String,
        ): (ConnectionDraft) -> ConnectionDraft {
            if (CERTIFICATE !in text) throw FileException(FileProblem.NotACertificate)
            val file = files.stageText(name, text)
            return { draft ->
                draft.copy(caFile = DraftFile(file.path, file.name, isNew = true)).also { release(draft.caFile) }
            }
        }

        public fun removeCaFile(): Unit = change { draft -> draft.copy(caFile = null).also { release(draft.caFile) } }

        public fun pickSshKey(uri: String): Unit =
            copy(FormField.SshKey) { files.readText(uri).let { takeSshKey(it.name, it.text) } }

        public fun pasteSshKey(text: String): Unit = copy(FormField.SshKey) { takeSshKey(PASTED_KEY, text) }

        private suspend fun takeSshKey(
            name: String,
            text: String,
        ): (ConnectionDraft) -> ConnectionDraft {
            val key = SshKey.read(text)
            val file = files.stageText(name, key.text)
            return { draft ->
                secrets.keyFilePassphrase = key.passphrase
                val chosen =
                    DraftFile(
                        path = file.path,
                        name = file.name,
                        isNew = true,
                        detail = key.fingerprint,
                        hasOwnPassphrase = key.passphrase == null,
                    )
                draft.copy(sshKey = chosen).also { release(draft.sshKey) }
            }
        }

        // Names the type a block cannot say for itself.
        private fun replacing(edit: (ConnectionDraft) -> ConnectionDraft) = edit

        /** Copies something into the app off the screen, then puts it in the draft as it is by then. */
        private fun copy(
            field: FormField,
            work: suspend () -> (ConnectionDraft) -> ConnectionDraft,
        ) {
            copying?.cancel()
            editing { it.copy(copying = field, refused = it.refused - field) }
            copying =
                viewModelScope.launch {
                    val result = attempt { work() }
                    editing { form ->
                        when (result) {
                            is Attempt.Done -> {
                                form.with(result.value(form.draft)).copy(copying = null)
                            }

                            is Attempt.Refused -> {
                                form
                                    .copy(copying = null, refused = form.refused + (field to result.error))
                            }
                        }
                    }
                }
        }

        public fun test() {
            if (!isComplete()) return
            val form = state.value as? ConnectionFormUiState.Editing ?: return
            testing?.cancel()
            editing { it.copy(test = TestStatus.Running) }
            testing =
                viewModelScope.launch {
                    val status =
                        try {
                            TestStatus.Passed(
                                core.await().sessions.test(
                                    record(form),
                                    secrets.typed(form.draft.sshLogin),
                                    prompts.on(promptOwner),
                                ),
                            )
                        } catch (error: TableProException) {
                            // Dismissing its question is how people stop a test.
                            if (error.code == TableProException.CANCELLED) TestStatus.Idle else TestStatus.Failed(error)
                        }
                    editing { it.copy(test = status) }
                }
        }

        public fun cancelTest() {
            testing?.cancel()
            editing { it.copy(test = TestStatus.Idle) }
        }

        /** Drops the key the SSH server used to have and tests again, which asks about the new one. */
        public fun forgetHostKey() {
            val form = state.value as? ConnectionFormUiState.Editing ?: return
            val failure = (form.test as? TestStatus.Failed)?.error?.info?.hostKey ?: return
            viewModelScope.launch {
                try {
                    core.await().sessions.forgetHostKey(record(form), failure)
                } catch (error: TableProException) {
                    editing { it.copy(test = TestStatus.Failed(error)) }
                    return@launch
                }
                test()
            }
        }

        private fun record(form: ConnectionFormUiState.Editing): ConnectionRecord =
            form.draft.toRecord(
                id = saved?.id.orEmpty(),
                name = form.draft.name,
                saved = saved,
                filePath =
                    when (val file = form.draft.file) {
                        is DraftDatabase.Picked -> file.path
                        is DraftDatabase.Saved -> file.path
                        else -> null
                    },
            )

        public fun save() {
            if (!isComplete()) return
            val form = state.value as? ConnectionFormUiState.Editing ?: return
            if (form.isSaving || form.copying != null) return
            testing?.cancel()
            editing { it.copy(isSaving = true, saveFailure = null, test = TestStatus.Idle) }
            viewModelScope.launch {
                // Left half way, the files would be in one place and the connection in the other.
                when (val result = withContext(NonCancellable) { attempt { save(form.draft) } }) {
                    is Attempt.Done -> state.value = result.value
                    is Attempt.Refused -> editing { it.refusing(result.error) }
                }
            }
        }

        public fun saveFailureShown(): Unit = editing { it.copy(saveFailure = null) }

        private fun ConnectionFormUiState.Editing.refusing(error: Exception): ConnectionFormUiState.Editing {
            val isKey = error is TableProException && error.code in KEY_REFUSALS
            return copy(
                isSaving = false,
                saveFailure = error.takeUnless { isKey },
                refused = if (isKey) refused + (FormField.FileKey to error) else refused,
            )
        }

        private suspend fun save(draft: ConnectionDraft): ConnectionFormUiState.Saved {
            val library = core.await().library
            val name =
                draft.name.trim().ifEmpty {
                    freeName(draft.suggestedName, library.connections.first().map { it.record.name })
                }
            val kept = mutableListOf<String>()

            suspend fun keep(
                file: DraftFile,
                kind: FileKind,
            ): DraftFile =
                if (file.isNew) file.copy(path = files.keep(file.path, kind).also(kept::add), isNew = false) else file

            val record =
                try {
                    val file = draft.file
                    val filePath =
                        when (file) {
                            is DraftDatabase.Picked -> {
                                if (file.needsKey) {
                                    copies
                                        .checkKey(file.path, draft.engineId, secrets.database.ifEmpty { null })
                                }
                                files.keep(file.path, FileKind.Database, file.origin()).also(kept::add)
                            }

                            is DraftDatabase.Saved -> {
                                file.path
                            }

                            DraftDatabase.Empty -> {
                                files
                                    .keep(copies.create("$name.${newSuffix()}", draft.engineId).path, FileKind.Database)
                                    .also(kept::add)
                            }

                            null -> {
                                null
                            }
                        }
                    val settled =
                        draft.copy(
                            caFile = draft.caFile?.let { keep(it, FileKind.Certificate) },
                            sshKey = draft.sshKey?.let { keep(it, FileKind.SshKey) },
                        )
                    val id = saved?.id ?: UUID.randomUUID().toString()
                    library.save(
                        settled.toRecord(id, name, saved, filePath),
                        secrets.typed(draft.sshLogin),
                        draft.environment,
                    )
                } catch (error: Exception) {
                    kept.forEach { files.putBack(it) }
                    throw error
                }
            saved?.let { files.removeUnused(it, library) }
            return ConnectionFormUiState.Saved(
                connectionId = record.id,
                name = record.name,
                isNew = saved == null,
                isOpen = sessions.state(record.id).value is SessionState.Open,
            )
        }

        private fun newSuffix(): String {
            val form = state.value as ConnectionFormUiState.Editing
            return (form.engine.endpoint as EndpointInfo.File).suffixes.first().removePrefix(".")
        }

        private fun isComplete(): Boolean {
            tried = true
            editing { it.copy(problems = it.draft.problems(it.engine)) }
            return (state.value as? ConnectionFormUiState.Editing)?.problems?.isEmpty() == true
        }

        private inline fun editing(change: (ConnectionFormUiState.Editing) -> ConnectionFormUiState.Editing) {
            val form = state.value as? ConnectionFormUiState.Editing ?: return
            state.value = change(form)
        }

        private fun release(file: DraftDatabase?) {
            if (file is DraftDatabase.Picked) remove(file.path)
        }

        private fun release(file: DraftFile?) {
            if (file?.isNew == true) remove(file.path)
        }

        private fun remove(path: String) {
            process.launch { files.remove(path) }
        }

        override fun onCleared() {
            val form = state.value as? ConnectionFormUiState.Editing ?: return
            if (form.isSaving) return
            release(form.draft.file)
            release(form.draft.caFile)
            release(form.draft.sshKey)
        }

        @AssistedFactory
        public interface Factory {
            public fun create(target: FormTarget): ConnectionFormViewModel
        }

        private companion object {
            const val DRAFT = "draft"
            const val HAD_SECRETS = "had_secrets"
            const val CERTIFICATE = "-----BEGIN CERTIFICATE-----"
            const val PASTED_KEY = "id_pasted"
            const val PASTED_CERTIFICATE = "ca.pem"
            val KEY_REFUSALS = setOf("driver.file_key_refused", "driver.file_key_required")
        }
    }

private sealed interface Attempt<out T> {
    class Done<T>(
        val value: T,
    ) : Attempt<T>

    class Refused(
        val error: Exception,
    ) : Attempt<Nothing>
}

private suspend fun <T> attempt(work: suspend () -> T): Attempt<T> =
    try {
        Attempt.Done(work())
    } catch (error: TableProException) {
        Attempt.Refused(error)
    } catch (error: IOException) {
        Attempt.Refused(error)
    }
