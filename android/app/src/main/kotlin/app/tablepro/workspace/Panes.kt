@file:OptIn(ExperimentalMaterial3AdaptiveApi::class)

package app.tablepro.workspace

import androidx.compose.material3.adaptive.ExperimentalMaterial3AdaptiveApi
import androidx.compose.material3.adaptive.currentWindowAdaptiveInfoV2
import androidx.compose.material3.adaptive.layout.AdaptStrategy
import androidx.compose.material3.adaptive.layout.ListDetailPaneScaffoldDefaults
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

// Which pages share a wide window. Material's scaffold decides how many fit: one below 840 dp, two from there, and
// three from 1600.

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
    val directive = calculatePaneScaffoldDirective(window)
    val isMedium = window.windowSizeClass.isWidthAtLeastBreakpoint(WindowSizeClass.WIDTH_DP_MEDIUM_LOWER_BOUND)
    return rememberListDetailSceneStrategy(
        // A tall phone would get two half pages, one over the other.
        directive = if (isMedium) directive else directive.copy(maxVerticalPartitions = 1),
        adaptStrategies =
            ListDetailPaneScaffoldDefaults.adaptStrategies(
                extraPaneAdaptStrategy = AdaptStrategy.Reflow(ListDetailPaneScaffoldRole.Detail),
            ),
    )
}

/** Whether two pages fit beside each other, and the rail beside them. */
@Composable
internal fun isWideWindow(): Boolean =
    currentWindowAdaptiveInfoV2()
        .windowSizeClass
        .isWidthAtLeastBreakpoint(WindowSizeClass.WIDTH_DP_EXPANDED_LOWER_BOUND)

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
