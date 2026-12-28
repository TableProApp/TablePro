package app.tablepro.interop

import app.tablepro.ffi.ConnectionDetailsRecord

/** What a connection is for. TablePro for Mac keeps it in the same field, so the two agree on a shared library. */
public enum class Environment(
    private val stored: String,
) {
    None("none"),
    Production("production"),
    Staging("staging"),
    Development("development"),
    Local("local"),
    ;

    internal fun writtenTo(details: ConnectionDetailsRecord): ConnectionDetailsRecord =
        details.copy(additionalFields = details.additionalFields + (FIELD to stored))

    internal companion object {
        private const val FIELD = "environment"

        /** A value of a newer app counts as [None], and stays until someone picks another. */
        fun storedIn(details: ConnectionDetailsRecord): Environment =
            entries.find { it.stored == details.additionalFields[FIELD] } ?: None
    }
}
