package app.tablepro.common

import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.plus
import androidx.compose.material3.adaptive.currentWindowAdaptiveInfoV2
import androidx.compose.runtime.Composable
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.window.core.layout.WindowSizeClass

/** Whether two pages fit beside each other. */
@Composable
internal fun isWideWindow(): Boolean =
    currentWindowAdaptiveInfoV2()
        .windowSizeClass
        .isWidthAtLeastBreakpoint(WindowSizeClass.WIDTH_DP_EXPANDED_LOWER_BOUND)

/**
 * Whether a rail beside the page has the sections. Material puts them in a bar when the window is low, such as a phone
 * on its side.
 */
@Composable
internal fun hasRail(): Boolean =
    currentWindowAdaptiveInfoV2().windowSizeClass.isAtLeastBreakpoint(
        WindowSizeClass.WIDTH_DP_EXPANDED_LOWER_BOUND,
        WindowSizeClass.HEIGHT_DP_MEDIUM_LOWER_BOUND,
    )

/** Whether there is room above and below the text beside what is only convenient, such as a row of keys. */
@Composable
internal fun isTallWindow(): Boolean =
    currentWindowAdaptiveInfoV2()
        .windowSizeClass
        .isHeightAtLeastBreakpoint(WindowSizeClass.HEIGHT_DP_MEDIUM_LOWER_BOUND)

/** What the floating button covers at the bottom of a page. A rail has the button in it. */
@Composable
internal fun floatingButtonRoom(): Dp = if (hasRail()) 0.dp else 88.dp

/** Lets a list scroll its last item out from under the floating button. */
@Composable
internal fun PaddingValues.withRoomForButton(): PaddingValues = this + PaddingValues(bottom = floatingButtonRoom())
