package app.tablepro.navigation

import androidx.navigation3.runtime.NavKey
import kotlinx.serialization.Serializable

@Serializable
data object Connections : NavKey

/** One connection beside the list. */
@Serializable
data class ConnectionDetails(
    val connectionId: String,
) : NavKey

/** The engines to choose from. */
@Serializable
data object NewConnection : NavKey

/** The form for a new connection, or for the saved one [connectionId]. */
@Serializable
data class ConnectionForm(
    val engineId: String? = null,
    val connectionId: String? = null,
) : NavKey

@Serializable
data class Workspace(
    val connectionId: String,
) : NavKey

// Two taps can land in one frame, before the screen they were meant for is gone. The back stack knows at once, so it
// decides: a second tap neither opens a screen twice nor takes the one below away.

internal fun MutableList<NavKey>.open(screen: NavKey) {
    if (screen !in this) add(screen)
}

internal fun MutableList<NavKey>.leave(screen: NavKey) {
    remove(screen)
}
