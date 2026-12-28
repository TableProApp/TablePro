package app.tablepro.common

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import app.tablepro.R
import app.tablepro.interop.TableProException

/**
 * Something to know that stays on the page until it is dealt with. [isShort] puts the actions beside the text, and
 * [insets] are what one at the edge of the window keeps clear of.
 */
@Composable
internal fun Notice(
    body: String,
    color: Color,
    modifier: Modifier = Modifier,
    title: String? = null,
    isShort: Boolean = false,
    insets: WindowInsets = WindowInsets(),
    actions: (@Composable () -> Unit)? = null,
) = Surface(
    modifier.fillMaxWidth().semantics { liveRegion = LiveRegionMode.Polite },
    color = color,
) {
    if (isShort && !isLargeText()) {
        Row(
            Modifier.windowInsetsPadding(insets).padding(start = 16.dp, end = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(body, Modifier.weight(1f).padding(vertical = 12.dp), style = MaterialTheme.typography.bodyMedium)
            actions?.invoke()
        }
        return@Surface
    }
    val bottom = if (actions == null) 12.dp else 0.dp
    Column(Modifier.windowInsetsPadding(insets).padding(start = 16.dp, top = 12.dp, end = 8.dp, bottom = bottom)) {
        Column(Modifier.padding(end = 8.dp)) {
            if (title != null) Text(title, style = MaterialTheme.typography.titleSmall)
            Text(body, style = MaterialTheme.typography.bodyMedium)
        }
        if (actions != null) {
            FlowRow(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) { actions() }
        }
    }
}

@Composable
internal fun NoticeAction(
    label: String,
    enabled: Boolean = true,
    onClick: () -> Unit,
) = TextButton(
    onClick = onClick,
    enabled = enabled,
    colors = ButtonDefaults.textButtonColors(contentColor = LocalContentColor.current),
) { Text(label) }

/** A failure above content that stays. It is there until the person closes it or tries again. */
@Composable
internal fun ErrorNotice(
    title: String,
    error: TableProException,
    modifier: Modifier = Modifier,
    body: String = errorDetails(error),
    actionLabel: String? = null,
    onAction: () -> Unit = {},
    onClose: (() -> Unit)? = null,
) = Notice(body, MaterialTheme.colorScheme.errorContainer, modifier, title) {
    if (onClose != null) NoticeAction(stringResource(R.string.close), onClick = onClose)
    if (actionLabel != null) NoticeAction(actionLabel, onClick = onAction)
}
