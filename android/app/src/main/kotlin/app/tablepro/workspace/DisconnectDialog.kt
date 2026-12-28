package app.tablepro.workspace

import androidx.compose.foundation.layout.FlowRow
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import app.tablepro.R
import app.tablepro.common.errorDetails
import app.tablepro.interop.TableProException
import app.tablepro.model.workspace.DisconnectQuestion
import app.tablepro.query.SayDialog

/** The answers to [DisconnectDialog]. */
internal class DisconnectActions(
    /** Although something still runs. */
    val onDisconnect: () -> Unit,
    /** Ends every transaction, then disconnects. */
    val onEnd: (commit: Boolean) -> Unit,
    val onDismiss: () -> Unit,
)

/** Asks before a disconnect cuts something short. */
@Composable
internal fun DisconnectDialog(
    connectionName: String,
    question: DisconnectQuestion?,
    actions: DisconnectActions,
) {
    when (question) {
        null -> {}

        DisconnectQuestion.Running -> {
            Ask(
                title = stringResource(R.string.disconnect_running_title),
                body = stringResource(R.string.disconnect_running_body, connectionName),
                onDismiss = actions.onDismiss,
            ) {
                TextButton(onClick = actions.onDisconnect) {
                    Text(stringResource(R.string.disconnect_running_confirm))
                }
            }
        }

        is DisconnectQuestion.Transactions -> {
            val count = question.count
            Ask(
                title = pluralStringResource(R.plurals.disconnect_transaction_title, count, count),
                body = stringResource(R.string.disconnect_transaction_body, connectionName),
                onDismiss = actions.onDismiss,
            ) {
                TextButton(onClick = { actions.onEnd(false) }) {
                    Text(stringResource(R.string.transaction_roll_back))
                }
                if (question.canCommit) {
                    TextButton(onClick = { actions.onEnd(true) }) {
                        Text(stringResource(R.string.transaction_commit))
                    }
                }
            }
        }

        is DisconnectQuestion.Refused -> {
            SayDialog(
                stringResource(R.string.disconnect_refused),
                errorDetails(TableProException(question.error)),
                actions.onDismiss,
            )
        }
    }
}

@Composable
private fun Ask(
    title: String,
    body: String,
    onDismiss: () -> Unit,
    answers: @Composable () -> Unit,
) = AlertDialog(
    onDismissRequest = onDismiss,
    title = { Text(title) },
    text = { Text(body) },
    confirmButton = {
        FlowRow {
            TextButton(onClick = onDismiss) { Text(stringResource(R.string.query_cancel)) }
            answers()
        }
    },
)
