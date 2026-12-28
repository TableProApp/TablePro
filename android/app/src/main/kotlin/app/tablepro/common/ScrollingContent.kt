package app.tablepro.common

import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Stable
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

/** Scrolls under the navigation bar and ends above it, and stays above the keyboard. [insets] are a scaffold's. */
@Composable
fun Modifier.scrollingContent(insets: PaddingValues): Modifier =
    fillMaxSize()
        .padding(top = insets.calculateTopPadding())
        .imePadding()
        .verticalScroll(rememberScrollState())
        .padding(insets.withoutTop().aboveKeyboard())

/**
 * These insets for content inside an [imePadding]. The keyboard covers the bar at the bottom of the window, so nothing
 * has to keep clear of that while it is open.
 */
@Composable
internal fun PaddingValues.aboveKeyboard(): PaddingValues {
    val keyboard = WindowInsets.ime
    val density = LocalDensity.current
    return remember(this, keyboard, density) { AboveKeyboard(this, keyboard, density) }
}

/** Asks for the keyboard only when something is measured, since it changes with every frame while it opens. */
@Stable
private class AboveKeyboard(
    private val insets: PaddingValues,
    private val keyboard: WindowInsets,
    private val density: Density,
) : PaddingValues by insets {
    override fun calculateBottomPadding(): Dp {
        val covered = with(density) { keyboard.getBottom(this).toDp() }
        return (insets.calculateBottomPadding() - covered).coerceAtLeast(0.dp)
    }
}
