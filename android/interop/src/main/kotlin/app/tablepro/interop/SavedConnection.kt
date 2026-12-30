package app.tablepro.interop

import app.tablepro.ffi.ConnectionRecord

/** A saved connection with what the core keeps beside its record. */
public data class SavedConnection(
    public val record: ConnectionRecord,
    public val environment: Environment,
)
