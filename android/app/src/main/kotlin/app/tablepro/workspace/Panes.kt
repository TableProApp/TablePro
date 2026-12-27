@file:OptIn(ExperimentalMaterial3AdaptiveApi::class)

package app.tablepro.workspace

import androidx.compose.material3.adaptive.ExperimentalMaterial3AdaptiveApi
import androidx.compose.material3.adaptive.currentWindowAdaptiveInfoV2
import androidx.compose.material3.adaptive.layout.ListDetailPaneScaffoldRole
import androidx.compose.material3.adaptive.layout.PaneAdaptedValue
import androidx.compose.material3.adaptive.layout.calculatePaneScaffoldDirective
import androidx.compose.material3.adaptive.navigation3.ListDetailSceneStrategy
import androidx.compose.material3.adaptive.navigation3.LocalListDetailSceneScope
import androidx.compose.material3.adaptive.navigation3.rememberListDetailSceneStrategy
import androidx.compose.runtime.Composable
import androidx.navigation3.runtime.NavKey
import androidx.navigation3.scene.SceneStrategy
import androidx.window.core.layout.WindowSizeClass
import kotlin.math.min

// Which pages share a wide window: one below 840 dp, two from there, and three from 1600. Material's scaffold lays them
// out. Left alone it takes three from 1200, where a table between a list and a row is a few columns wide.

internal object Panes {
    /** [nothingOpen] is beside the list until something is opened from it. */
    fun list(
        section: WorkspaceSection,
        nothingOpen: @Composable () -> Unit,
    ): Map<String, Any> = ListDetailSceneStrategy.listPane(section) { nothingOpen() }

    fun detail(section: WorkspaceSection): Map<String, Any> = ListDetailSceneStrategy.detailPane(section)

    fun extra(section: WorkspaceSection): Map<String, Any> = ListDetailSceneStrategy.extraPane(section)
}

@Composable
internal fun rememberPanes(): SceneStrategy<NavKey> {
    val window = currentWindowAdaptiveInfoV2()
    val material = calculatePaneScaffoldDirective(window)
    val isRoomy = window.windowSizeClass.isWidthAtLeastBreakpoint(WindowSizeClass.WIDTH_DP_EXTRA_LARGE_LOWER_BOUND)
    val panes = if (isRoomy) material.maxHorizontalPartitions else min(material.maxHorizontalPartitions, 2)
    return rememberListDetailSceneStrategy(directive = material.copy(maxHorizontalPartitions = panes))
}

/** Whether the page this is called from shares the window with others. */
@Composable
internal fun hasPaneBeside(): Boolean = LocalListDetailSceneScope.current != null

/** Whether the list is on the screen beside the page this is called from. */
@Composable
internal fun isListShown(): Boolean {
    val panes = LocalListDetailSceneScope.current ?: return false
    val shown = panes.scaffoldTransitionScope.scaffoldStateTransition.targetState
    return shown[ListDetailPaneScaffoldRole.List] != PaneAdaptedValue.Hidden
}
