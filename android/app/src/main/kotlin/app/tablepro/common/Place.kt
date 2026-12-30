package app.tablepro.common

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Row
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import app.tablepro.interop.Environment

/** Where a page of a workspace is. It goes under each title, so nobody takes production for another database. */
@Immutable
data class Place(
    val connection: String = "",
    val environment: Environment = Environment.None,
    val database: String? = null,
    val schema: String? = null,
) {
    val text: String get() = listOfNotNull(connection.ifEmpty { null }, database, schema).joinToString(SEPARATOR)
}

/** Between the facts of one line. */
internal const val SEPARATOR = " · "

/** One line of a bar: what the connection is for, then [text]. [end] is what it can do. */
@Composable
internal fun PlaceLine(
    environment: Environment,
    text: String,
    modifier: Modifier = Modifier,
    end: @Composable () -> Unit = {},
) = BoxWithConstraints(modifier) {
    // Where the word of the label would cut the text, or be cut itself, its symbol is enough.
    val isShort = isLargeText() || maxWidth < LABEL + widthOf(text)
    Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
        EnvironmentLabel(environment, isShort = isShort)
        if (text.isNotEmpty()) {
            Text(text, Modifier.weight(1f, fill = false), maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        end()
    }
}

@Composable
private fun widthOf(text: String): Dp {
    val measurer = rememberTextMeasurer()
    val style = LocalTextStyle.current
    return with(LocalDensity.current) {
        measurer
            .measure(text, style, maxLines = 1)
            .size.width
            .toDp()
    }
}

/** The longest label with its word, and the space after it. */
private val LABEL = 112.dp
