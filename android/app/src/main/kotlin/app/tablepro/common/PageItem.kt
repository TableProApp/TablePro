package app.tablepro.common

import androidx.compose.material3.ListItem
import androidx.compose.material3.ListItemDefaults
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics

/**
 * A row that opens a page. [isCurrent] marks the page beside the list. Material's own item with a selection is for one
 * choice of a few, so TalkBack would call each row a radio button that is not selected.
 */
@Composable
internal fun PageItem(
    isCurrent: Boolean,
    onClick: () -> Unit,
    onLongClick: () -> Unit,
    onLongClickLabel: String,
    leadingContent: @Composable () -> Unit,
    trailingContent: @Composable () -> Unit,
    modifier: Modifier = Modifier,
    verticalAlignment: Alignment.Vertical = ListItemDefaults.verticalAlignment(),
    supportingContent: (@Composable () -> Unit)? = null,
    content: @Composable () -> Unit,
) {
    val colors = ListItemDefaults.colors()
    val shapes = ListItemDefaults.shapes()
    ListItem(
        onClick = onClick,
        modifier = modifier.semantics { if (isCurrent) selected = true },
        leadingContent = leadingContent,
        trailingContent = trailingContent,
        supportingContent = supportingContent,
        verticalAlignment = verticalAlignment,
        onLongClick = onLongClick,
        onLongClickLabel = onLongClickLabel,
        shapes = if (isCurrent) shapes.copy(shape = shapes.selectedShape) else shapes,
        colors =
            if (isCurrent) {
                colors.copy(
                    containerColor = colors.selectedContainerColor,
                    contentColor = colors.selectedContentColor,
                    leadingContentColor = colors.selectedLeadingContentColor,
                    trailingContentColor = colors.selectedTrailingContentColor,
                    supportingContentColor = colors.selectedSupportingContentColor,
                )
            } else {
                colors
            },
        content = content,
    )
}
