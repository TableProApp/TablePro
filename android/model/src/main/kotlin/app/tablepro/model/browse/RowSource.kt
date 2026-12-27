package app.tablepro.model.browse

import app.tablepro.interop.ResultSet
import dagger.hilt.android.scopes.ActivityRetainedScoped
import java.util.UUID
import javax.inject.Inject

/**
 * Rows more than one page of the app shows: a grid, and the page of one of its rows. They are closed with [onClose]
 * once everyone who [retain]ed them has let go. Who makes one holds it.
 */
public class RowSource(
    internal val rows: ResultSet,
    /** Columns after these only address a row. */
    internal val columnCount: Int,
    private val onClose: () -> Unit,
) : AutoCloseable {
    private var holders = 1

    /** False when it was closed already. */
    @Synchronized
    internal fun retain(): Boolean {
        if (holders > 0) holders += 1
        return holders > 0
    }

    @Synchronized
    override fun close() {
        holders -= 1
        if (holders == 0) onClose()
    }

    @get:Synchronized
    internal val isClosed: Boolean get() = holders <= 0
}

/** One window's open rows by an id a destination can carry. They do not outlive the process, and the id says nothing then. */
@ActivityRetainedScoped
public class RowSources
    @Inject
    constructor() {
        private val sources = mutableMapOf<String, RowSource>()

        /** One that is here already keeps its id. */
        public fun add(source: RowSource): String {
            sources.values.removeAll { it.isClosed }
            sources.entries.find { it.value === source }?.let { return it.key }
            return UUID.randomUUID().toString().also { sources[it] = source }
        }

        /** The caller closes it. Null when it is gone. */
        internal fun retain(id: String): RowSource? = sources[id]?.takeIf { it.retain() }
    }
