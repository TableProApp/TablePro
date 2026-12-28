package app.tablepro.common

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp

/** A statement that can be read and copied, and not changed. [note] is said of it. */
@Composable
internal fun SqlBlock(
    sql: String,
    modifier: Modifier = Modifier,
    note: String? = null,
) = Surface(
    modifier.fillMaxWidth(),
    color = MaterialTheme.colorScheme.surfaceContainerHighest,
    shape = MaterialTheme.shapes.small,
) {
    SelectionContainer {
        Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Text(sql, fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.bodySmall)
            if (note != null) Text(note, style = MaterialTheme.typography.bodySmall)
        }
    }
}
