package app.tablepro.model.browse

import kotlinx.coroutines.channels.BufferOverflow
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.filter
import javax.inject.Inject
import javax.inject.Singleton

/** Says that this app changed a table's rows, so every window that shows them reads them again. */
@Singleton
public class TableChanges
    @Inject
    constructor() {
        private val changes =
            MutableSharedFlow<TableAddress>(extraBufferCapacity = 16, onBufferOverflow = BufferOverflow.DROP_OLDEST)

        public fun of(address: TableAddress): Flow<TableAddress> = changes.filter { it == address }

        public fun tell(address: TableAddress) {
            changes.tryEmit(address)
        }
    }
