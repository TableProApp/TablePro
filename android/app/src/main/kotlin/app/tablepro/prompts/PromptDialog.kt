package app.tablepro.prompts

import androidx.annotation.DrawableRes
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.wrapContentHeight
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.input.TextFieldLineLimits
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Checkbox
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedSecureTextField
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.DialogProperties
import app.tablepro.R
import app.tablepro.common.SelectableContent
import app.tablepro.common.isCrampedByKeyboard
import app.tablepro.ffi.PromptFieldInfo
import app.tablepro.ffi.PromptPurposeTag
import app.tablepro.ffi.PromptReasonTag
import app.tablepro.ffi.PromptRequest
import app.tablepro.model.prompts.Question

/** Asks one of the core's questions. Dismissing it any way ends the connect it belongs to. */
@Composable
fun PromptDialog(question: Question) {
    key(question) {
        when (val purpose = question.request.purpose) {
            is PromptPurposeTag.SshHostKey -> HostKeyDialog(question, purpose)
            is PromptPurposeTag.SshConfirmation -> ConfirmationDialog(question, purpose)
            else -> TextDialog(question)
        }
    }
}

@Composable
private fun TextDialog(question: Question) {
    val request = question.request
    var remember by rememberSaveable { mutableStateOf(false) }
    val focus = remember { FocusRequester() }
    // On a phone on its side the title and the buttons scroll with the rest, or nothing is left for the field.
    val isCramped = isCrampedByKeyboard(DIALOG)
    val connect =
        @Composable {
            TextButton(onClick = { question.answer(remember) }) { Text(stringResource(R.string.workspace_connect)) }
        }
    val cancel = @Composable { TextButton(onClick = question::dismiss) { Text(stringResource(R.string.cancel)) } }
    AlertDialog(
        onDismissRequest = question::dismiss,
        // The window is as high as the screen and the dialog stands in what the bars and the keyboard leave of it: a
        // window as high as the dialog is centered on the screen, and its buttons end up behind the keyboard.
        modifier =
            Modifier
                .fillMaxHeight()
                .then(if (isCramped) Modifier.imePadding() else Modifier.safeDrawingPadding())
                .wrapContentHeight(),
        // The window reaches above and below the dialog, where a touch would not close it as one beside it does.
        properties = DialogProperties(dismissOnClickOutside = false, decorFitsSystemWindows = false),
        icon = if (isCramped) null else ({ Icon(painterResource(request.purpose.icon), contentDescription = null) }),
        title = if (isCramped) null else ({ Text(request.title()) }),
        text = {
            Column(
                Modifier.verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(16.dp),
            ) {
                if (isCramped) Text(request.title(), style = MaterialTheme.typography.titleMedium)
                Text(request.body())
                request.fields.forEachIndexed { index, field ->
                    AnswerField(
                        question = question,
                        index = index,
                        field = field,
                        isRejected = request.purpose.reason is PromptReasonTag.Rejected,
                        isLast = index == request.fields.lastIndex,
                        onDone = { question.answer(remember) },
                        modifier = if (index == 0) Modifier.focusRequester(focus) else Modifier,
                    )
                }
                if (request.offerRemember) RememberChoice(remember, onRememberChange = { remember = it })
                if (isCramped) {
                    Row(Modifier.align(Alignment.End)) {
                        cancel()
                        connect()
                    }
                }
            }
        },
        confirmButton = { if (!isCramped) connect() },
        dismissButton = if (isCramped) null else cancel,
    )
    if (request.fields.isNotEmpty()) LaunchedEffect(Unit) { focus.requestFocus() }
}

/** What a dialog takes up around a field. */
private val DIALOG = 240.dp

@Composable
private fun AnswerField(
    question: Question,
    index: Int,
    field: PromptFieldInfo,
    isRejected: Boolean,
    isLast: Boolean,
    onDone: () -> Unit,
    modifier: Modifier = Modifier,
) {
    // Not saveable: saved state goes to disk, and the question itself keeps what was typed.
    val text = remember { TextFieldState(question.typed[index]) }
    LaunchedEffect(text) { snapshotFlow { text.text.toString() }.collect { question.typed[index] = it } }
    val label =
        question.request.purpose.fieldLabel
            ?.let { stringResource(it) } ?: field.label
    val options =
        KeyboardOptions(
            autoCorrectEnabled = false,
            keyboardType = if (field.secret) KeyboardType.Password else KeyboardType.Ascii,
            imeAction = if (isLast) ImeAction.Go else ImeAction.Next,
        )
    if (field.secret) {
        OutlinedSecureTextField(
            state = text,
            modifier = modifier.fillMaxWidth(),
            label = { Text(label) },
            isError = isRejected && text.text.isEmpty(),
            keyboardOptions = options,
            onKeyboardAction = { next -> if (isLast) onDone() else next() },
        )
    } else {
        OutlinedTextField(
            state = text,
            modifier = modifier.fillMaxWidth(),
            label = { Text(label) },
            lineLimits = TextFieldLineLimits.SingleLine,
            keyboardOptions = options,
            onKeyboardAction = { next -> if (isLast) onDone() else next() },
        )
    }
}

