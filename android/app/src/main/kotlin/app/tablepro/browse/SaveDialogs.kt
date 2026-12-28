package app.tablepro.browse

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.DialogProperties
import app.tablepro.R
import app.tablepro.common.errorDetails
import app.tablepro.common.rememberIsLate
import app.tablepro.ffi.PlannedStatement
import app.tablepro.model.browse.SaveStep

/** What a person answers while rows are deleted. */
class SaveActions(
    val onConfirm: () -> Unit,
    val onStop: () -> Unit,
    val onDismiss: () -> Unit,
)

/** Deleting asks at every level of Safe Mode, and says how it ended. */
@Composable
internal fun DeleteDialog(
    step: SaveStep?,
    tableName: String,
    actions: SaveActions,
) {
    when (step) {
        null -> {}

        is SaveStep.Asking -> {
            AlertDialog(
                onDismissRequest = actions.onDismiss,
                title = {
                    Text(pluralStringResource(R.plurals.delete_rows_title, step.deletes, step.deletes, tableName))
                },
                text = {
                    Column(
                        Modifier.verticalScroll(rememberScrollState()),
                        verticalArrangement = Arrangement.spacedBy(16.dp),
                    ) {
                        Text(stringResource(R.string.delete_rows_body))
                        Statements(step.statements)
                    }
                },
                confirmButton = {
                    TextButton(
                        onClick = actions.onConfirm,
                        colors = ButtonDefaults.textButtonColors(contentColor = MaterialTheme.colorScheme.error),
                    ) { Text(pluralStringResource(R.plurals.delete_rows_confirm, step.deletes, step.deletes)) }
                },
                dismissButton = { CancelButton(actions.onDismiss) },
            )
        }

        SaveStep.Saving -> {
            SavingDialog(stringResource(R.string.row_deleting), actions.onStop)
        }

        is SaveStep.Failed -> {
            EndDialog(stringResource(R.string.delete_rows_failed), errorDetails(step.error), actions.onDismiss)
        }

        is SaveStep.Unknown -> {
            EndDialog(
                stringResource(R.string.delete_rows_unknown),
                stringResource(R.string.delete_rows_unknown_body),
                actions.onDismiss,
            )
        }
    }
}

/** Safe Mode's question, with what will run. */
@Composable
internal fun SaveDialog(
    step: SaveStep.Asking,
    connectionName: String,
    actions: SaveActions,
) {
    val count = step.statements.size
    AlertDialog(
        onDismissRequest = actions.onDismiss,
        title = { Text(stringResource(R.string.save_ask_title)) },
        text = {
            Column(
                Modifier.verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(16.dp),
            ) {
                Text(pluralStringResource(R.plurals.save_ask_body, count, connectionName))
                Statements(step.statements)
            }
        },
        confirmButton = { TextButton(onClick = actions.onConfirm) { Text(stringResource(R.string.row_save)) } },
        dismissButton = { CancelButton(actions.onDismiss) },
    )
}

/** Only a save that takes long shows this. It cannot be tapped away, for the server may be writing. */
@Composable
internal fun SavingDialog(
    label: String,
    onStop: () -> Unit,
) {
    if (!rememberIsLate()) return
    AlertDialog(
        onDismissRequest = {},
        properties = DialogProperties(dismissOnBackPress = false, dismissOnClickOutside = false),
        title = { Text(label) },
        text = { LinearProgressIndicator(Modifier.fillMaxWidth()) },
        confirmButton = { TextButton(onClick = onStop) { Text(stringResource(R.string.row_stop)) } },
    )
}

/** Leaving a form with something typed in it. */
@Composable
internal fun DiscardDialog(
    onDiscard: () -> Unit,
    onKeep: () -> Unit,
) = AlertDialog(
    onDismissRequest = onKeep,
    title = { Text(stringResource(R.string.row_discard_title)) },
    confirmButton = { TextButton(onClick = onDiscard) { Text(stringResource(R.string.row_discard)) } },
    dismissButton = { TextButton(onClick = onKeep) { Text(stringResource(R.string.row_keep_editing)) } },
)

@Composable
private fun EndDialog(
    title: String,
    body: String,
    onClose: () -> Unit,
) = AlertDialog(
    onDismissRequest = onClose,
    title = { Text(title) },
    text = { Text(body, Modifier.verticalScroll(rememberScrollState())) },
    confirmButton = { TextButton(onClick = onClose) { Text(stringResource(android.R.string.ok)) } },
)

@Composable
private fun CancelButton(onClick: () -> Unit) =
    TextButton(onClick = onClick) { Text(stringResource(R.string.cancel_change)) }

@Composable
private fun Statements(statements: List<PlannedStatement>) {
    if (statements.isEmpty()) return
    Surface(color = MaterialTheme.colorScheme.surfaceContainerHighest, shape = MaterialTheme.shapes.small) {
        SelectionContainer {
            Column(
                Modifier.fillMaxWidth().heightIn(min = 48.dp).padding(12.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                statements.forEach { statement ->
                    Text(
                        statement.sql,
                        fontFamily = FontFamily.Monospace,
                        style = MaterialTheme.typography.bodySmall,
                    )
                    if (statement.values.isNotEmpty()) {
                        Text(
                            stringResource(R.string.save_values, statement.values.joinToString()),
                            style = MaterialTheme.typography.bodySmall,
                        )
                    }
                }
            }
        }
    }
}
