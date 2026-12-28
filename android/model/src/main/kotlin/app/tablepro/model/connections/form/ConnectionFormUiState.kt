package app.tablepro.model.connections.form

import app.tablepro.ffi.ConnectionWarningTag
import app.tablepro.ffi.DriverInfo
import app.tablepro.ffi.SafeModeTag
import app.tablepro.interop.TableProException

public sealed interface ConnectionFormUiState {
    public data object Loading : ConnectionFormUiState

    /** The connection was deleted, or this app has no driver for it. */
    public data object Gone : ConnectionFormUiState

    public data class Failed(
        public val error: TableProException,
    ) : ConnectionFormUiState

    public data class Editing(
        public val draft: ConnectionDraft,
        public val engine: DriverInfo,
        public val isNew: Boolean,
        /** The Safe Mode levels the core really holds a connection to. */
        public val safeModes: List<SafeModeTag> = SafeModeTag.entries,
        /** Whether leaving now would lose something. */
        public val isChanged: Boolean = false,
        /** Empty until a save or a test was tried, so nobody is told off for a field they have not reached. */
        public val problems: Map<FormField, FieldProblem> = emptyMap(),
        /** A file, a certificate or a key that could not be taken: a `TableProException` or a `FileException`. */
        public val refused: Map<FormField, Exception> = emptyMap(),
        /** The field whose file is being copied into the app. */
        public val copying: FormField? = null,
        public val test: TestStatus = TestStatus.Idle,
        public val isSaving: Boolean = false,
        public val saveFailure: Exception? = null,
        /** Android ended the app meanwhile. What was typed came back, and the passwords did not. */
        public val lostSecrets: Boolean = false,
    ) : ConnectionFormUiState

    public data class Saved(
        public val connectionId: String,
        public val name: String,
        public val isNew: Boolean,
        /** It is open with the settings from before. */
        public val isOpen: Boolean,
    ) : ConnectionFormUiState
}

public sealed interface TestStatus {
    public data object Idle : TestStatus

    public data object Running : TestStatus

    public data class Passed(
        public val warnings: List<ConnectionWarningTag>,
    ) : TestStatus

    public data class Failed(
        public val error: TableProException,
    ) : TestStatus
}
