package app.tablepro.query

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.size
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.SplitButtonDefaults
import androidx.compose.material3.SplitButtonLayout
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEvent
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.isCtrlPressed
import androidx.compose.ui.input.key.isShiftPressed
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.type
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import app.tablepro.R
import app.tablepro.model.query.QueryProgress

/** What a person can do about running. */
class RunActions(
    /** The selection, or the statement at the caret. */
    val onRun: () -> Unit = {},
    val onRunAll: () -> Unit = {},
    val onStop: () -> Unit = {},
)

/** Run, or Stop in the same place while [running]. */
@Composable
internal fun RunButtons(
    running: QueryProgress?,
    canRun: Boolean,
    actions: RunActions,
    modifier: Modifier = Modifier,
) = if (running == null) {
    RunButton(canRun, actions, modifier)
} else {
    StopButton(running, actions.onStop, modifier)
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun RunButton(
    canRun: Boolean,
    actions: RunActions,
    modifier: Modifier = Modifier,
) {
    var isOpen by remember { mutableStateOf(false) }
    val more = stringResource(R.string.query_run_options)
    Box(modifier) {
        SplitButtonLayout(
            leadingButton = {
                SplitButtonDefaults.LeadingButton(onClick = actions.onRun, enabled = canRun) {
                    Icon(
                        painterResource(R.drawable.ic_play),
                        contentDescription = null,
                        Modifier.size(SplitButtonDefaults.LeadingIconSize),
                    )
                    Spacer(Modifier.size(ButtonDefaults.IconSpacing))
                    Text(stringResource(R.string.query_run))
                }
            },
            trailingButton = {
                SplitButtonDefaults.TrailingButton(
                    checked = isOpen,
                    onCheckedChange = { isOpen = it },
                    modifier = Modifier.semantics { contentDescription = more },
                    enabled = canRun,
                ) {
                    Icon(painterResource(R.drawable.ic_arrow_drop_down), contentDescription = null)
                }
            },
        )
        DropdownMenu(expanded = isOpen, onDismissRequest = { isOpen = false }) {
            DropdownMenuItem(
                text = { Text(stringResource(R.string.query_run_all)) },
                onClick = {
                    isOpen = false
                    actions.onRunAll()
                },
            )
        }
    }
}

@Composable
private fun StopButton(
    running: QueryProgress,
    onStop: () -> Unit,
    modifier: Modifier = Modifier,
) = Row(
    modifier,
    horizontalArrangement = Arrangement.spacedBy(12.dp),
    verticalAlignment = Alignment.CenterVertically,
) {
    val elapsed = elapsedSince(running.startedAt)
    val label = stringResource(R.string.query_running_for, elapsed)
    Text(
        elapsed,
        Modifier.semantics { contentDescription = label },
        maxLines = 1,
        style = MaterialTheme.typography.labelLarge,
    )
    FilledTonalButton(onClick = onStop, enabled = !running.isStopping) {
        Icon(painterResource(R.drawable.ic_stop), contentDescription = null, Modifier.size(ButtonDefaults.IconSize))
        Spacer(Modifier.size(ButtonDefaults.IconSpacing))
        Text(stringResource(if (running.isStopping) R.string.query_stopping else R.string.query_stop))
    }
}

/** The keys a person at a hardware keyboard runs with. MainActivity lists them. */
internal fun RunActions.onKey(event: KeyEvent): Boolean {
    if (event.type != KeyEventType.KeyDown || !event.isCtrlPressed) return false
    when {
        event.key == Key.Period -> onStop()
        event.key != Key.Enter && event.key != Key.NumPadEnter -> return false
        event.isShiftPressed -> onRunAll()
        else -> onRun()
    }
    return true
}
