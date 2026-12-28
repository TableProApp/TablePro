package app.tablepro.common

import android.content.res.Configuration
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.plus
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.TopAppBarColors
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.material3.TopAppBarScrollBehavior
import androidx.compose.material3.adaptive.currentWindowAdaptiveInfoV2
import androidx.compose.material3.adaptive.navigationsuite.NavigationSuiteScaffoldDefaults
import androidx.compose.material3.adaptive.navigationsuite.NavigationSuiteType
import androidx.compose.material3.rememberTopAppBarState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalWindowInfo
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
 * Where the sections of a connection are: a bar at the bottom, or a rail at the side from 600 dp up. Left alone Material
 * puts a bar under a phone on its side, where the height is what is short.
 */
@Composable
internal fun navigationType(): NavigationSuiteType =
    if (isWideWindow()) {
        NavigationSuiteType.WideNavigationRailCollapsed
    } else {
        NavigationSuiteScaffoldDefaults.navigationSuiteType(currentWindowAdaptiveInfoV2())
    }

internal val NavigationSuiteType.isRail: Boolean get() = this == NavigationSuiteType.WideNavigationRailCollapsed

/** Whether there is room above and below the text beside what is only convenient, such as a row of keys. */
@Composable
internal fun isTallWindow(): Boolean =
    currentWindowAdaptiveInfoV2()
        .windowSizeClass
        .isHeightAtLeastBreakpoint(WindowSizeClass.HEIGHT_DP_MEDIUM_LOWER_BOUND)

/** What the floating button covers at the bottom of a page. A rail has the button in it. */
@Composable
internal fun floatingButtonRoom(): Dp = if (navigationType().isRail) 0.dp else 88.dp

/** Lets a list scroll its last item out from under the floating button. */
@Composable
internal fun PaddingValues.withRoomForButton(): PaddingValues = this + PaddingValues(bottom = floatingButtonRoom())

/** Whether the window is a phone's on its side: too low for a bar at the bottom, and wide enough for all of it above. */
@Composable
internal fun isWindowOnItsSide(): Boolean =
    !isTallWindow() &&
        currentWindowAdaptiveInfoV2()
            .windowSizeClass
            .isWidthAtLeastBreakpoint(WindowSizeClass.WIDTH_DP_MEDIUM_LOWER_BOUND)

/** Colors a bar once something is under it. Where every line counts, the bar leaves with what is scrolled instead. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun barScrolling(): TopAppBarScrollBehavior =
    if (isTallWindow()) TopAppBarDefaults.pinnedScrollBehavior() else TopAppBarDefaults.enterAlwaysScrollBehavior()

/** Keeps the bar of a form, which has Save in it. Only a keyboard that leaves no room for a field sends it away. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun formBarScrolling(): TopAppBarScrollBehavior {
    val state = rememberTopAppBarState()
    val isCramped = isCrampedByKeyboard()
    LaunchedEffect(isCramped) { state.heightOffset = if (isCramped) state.heightOffsetLimit else 0f }
    return if (isCramped) {
        TopAppBarDefaults.enterAlwaysScrollBehavior(state)
    } else {
        TopAppBarDefaults.pinnedScrollBehavior(state)
    }
}

/** A bar that leaves needs no color of its own, which would stay behind the clock as a patch over one of two pages. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun barColors(): TopAppBarColors {
    val colors = TopAppBarDefaults.topAppBarColors()
    return if (isTallWindow()) colors else colors.copy(scrolledContainerColor = colors.containerColor)
}

/** Whether the keyboard leaves less than [room], a few lines, which are for what is typed and the keys for it. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun isCrampedByKeyboard(room: Dp = CRAMPED * LocalDensity.current.fontScale.coerceAtLeast(1f)): Boolean {
    val density = LocalDensity.current
    val height = LocalWindowInfo.current.containerSize.height
    val keyboard = WindowInsets.ime
    val isCramped by remember(density, height, keyboard, room) {
        derivedStateOf {
            // Not in every step of the keyboard's way up.
            val covered = keyboard.getBottom(density)
            covered > 0 && height - covered < with(density) { room.toPx() }
        }
    }
    return isCramped
}

private val CRAMPED = 240.dp

/** Whether the text is so large that a line holds a few words, and a bar no more than its title and one button. */
@Composable
internal fun isLargeText(): Boolean = LocalDensity.current.fontScale > LARGE_TEXT

private const val LARGE_TEXT = 1.3f

/** Whether there are keys to type on without a keyboard on the screen. */
@Composable
internal fun hasHardwareKeyboard(): Boolean =
    LocalConfiguration.current.hardKeyboardHidden == Configuration.HARDKEYBOARDHIDDEN_NO