@Composable
private fun RememberChoice(
    remember: Boolean,
    onRememberChange: (Boolean) -> Unit,
) {
    Row(
        Modifier
            .fillMaxWidth()
            .heightIn(min = 48.dp)
            .toggleable(remember, role = Role.Checkbox, onValueChange = onRememberChange),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Checkbox(checked = remember, onCheckedChange = null)
        Text(stringResource(R.string.prompt_remember))
    }
}

@Composable
private fun HostKeyDialog(
    question: Question,
    purpose: PromptPurposeTag.SshHostKey,
) {
    AlertDialog(
        onDismissRequest = question::dismiss,
        icon = { Icon(painterResource(R.drawable.ic_shield), contentDescription = null) },
        title = { Text(stringResource(R.string.host_key_unknown_title)) },
        text = {
            Column(
                Modifier.verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(16.dp),
            ) {
                Text(stringResource(R.string.host_key_unknown_body, purpose.host))
                Fingerprint(purpose.algorithm, purpose.fingerprint)
            }
        },
        confirmButton = {
            TextButton(onClick = { question.answer() }) { Text(stringResource(R.string.host_key_trust)) }
        },
        dismissButton = { TextButton(onClick = question::dismiss) { Text(stringResource(R.string.cancel)) } },
    )
}

/** A server's key as `ssh-keygen -l` prints it, to compare and to copy. */
@Composable
fun Fingerprint(
    algorithm: String,
    fingerprint: String,
    modifier: Modifier = Modifier,
) {
    SelectableContent(modifier) {
        Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
            Text(algorithm, style = MaterialTheme.typography.labelLarge)
            Text(fingerprint, fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.bodyMedium)
        }
    }
}

@Composable
private fun ConfirmationDialog(
    question: Question,
    purpose: PromptPurposeTag.SshConfirmation,
) {
    AlertDialog(
        onDismissRequest = question::dismiss,
        title = { Text(stringResource(R.string.prompt_ssh_asks)) },
        text = { Text(purpose.text, Modifier.verticalScroll(rememberScrollState())) },
        confirmButton = { TextButton(onClick = { question.answer() }) { Text(stringResource(R.string.yes)) } },
        dismissButton = { TextButton(onClick = question::dismiss) { Text(stringResource(R.string.no)) } },
    )
}

@Composable
private fun PromptRequest.title(): String =
    when (val purpose = purpose) {
        is PromptPurposeTag.FileKey -> {
            stringResource(R.string.prompt_file_key)
        }

        is PromptPurposeTag.SshPassword -> {
            stringResource(R.string.prompt_ssh_password)
        }

        is PromptPurposeTag.SshPassphrase -> {
            stringResource(R.string.prompt_ssh_passphrase)
        }

        is PromptPurposeTag.SshKeyboardInteractive -> {
            purpose.name.ifBlank { stringResource(R.string.prompt_ssh_code) }
        }

        else -> {
            stringResource(R.string.prompt_password)
        }
    }

@Composable
private fun PromptRequest.body(): String {
    val purpose = purpose
    if (purpose is PromptPurposeTag.SshKeyboardInteractive && purpose.instructions.isNotBlank()) {
        return purpose.instructions
    }
    val body =
        when (purpose.reason) {
            is PromptReasonTag.Rejected -> R.string.prompt_rejected
            is PromptReasonTag.KeyringUnavailable, is PromptReasonTag.KeyringLocked -> R.string.prompt_not_readable
            is PromptReasonTag.NotStored, null -> R.string.prompt_for
        }
    return stringResource(body, target)
}

private val PromptPurposeTag.reason: PromptReasonTag?
    get() =
        when (this) {
            is PromptPurposeTag.DatabasePassword -> reason
            is PromptPurposeTag.FileKey -> reason
            is PromptPurposeTag.SshPassword -> reason
            is PromptPurposeTag.SshPassphrase -> reason
            else -> null
        }

// Only an SSH server names its own fields. The core's names are for a log.
private val PromptPurposeTag.fieldLabel: Int?
    get() =
        when (this) {
            is PromptPurposeTag.FileKey -> R.string.field_file_key
            is PromptPurposeTag.SshPassphrase -> R.string.field_passphrase
            is PromptPurposeTag.SshKeyboardInteractive -> null
            else -> R.string.field_password
        }

private val PromptPurposeTag.icon: Int
    @DrawableRes get() =
        when (this) {
            is PromptPurposeTag.SshPassphrase, is PromptPurposeTag.FileKey -> R.drawable.ic_key
            else -> R.drawable.ic_lock
        }
