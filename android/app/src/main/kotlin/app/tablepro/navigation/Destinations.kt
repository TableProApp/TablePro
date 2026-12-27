package app.tablepro.navigation

import androidx.navigation3.runtime.NavKey
import kotlinx.serialization.Serializable

@Serializable
data object Connections : NavKey

@Serializable
data class Workspace(
    val connectionId: String,
) : NavKey
