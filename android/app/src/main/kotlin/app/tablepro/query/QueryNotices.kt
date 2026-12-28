package app.tablepro.query

import androidx.compose.foundation.layout.Column
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import app.tablepro.R
import app.tablepro.common.Notice
import app.tablepro.common.NoticeAction
import app.tablepro.common.errorDetails
import app.tablepro.ffi.SessionLoss
import app.tablepro.ffi.SessionStateTag
import app.tablepro.interop.TableProException
import app.tablepro.model.query.QueryEntry
import app.tablepro.model.query.QueryResults
import app.tablepro.model.query.TransactionEnd
import app.tablepro.model.query.TransactionState
import app.tablepro.model.query.TransactionUiState

class TransactionActions(
    val onEnd: (commit: Boolean) -> Unit = {},
    val onEndShown: () -> Unit = {},
    val onDismissFailure: () -> Unit = {},
)

/** While a transaction is open. Only the person ends it, and what the server says against that stays below. */
@Composable
internal fun TransactionBar(
    uiState: TransactionUiState,
    actions: TransactionActions,
    modifier: Modifier = Modifier,
) = Column(modifier) {
    if (uiState.transaction != TransactionState.None) OpenTransaction(uiState, actions.onEnd)
    uiState.failure?.let {
        Notice(
            title = notEndedTitle(it),
            body = notEndedBody(it),
            color = MaterialTheme.colorScheme.errorContainer,
        ) {
            NoticeAction(stringResource(R.string.close), onClick = actions.onDismissFailure)
        }
    }
}

/** Why a transaction did not end the way the person asked. */
@Composable
internal fun notEndedTitle(end: TransactionEnd): String =
    stringResource(if (end is TransactionEnd.Lost) R.string.query_lost else R.string.transaction_refused)

@Composable
internal fun notEndedBody(end: TransactionEnd): String =
    when (end) {
        is TransactionEnd.Refused -> {
            errorDetails(TableProException(end.error))
        }

        is TransactionEnd.Lost -> {
            stringResource(
                if (end.isUnknown) R.string.query_unknown_commit else R.string.query_lost_transaction,
            )
        }

        TransactionEnd.Done, TransactionEnd.Unsure -> {
            ""
        }
    }

@Composable
private fun OpenTransaction(
    uiState: TransactionUiState,
    onEnd: (commit: Boolean) -> Unit,
) {
    val isOpen = uiState.transaction == TransactionState.Open
    Notice(
        body = stringResource(if (isOpen) R.string.transaction_open else R.string.transaction_failed),
        color = MaterialTheme.colorScheme.tertiaryContainer,
        isShort = true,
    ) {
        NoticeAction(stringResource(R.string.transaction_roll_back), enabled = !uiState.isBusy) { onEnd(false) }
        if (uiState.canCommit) {
            NoticeAction(stringResource(R.string.transaction_commit), enabled = !uiState.isBusy) { onEnd(true) }
        }
    }
}

/** What went with the connection the query had. */
@Composable
internal fun LossNotice(
    loss: SessionLoss,
    onClose: () -> Unit,
    modifier: Modifier = Modifier,
) = Notice(
    title = stringResource(R.string.query_lost),
    body = lossText(loss),
    color = MaterialTheme.colorScheme.errorContainer,
    modifier = modifier,
) {
    NoticeAction(stringResource(R.string.close), onClick = onClose)
}

@Composable
internal fun lossText(
    loss: SessionLoss,
    isUnknown: Boolean = false,
): String {
    val held = loss.kinds.map { stringResource(it.label) }
    return listOfNotNull(
        when {
            loss.inTransaction && isUnknown -> stringResource(R.string.query_unknown_commit)
            isUnknown -> stringResource(R.string.query_unknown_write)
            loss.inTransaction -> stringResource(R.string.query_lost_transaction)
            else -> null
        },
        stringResource(R.string.query_lost_state, held.joinToString()).takeIf { held.isNotEmpty() },
        stringResource(R.string.query_lost_next),
    ).joinToString(" ")
}

private val SessionStateTag.label: Int
    get() =
        when (this) {
            SessionStateTag.TEMPORARY_OBJECTS -> R.string.state_temporary_objects
            SessionStateTag.SESSION_SETTINGS -> R.string.state_settings
            SessionStateTag.USER_VARIABLES -> R.string.state_variables
            SessionStateTag.PREPARED_STATEMENTS -> R.string.state_prepared
            SessionStateTag.HELD_CURSORS -> R.string.state_cursors
            SessionStateTag.SESSION_LOCKS -> R.string.state_locks
            SessionStateTag.LISTENERS -> R.string.state_listeners
        }

/** What the server said of the statement that ended a run, and what was not run after it. */
@Composable
internal fun failureTitle(
    results: QueryResults,
    failure: QueryEntry,
    line: Int?,
): String =
    when {
        failure is QueryEntry.TimedOut -> {
            stringResource(R.string.query_timed_out)
        }

        failure is QueryEntry.Failed && failure.isUnknown -> {
            stringResource(R.string.query_lost)
        }

        results.statements.size > 1 -> {
            stringResource(
                R.string.query_failed_at,
                results.failedAt,
                results.statements.size,
            )
        }

        line == null -> {
            stringResource(R.string.query_statement_failed)
        }

        else -> {
            stringResource(R.string.query_statement_failed_on_line, line)
        }
    }

@Composable
internal fun failureBody(
    results: QueryResults,
    failure: QueryEntry,
): String {
    val failed = failure as? QueryEntry.Failed
    return listOfNotNull(
        failureText(failure),
        failed?.lost?.let { lossText(it, failed.isUnknown) },
        notRunText(results),
    ).joinToString("\n\n")
}

/** What is known of [failure] itself. */
@Composable
internal fun failureText(failure: QueryEntry): String? =
    when {
        failure is QueryEntry.Failed -> {
            runErrorText(failure).takeUnless { failure.isUnknown && failure.error.server == null }
        }

        failure is QueryEntry.TimedOut && !failure.hasEnded -> {
            stringResource(R.string.query_timed_out_unknown)
        }

        else -> {
            stringResource(R.string.query_timed_out_body)
        }
    }

@Composable
private fun runErrorText(failed: QueryEntry.Failed): String {
    val said = failed.error.server
    return when {
        said != null -> listOfNotNull(said.message, said.detail, said.hint).joinToString("\n")
        failed.error.code == "driver.read_only" -> stringResource(R.string.query_read_only_statement)
        else -> errorDetails(TableProException(failed.error))
    }
}

@Composable
internal fun notRunText(results: QueryResults): String? =
    results.notRun.takeIf { it > 0 }?.let { pluralStringResource(R.plurals.query_not_run, it, it) }
