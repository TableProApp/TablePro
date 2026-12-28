package app.tablepro.workspace

import androidx.compose.foundation.layout.FlowRow
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import app.tablepro.R
import app.tablepro.common.CancelButton
import app.tablepro.common.DialogButton
import app.tablepro.common.SayDialog
import app.tablepro.model.workspace.DisconnectQuestion
import app.tablepro.query.notEndedBody
import app.tablepro.query.notEndedTitle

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
                DialogButton(stringResource(R.string.disconnect_running_confirm), actions.onDisconnect)
            }
        }

        is DisconnectQuestion.Transactions -> {
            val count = question.count
            Ask(
                title = pluralStringResource(R.plurals.disconnect_transaction_title, count, count),
                body = stringResource(R.string.disconnect_transaction_body, connectionName),
                onDismiss = actions.onDismiss,
            ) {
                DialogButton(stringResource(R.string.transaction_roll_back), { actions.onEnd(false) })
                if (question.canCommit) {
                    DialogButton(stringResource(R.string.transaction_commit), { actions.onEnd(true) })
                }
            }
        }

        is DisconnectQuestion.NotEnded -> {
            SayDialog(notEndedTitle(question.end), notEndedBody(question.end), actions.onDismiss)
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
            CancelButton(onDismiss)
            answers()
        }
    },
)
