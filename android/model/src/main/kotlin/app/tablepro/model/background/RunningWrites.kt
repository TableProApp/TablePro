package app.tablepro.model.background

import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import javax.inject.Inject
import javax.inject.Singleton

/** A write that does harm when it is cut short, so the process has to live until it ends. */
public class RunningWrite(
    public val kind: Kind,
    public val connectionId: String,
    /** Null for one that must not be stopped half way. */
    public val stop: (() -> Unit)? = null,
) {
    public enum class Kind {
        Rows,

        /** A database file, to a document of another app. */
        File,
    }
}

/** The writes under way. Queries have a store of their own. */
@Singleton
public class RunningWrites
    @Inject
    constructor() {
        private val writes = MutableStateFlow(emptyList<RunningWrite>())
        public val running: StateFlow<List<RunningWrite>> = writes.asStateFlow()

        internal suspend fun <T> during(
            write: RunningWrite,
            work: suspend () -> T,
        ): T {
            writes.update { it + write }
            try {
                return work()
            } finally {
                writes.update { it - write }
            }
        }
    }
