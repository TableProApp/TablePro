package app.tablepro.query

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import app.tablepro.R
import app.tablepro.common.ErrorNotice
import app.tablepro.common.errorDetails
import app.tablepro.ffi.SessionLoss
import app.tablepro.ffi.SessionStateTag
import app.tablepro.interop.TableProException
import app.tablepro.model.query.QueryEntry
import app.tablepro.model.query.QueryResults
import app.tablepro.model.query.TransactionState
import app.tablepro.model.query.TransactionUiState

class TransactionActions(
    val onEnd: (commit: Boolean) -> Unit = {},
    val onEndShown: () -> Unit = {},
    val onDismissRefusal: () -> Unit = {},
)

/** While a transaction is open. Only the person ends it, and what the server says against that stays below. */
@Composable
internal fun TransactionBar(
    uiState: TransactionUiState,
    actions: TransactionActions,
    modifier: Modifier = Modifier,
) = Column(modifier) {
    if (uiState.transaction != TransactionState.None) OpenTransaction(uiState, actions.onEnd)
    uiState.refusal?.let {
        ErrorNotice(
            stringResource(R.string.transaction_refused),
            TableProException(it),
            onClose = actions.onDismissRefusal,
        )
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
    NoticeAction(stringResource(R.string.notice_close), onClick = onClose)
}

@Composable
internal fun lossText(loss: SessionLoss): String {
    val held = loss.kinds.map { stringResource(it.label) }
    return listOfNotNull(
        stringResource(R.string.query_lost_transaction).takeIf { loss.inTransaction },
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
    failure: QueryEntry,
    line: Int?,
): String =
    when {
        failure is QueryEntry.TimedOut -> stringResource(R.string.query_timed_out)
        line == null -> stringResource(R.string.query_statement_failed)
        else -> stringResource(R.string.query_statement_failed_on_line, line)
    }

@Composable
internal fun failureBody(
    results: QueryResults,
    failure: QueryEntry,
): String {
    val failed = failure as? QueryEntry.Failed
    return listOfNotNull(
        if (failed == null) stringResource(R.string.query_timed_out_body) else runErrorText(failed),
        failed?.lost?.let { lossText(it) },
        notRunText(results),
    ).joinToString("\n\n")
}

@Composable
internal fun runErrorText(failed: QueryEntry.Failed): String {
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

/** Something to know that stays on the page until it is dealt with. [isShort] puts the actions beside the text. */
@Composable
internal fun Notice(
    body: String,
    color: Color,
    modifier: Modifier = Modifier,
    title: String? = null,
    isShort: Boolean = false,
    actions: (@Composable () -> Unit)? = null,
) = Surface(
    modifier.fillMaxWidth().semantics { liveRegion = LiveRegionMode.Polite },
    color = color,
) {
    if (isShort && LocalDensity.current.fontScale <= LARGE_TEXT) {
        Row(Modifier.padding(start = 16.dp, end = 8.dp), verticalAlignment = Alignment.CenterVertically) {
            Text(body, Modifier.weight(1f).padding(vertical = 12.dp), style = MaterialTheme.typography.bodyMedium)
            actions?.invoke()
        }
        return@Surface
    }
    Column(Modifier.padding(start = 16.dp, top = 12.dp, end = 8.dp, bottom = if (actions == null) 12.dp else 0.dp)) {
        Column(Modifier.padding(end = 8.dp)) {
            if (title != null) Text(title, style = MaterialTheme.typography.titleSmall)
            Text(body, style = MaterialTheme.typography.bodyMedium)
        }
        if (actions != null) {
            FlowRow(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) { actions() }
        }
    }
}

/** From here on a line of text does not fit beside two buttons on a phone. */
private const val LARGE_TEXT = 1.3f

@Composable
internal fun NoticeAction(
    label: String,
    enabled: Boolean = true,
    onClick: () -> Unit,
) = TextButton(
    onClick = onClick,
    enabled = enabled,
    colors = ButtonDefaults.textButtonColors(contentColor = LocalContentColor.current),
) { Text(label) }
