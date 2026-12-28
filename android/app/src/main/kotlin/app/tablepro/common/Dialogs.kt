package app.tablepro.common

import androidx.annotation.StringRes
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import app.tablepro.R

/** Says something that has no choice in it. */
@Composable
internal fun SayDialog(
    title: String,
    body: String?,
    onClose: () -> Unit,
) = AlertDialog(
    onDismissRequest = onClose,
    title = { Text(title) },
    text = body?.let { { Text(it, Modifier.verticalScroll(rememberScrollState())) } },
    confirmButton = { DialogButton(stringResource(R.string.close), onClose) },
)

/** Leaving a form with something typed in it. */
@Composable
internal fun DiscardDialog(
    @StringRes title: Int,
    onDiscard: () -> Unit,
    onKeep: () -> Unit,
    @StringRes body: Int? = null,
) = AlertDialog(
    onDismissRequest = onKeep,
    title = { Text(stringResource(title)) },
    text = body?.let { { Text(stringResource(it)) } },
    confirmButton = { DialogButton(stringResource(R.string.discard), onDiscard) },
    dismissButton = { DialogButton(stringResource(R.string.keep_editing), onKeep) },
)

/** [isDestructive] is for what can't be undone. */
@Composable
internal fun DialogButton(
    label: String,
    onClick: () -> Unit,
    isDestructive: Boolean = false,
) = TextButton(
    onClick = onClick,
    colors =
        if (isDestructive) {
            ButtonDefaults.textButtonColors(contentColor = MaterialTheme.colorScheme.error)
        } else {
            ButtonDefaults.textButtonColors()
        },
) { Text(label) }

@Composable
internal fun CancelButton(onClick: () -> Unit) = DialogButton(stringResource(R.string.cancel), onClick)
