package app.tablepro.common

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import app.tablepro.R
import app.tablepro.interop.TableProException

/** A failure above content that stays. It is there until the person closes it or tries again. */
@Composable
fun ErrorNotice(
    title: String,
    error: TableProException,
    modifier: Modifier = Modifier,
    body: String = errorDetails(error),
    actionLabel: String? = null,
    onAction: () -> Unit = {},
    onClose: (() -> Unit)? = null,
) {
    Surface(
        modifier = modifier.fillMaxWidth().semantics { liveRegion = LiveRegionMode.Polite },
        color = MaterialTheme.colorScheme.errorContainer,
    ) {
        Column(Modifier.padding(start = 16.dp, top = 12.dp, end = 8.dp)) {
            Text(title, style = MaterialTheme.typography.bodyLarge, fontWeight = FontWeight.Medium)
            Text(body, Modifier.padding(top = 4.dp), style = MaterialTheme.typography.bodyMedium)
            FlowRow(Modifier.align(Alignment.End), horizontalArrangement = Arrangement.End) {
                if (onClose != null) NoticeButton(stringResource(R.string.notice_close), onClose)
                if (actionLabel != null) NoticeButton(actionLabel, onAction)
            }
        }
    }
}

@Composable
private fun NoticeButton(
    label: String,
    onClick: () -> Unit,
) = TextButton(
    onClick = onClick,
    colors = ButtonDefaults.textButtonColors(contentColor = MaterialTheme.colorScheme.onErrorContainer),
) { Text(label) }

/** The app's words for the core's code, then the server's own. Without either, the code itself, for a report. */
@Composable
internal fun errorDetails(error: TableProException): String {
    val words = EDIT_WORDS[error.code]?.let { stringResource(it) }
    val said = error.info.server?.message
    val code = if (words == null) stringResource(R.string.error_code, error.code) else null
    return listOfNotNull(words, said, code).joinToString("\n\n")
}
