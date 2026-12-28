@file:OptIn(ExperimentalMaterial3AdaptiveApi::class)

package app.tablepro.navigation

import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.material3.LocalMinimumInteractiveComponentSize
import androidx.compose.material3.VerticalDragHandle
import androidx.compose.material3.adaptive.ExperimentalMaterial3AdaptiveApi
import androidx.compose.material3.adaptive.currentWindowAdaptiveInfoV2
import androidx.compose.material3.adaptive.layout.AdaptStrategy
import androidx.compose.material3.adaptive.layout.ListDetailPaneScaffoldDefaults
import androidx.compose.material3.adaptive.layout.ListDetailPaneScaffoldRole
import androidx.compose.material3.adaptive.layout.PaneAdaptedValue
import androidx.compose.material3.adaptive.layout.PaneExpansionState
import androidx.compose.material3.adaptive.layout.PaneScaffoldDirective
import androidx.compose.material3.adaptive.layout.ThreePaneScaffoldScope
import androidx.compose.material3.adaptive.layout.calculatePaneScaffoldDirective
import androidx.compose.material3.adaptive.navigation.BackNavigationBehavior
import androidx.compose.material3.adaptive.navigation3.ListDetailSceneStrategy
import androidx.compose.material3.adaptive.navigation3.LocalListDetailSceneScope
import androidx.compose.material3.adaptive.navigation3.rememberListDetailSceneStrategy
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.findRootCoordinates
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.positionInRoot
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.unit.IntRect
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.round
import androidx.navigation3.runtime.NavKey
import androidx.navigation3.scene.SceneStrategy
import androidx.window.core.layout.WindowSizeClass
import kotlin.math.min

// Which pages share a wide window: one below 840 dp, two from there, and three from 1600. Material's scaffold lays them
// out. Left alone it takes three from 1200, where a table between a list and a row is a few columns wide.
//
// Material still marks this API as experimental, so the rest of the app reaches it only through this file.

/** What a page is to the ones beside it. Only pages of one [group] share a window. */
internal class Panes(
    private val group: Any,
) {
    /** [nothingOpen] is beside the list until something is opened from it. */
    fun list(nothingOpen: @Composable () -> Unit): Map<String, Any> =
        ListDetailSceneStrategy.listPane(group) { nothingOpen() }

    fun detail(): Map<String, Any> = ListDetailSceneStrategy.detailPane(group)

    fun extra(): Map<String, Any> = ListDetailSceneStrategy.extraPane(group)
}

/**
 * [isAlone] is a list with nothing to choose. It has the window to itself, since the other half would be blank.
 * [stacks] puts an open third page under the second where the window is high enough for both: rows need its width.
 */
@Composable
internal fun rememberPanes(
    isAlone: Boolean = false,
    stacks: Boolean = false,
): SceneStrategy<NavKey> {
    val window = currentWindowAdaptiveInfoV2()
    val material = calculatePaneScaffoldDirective(window)
    val isMedium = window.windowSizeClass.isWidthAtLeastBreakpoint(WindowSizeClass.WIDTH_DP_MEDIUM_LOWER_BOUND)
    val isHigh = LocalWindowInfo.current.containerDpSize.height >= STACKED
    // Material puts a page under another only where one page fills the width.
    val isStacked = stacks && isMedium && isHigh
    val isRoomy = window.windowSizeClass.isWidthAtLeastBreakpoint(WindowSizeClass.WIDTH_DP_EXTRA_LARGE_LOWER_BOUND)
    return rememberListDetailSceneStrategy(
        // Material takes the list and what is beside it for one place. Results come off the editor they are under.
        backNavigationBehavior =
            if (isStacked) BackNavigationBehavior.PopLatest else BackNavigationBehavior.PopUntilScaffoldValueChange,
        directive =
            PaneScaffoldDirective(
                maxHorizontalPartitions =
                    when {
                        isAlone || isStacked -> 1
                        isRoomy -> material.maxHorizontalPartitions
                        else -> min(material.maxHorizontalPartitions, 2)
                    },
                horizontalPartitionSpacerSize = material.horizontalPartitionSpacerSize,
                // A tall phone would get two half pages, one over the other.
                maxVerticalPartitions =
                    when {
                        !isMedium -> 1
                        isStacked -> 2
                        else -> material.maxVerticalPartitions
                    },
                verticalPartitionSpacerSize = material.verticalPartitionSpacerSize,
                defaultPanePreferredWidth = material.defaultPanePreferredWidth,
                defaultPanePreferredHeight = material.defaultPanePreferredHeight,
                excludedBounds = material.excludedBounds,
                // It would put the cursor in the first field of a page, and the keyboard over the page.
                shouldAutoFocusCurrentDestination = false,
            ),
        adaptStrategies =
            ListDetailPaneScaffoldDefaults.adaptStrategies(
                extraPaneAdaptStrategy = AdaptStrategy.Reflow(ListDetailPaneScaffoldRole.Detail),
            ),
        paneExpansionDragHandle = { PaneHandle(it) },
    )
}

/** From here on an editor and rows are both of use over each other. */
private val STACKED = 720.dp

/** Between two pages, to give one of them more room. */
@Composable
private fun ThreePaneScaffoldScope.PaneHandle(panes: PaneExpansionState) {
    val interactions = remember { MutableInteractionSource() }
    VerticalDragHandle(
        Modifier.paneExpansionDraggable(panes, LocalMinimumInteractiveComponentSize.current, interactions),
        interactionSource = interactions,
    )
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

/**
 * A page beside another one keeps clear only of the edges of the window it is at.
 *
 * Compose's `recalculateWindowInsets` is for this, but it also reads the position in the pass that looks ahead. Beside a
 * rail that is another position, so the two passes undo each other in every frame and the window never comes to rest.
 */
@Composable
internal fun Modifier.clearOnlyOfItsOwnEdges(): Modifier {
    var others by remember { mutableStateOf(IntRect.Zero) }
    return onGloballyPositioned { page ->
        val window = page.findRootCoordinates().size
        val start = page.positionInRoot().round()
        others =
            IntRect(
                start.x,
                start.y,
                window.width - start.x - page.size.width,
                window.height - start.y - page.size.height,
            )
    }.consumeWindowInsets(WindowInsets(others.left, others.top, others.right, others.bottom))
}
