package app.tablepro.common

import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp

/** Scrolls under the navigation bar and ends above it, and stays above the keyboard. [insets] are a scaffold's. */
@Composable
fun Modifier.scrollingContent(insets: PaddingValues): Modifier =
    fillMaxSize()
        .padding(top = insets.calculateTopPadding())
        .consumeWindowInsets(insets)
        .imePadding()
        .verticalScroll(rememberScrollState())
        .padding(bottom = insets.calculateBottomPadding())
