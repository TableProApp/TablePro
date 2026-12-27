@file:OptIn(ExperimentalMaterial3AdaptiveApi::class)

package app.tablepro.navigation

import androidx.compose.material3.adaptive.ExperimentalMaterial3AdaptiveApi
import androidx.compose.material3.adaptive.currentWindowAdaptiveInfoV2
import androidx.compose.material3.adaptive.layout.calculatePaneScaffoldDirective
import androidx.compose.material3.adaptive.navigation3.ListDetailSceneStrategy
import androidx.compose.material3.adaptive.navigation3.rememberListDetailSceneStrategy
import androidx.compose.runtime.Composable
import androidx.navigation3.scene.SceneStrategy

// Material still marks this API as experimental, so the rest of the app reaches it only through this file.

/** How a window shows a list and what was chosen in it: beside each other from 840 dp, or one after the other. */
class ListDetail<T : Any> internal constructor(
    val scenes: SceneStrategy<T>,
    val showsBoth: Boolean,
) {
    fun list(detailPlaceholder: @Composable () -> Unit): Map<String, Any> =
        ListDetailSceneStrategy.listPane(detailPlaceholder = { detailPlaceholder() })

    fun detail(): Map<String, Any> = ListDetailSceneStrategy.detailPane()
}

@Composable
fun <T : Any> rememberListDetail(): ListDetail<T> {
    val directive = calculatePaneScaffoldDirective(currentWindowAdaptiveInfoV2())
    return ListDetail(
        scenes = rememberListDetailSceneStrategy(directive = directive),
        showsBoth = directive.maxHorizontalPartitions > 1,
    )
}
