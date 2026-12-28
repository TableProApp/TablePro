package app.tablepro.model.session

import app.tablepro.ffi.SessionHealthTag
import app.tablepro.interop.LiveSession
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.flow.filter
import kotlinx.coroutines.flow.map

/** Calls [retry] each time the connection works again, for a page whose last read failed while it did not. */
internal suspend fun <S : LiveSession> SessionStore<S>.whenBack(
    connectionId: String,
    database: String? = null,
    retry: () -> Unit,
): Unit =
    state(connectionId, database)
        .map { it is SessionState.Open && it.health == SessionHealthTag.Online }
        .distinctUntilChanged()
        .drop(1)
        .filter { it }
        .collect { retry() }

/** Dials again when the core gave up, which nothing else does. */
internal fun <S : LiveSession> SessionStore<S>.reconnectIfLost(
    connectionId: String,
    database: String?,
) {
    val state = state(connectionId, database).value
    if (state is SessionState.Open && state.health is SessionHealthTag.Failed) reconnect(connectionId, database)
}
