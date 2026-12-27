package app.tablepro.connections.form

import androidx.annotation.StringRes
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import app.tablepro.R
import app.tablepro.connections.label
import app.tablepro.ffi.SafeModeTag
import app.tablepro.interop.Environment
import app.tablepro.model.connections.ConnectionColor
import app.tablepro.model.connections.form.ConnectionFormUiState
import app.tablepro.theme.label
import app.tablepro.theme.tint

/** What the connection may do, and what tells it from the others. */
@Composable
fun OptionsSection(
    form: ConnectionFormUiState.Editing,
    actions: FormActions,
    modifier: Modifier = Modifier,
) {
    val draft = form.draft
    FormSection(R.string.section_options, modifier) {
        FormChoice(
            R.string.safe_mode,
            form.safeModes,
            draft.safeMode,
            { level -> actions.change { it.copy(safeMode = level) } },
            label = { stringResource(it.label) },
            hint = stringResource(draft.safeMode.note),
        )
        FormChoice(
            R.string.environment,
            Environment.entries,
            draft.environment,
            { environment -> actions.change { it.copy(environment = environment) } },
            label = { stringResource(it.label) },
        )
        FormChoice(
            R.string.color,
            listOf(null) + ConnectionColor.entries,
            draft.color,
            { color -> actions.change { it.copy(color = color) } },
            label = { stringResource(it?.label ?: R.string.color_none) },
            icon = { Swatch(it) },
        )
    }
}

/** The word beside it names the color. */
@Composable
private fun Swatch(color: ConnectionColor?) {
    if (color == null) {
        Icon(painterResource(R.drawable.ic_block), contentDescription = null)
    } else {
        Surface(Modifier.size(24.dp), CircleShape, color.tint().ground, border = null) {}
    }
}

private val SafeModeTag.label: Int
    @StringRes get() =
        when (this) {
            SafeModeTag.SILENT -> R.string.safe_mode_off
            SafeModeTag.READ_ONLY -> R.string.safe_mode_read_only
            else -> R.string.safe_mode_confirm
        }

private val SafeModeTag.note: Int
    @StringRes get() =
        when (this) {
            SafeModeTag.SILENT -> R.string.safe_mode_off_note
            SafeModeTag.READ_ONLY -> R.string.safe_mode_read_only_note
            else -> R.string.safe_mode_confirm_note
        }
