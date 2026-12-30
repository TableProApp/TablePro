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
import app.tablepro.common.CancelButton
import app.tablepro.common.DialogButton
import app.tablepro.common.SayDialog
import app.tablepro.common.SqlBlock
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
        // The last two are about a row that was typed.
        null, SaveStep.AskingAgain, is SaveStep.NotChecked -> {}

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
                    DialogButton(
                        pluralStringResource(R.plurals.delete_rows_confirm, step.deletes, step.deletes),
                        actions.onConfirm,
                        isDestructive = true,
                    )
                },
                dismissButton = { CancelButton(actions.onDismiss) },
            )
        }

        SaveStep.Saving -> {
            SavingDialog(stringResource(R.string.row_deleting), actions.onStop)
        }

        SaveStep.Stopped -> {
            SayDialog(stringResource(R.string.delete_rows_failed), body = null, actions.onDismiss)
        }

        is SaveStep.Failed -> {
            SayDialog(stringResource(R.string.delete_rows_failed), errorDetails(step.error), actions.onDismiss)
        }

        is SaveStep.Unknown -> {
            SayDialog(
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
        confirmButton = { DialogButton(stringResource(R.string.save), actions.onConfirm) },
        dismissButton = { CancelButton(actions.onDismiss) },
    )
}

/** An earlier save of the same new row may have gone through. */
@Composable
internal fun SaveAgainDialog(actions: SaveActions) =
    AlertDialog(
        onDismissRequest = actions.onDismiss,
        title = { Text(stringResource(R.string.save_again_title)) },
        text = { Text(stringResource(R.string.save_again_body)) },
        confirmButton = { DialogButton(stringResource(R.string.save_again), actions.onConfirm) },
        dismissButton = { CancelButton(actions.onDismiss) },
    )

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
        confirmButton = { DialogButton(stringResource(R.string.stop), onStop) },
    )
}

@Composable
private fun Statements(statements: List<PlannedStatement>) =
    statements.forEach { statement ->
        val values = statement.values.takeIf { it.isNotEmpty() }?.joinToString()
        SqlBlock(statement.sql, note = values?.let { stringResource(R.string.save_values, it) })
    }
