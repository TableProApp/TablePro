package app.tablepro.grid

import android.content.ClipData
import android.os.Build
import android.widget.Toast
import androidx.annotation.StringRes
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.ClipEntry
import androidx.compose.ui.platform.Clipboard
import androidx.compose.ui.platform.LocalClipboard
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import app.tablepro.R
import app.tablepro.ffi.GridCopyFormat
import app.tablepro.model.grid.GridCopied
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch

/** Puts what the core rendered on the clipboard. What it could not copy stays in [problem] for [CopyProblemDialog]. */
@Stable
class Copier internal constructor(
    private val scope: CoroutineScope,
    private val clipboard: Clipboard,
    private val confirm: () -> Unit,
) {
    internal var problem by mutableStateOf<GridCopied?>(null)

    fun copy(render: suspend () -> GridCopied?) {
        scope.launch {
            when (val copied = render()) {
                null -> {}

                is GridCopied.Text -> {
                    copyText(copied.text)
                }

                GridCopied.TooLarge, is GridCopied.Failed -> {
                    problem = copied
                }
            }
        }
    }

    fun copyText(text: String) {
        scope.launch {
            clipboard.setClipEntry(ClipEntry(ClipData.newPlainText(null, text)))
            confirm()
        }
    }
}

@Composable
fun rememberCopier(): Copier {
    val scope = rememberCoroutineScope()
    val clipboard = LocalClipboard.current
    val context = LocalContext.current
    val copied = stringResource(R.string.grid_copied)
    return remember(scope, clipboard, context, copied) {
        Copier(scope, clipboard) {
            // From Android 13 on the system shows what was copied.
            if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) {
                Toast.makeText(context, copied, Toast.LENGTH_SHORT).show()
            }
        }
    }
}

@Composable
fun CopyProblemDialog(copier: Copier) {
    val problem = copier.problem ?: return
    AlertDialog(
        onDismissRequest = { copier.problem = null },
        confirmButton = {
            TextButton(onClick = { copier.problem = null }) { Text(stringResource(android.R.string.ok)) }
        },
        title = { Text(stringResource(R.string.grid_copy_failed)) },
        text = {
            Text(
                when (problem) {
                    is GridCopied.Failed -> stringResource(R.string.error_code, problem.error.code)
                    else -> stringResource(R.string.grid_copy_too_large)
                },
            )
        },
    )
}

/** What rows can be copied as. */
internal enum class CopyFormat(
    @StringRes val label: Int,
    val format: GridCopyFormat,
) {
    Text(R.string.grid_copy_as_text, GridCopyFormat.TSV),
    TextWithNames(R.string.grid_copy_as_text_with_names, GridCopyFormat.TSV_WITH_HEADERS),
    Csv(R.string.grid_copy_as_csv, GridCopyFormat.CSV_WITH_HEADERS),
    Json(R.string.grid_copy_as_json, GridCopyFormat.JSON),
    Markdown(R.string.grid_copy_as_markdown, GridCopyFormat.MARKDOWN),
}

@Composable
internal fun CopyFormatItems(onPick: (GridCopyFormat) -> Unit) {
    CopyFormat.entries.forEach { choice ->
        DropdownMenuItem(text = { Text(stringResource(choice.label)) }, onClick = { onPick(choice.format) })
    }
}
