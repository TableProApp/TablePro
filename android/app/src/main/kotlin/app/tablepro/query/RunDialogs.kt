package app.tablepro.query

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.ButtonDefaults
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
import app.tablepro.R
import app.tablepro.common.CancelButton
import app.tablepro.common.DialogButton
import app.tablepro.common.SayDialog
import app.tablepro.common.SqlBlock
import app.tablepro.model.query.QueryQuestion

/** What stands between Run and the server. */
@Composable
internal fun RunDialog(
    question: QueryQuestion?,
    onConfirm: () -> Unit,
    onDismiss: () -> Unit,
) = when (question) {
    null -> {}

    is QueryQuestion.Confirm -> {
        ConfirmDialog(question, onConfirm, onDismiss)
    }

    is QueryQuestion.ReadOnly -> {
        SayDialog(
            stringResource(R.string.query_read_only_title, question.connection),
            stringResource(R.string.query_read_only_body),
            onDismiss,
        )
    }

    QueryQuestion.NoStatement -> {
        SayDialog(
            stringResource(R.string.query_no_statement_title),
            stringResource(R.string.query_no_statement_body),
            onDismiss,
        )
    }
}

@Composable
private fun ConfirmDialog(
    question: QueryQuestion.Confirm,
    onConfirm: () -> Unit,
    onDismiss: () -> Unit,
) {
    val count = question.statements.size
    AlertDialog(
        onDismissRequest = onDismiss,
        title = {
            Text(
                if (question.isDestructive) {
                    stringResource(R.string.query_destroy_title, question.connection)
                } else {
                    stringResource(R.string.query_confirm_title, question.connection)
                },
            )
        },
        text = {
            Column(
                Modifier.verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(16.dp),
            ) {
                Text(
                    if (question.isDestructive) {
                        stringResource(R.string.query_destroy_body)
                    } else {
                        pluralStringResource(R.plurals.query_confirm_body, count, count)
                    },
                )
                question.statements.forEach { SqlBlock(it) }
            }
        },
        confirmButton = {
            DialogButton(
                if (question.isDestructive) {
                    stringResource(R.string.query_destroy_confirm)
                } else {
                    pluralStringResource(R.plurals.query_confirm, count, count)
                },
                onConfirm,
                isDestructive = question.isDestructive,
            )
        },
        dismissButton = { CancelButton(onDismiss) },
    )
}
