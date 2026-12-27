package app.tablepro.connections.form

import android.content.ClipData
import androidx.compose.foundation.relocation.BringIntoViewRequester
import androidx.compose.foundation.relocation.bringIntoViewRequester
import androidx.compose.runtime.Composable
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.platform.LocalClipboard
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import app.tablepro.R
import app.tablepro.ffi.TlsModeTag
import app.tablepro.model.connections.form.ConnectionDraft
import app.tablepro.model.connections.form.ConnectionFormUiState
import app.tablepro.model.connections.form.FieldProblem
import app.tablepro.model.connections.form.FormField
import app.tablepro.model.connections.form.FormSecrets
import app.tablepro.model.connections.form.SecretField
import kotlinx.coroutines.launch

/** What the parts of the form can ask for. */
class FormActions(
    val secrets: FormSecrets,
    val change: ((ConnectionDraft) -> ConnectionDraft) -> Unit = {},
    val setSecret: (SecretField, String) -> Unit = { _, _ -> },
    val chooseTlsMode: (TlsModeTag) -> Unit = {},
    val pickDatabase: (uri: String) -> Unit = {},
    val makeNewDatabase: () -> Unit = {},
    val pickCaFile: (uri: String) -> Unit = {},
    val pasteCaFile: (String) -> Unit = {},
    val removeCaFile: () -> Unit = {},
    val pickSshKey: (uri: String) -> Unit = {},
    val pasteSshKey: (String) -> Unit = {},
    val nothingToPaste: () -> Unit = {},
    val test: () -> Unit = {},
    val cancelTest: () -> Unit = {},
    val forgetHostKey: () -> Unit = {},
    val save: () -> Unit = {},
    val saveFailureShown: () -> Unit = {},
)

/** Where each field is, to go to the first one that needs another look. */
class FormAnchors {
    private val anchors = FormField.entries.associateWith { Anchor() }

    internal operator fun get(field: FormField): Anchor = anchors.getValue(field)

    suspend fun show(field: FormField) {
        val anchor = get(field)
        // Buttons take no focus from a finger, so those are only scrolled to.
        if (field !in WITH_BUTTONS) anchor.focus.requestFocus()
        anchor.place.bringIntoView()
    }

    internal class Anchor {
        val focus = FocusRequester()
        val place = BringIntoViewRequester()
    }

    private companion object {
        val WITH_BUTTONS = setOf(FormField.File, FormField.SshKey, FormField.CaFile)
    }
}

internal fun Modifier.anchor(
    anchors: FormAnchors,
    field: FormField,
): Modifier = bringIntoViewRequester(anchors[field].place).focusRequester(anchors[field].focus)

@Composable
internal fun ConnectionFormUiState.Editing.problem(field: FormField): String? {
    val words =
        when (problems[field] ?: return null) {
            FieldProblem.Required -> {
                if (field ==
                    FormField.Name
                ) {
                    R.string.problem_new_name
                } else {
                    R.string.problem_required
                }
            }

            FieldProblem.NotAPort -> {
                R.string.problem_port
            }

            FieldProblem.NotAHost -> {
                R.string.problem_host
            }
        }
    return stringResource(words)
}

/** Takes the text on the clipboard, or says that there is none. */
@Composable
internal fun rememberPaste(
    onPaste: (String) -> Unit,
    onEmpty: () -> Unit,
): () -> Unit {
    val clipboard = LocalClipboard.current
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    return {
        scope.launch {
            val clip: ClipData? = clipboard.getClipEntry()?.clipData
            val text = clip?.takeIf { it.itemCount > 0 }?.getItemAt(0)?.coerceToText(context)
            if (text.isNullOrBlank()) onEmpty() else onPaste(text.toString())
        }
    }
}
