package app.tablepro.connections.form

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.relocation.BringIntoViewRequester
import androidx.compose.foundation.relocation.bringIntoViewRequester
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import app.tablepro.R
import app.tablepro.common.errorDetails
import app.tablepro.common.text
import app.tablepro.ffi.ConnectionWarningTag
import app.tablepro.ffi.HostKeyFailure
import app.tablepro.ffi.NetworkAddress
import app.tablepro.model.connections.form.TestStatus
import app.tablepro.network.rememberLocalNetworkAccess
import app.tablepro.prompts.Fingerprint

/** Tries the settings as they are now, without saving them. */
@Composable
fun TestSection(
    status: TestStatus,
    onTest: () -> Unit,
    onCancel: () -> Unit,
    onForgetHostKey: () -> Unit,
    modifier: Modifier = Modifier,
) {
    // It is the last thing on the page, and what comes of it is longer than the button.
    val place = remember { BringIntoViewRequester() }
    LaunchedEffect(status) { if (status != TestStatus.Idle) place.bringIntoView() }
    Column(Modifier.bringIntoViewRequester(place).then(modifier), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Row(
            horizontalArrangement = Arrangement.spacedBy(16.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (status == TestStatus.Running) {
                OutlinedButton(onClick = onCancel) { Text(stringResource(R.string.test_stop)) }
                val label = stringResource(R.string.test_running)
                CircularProgressIndicator(Modifier.size(24.dp).semantics { contentDescription = label })
            } else {
                FilledTonalButton(onClick = onTest) { Text(stringResource(R.string.test)) }
            }
            if (status is TestStatus.Passed) {
                FormNote(stringResource(R.string.test_passed), icon = R.drawable.ic_check)
            }
        }
        if (status is TestStatus.Passed) {
            status.warnings.forEach { FormNote(it.words(), icon = R.drawable.ic_warning) }
        }
        if (status is TestStatus.Failed) {
            val blocked = status.error.info.blocked
            val hostKey = status.error.info.hostKey
            when {
                blocked != null -> LocalNetworkBlocked(blocked, onTest)
                hostKey != null -> HostKeyChanged(hostKey, onForgetHostKey)
                else -> FormNote(errorDetails(status.error), isProblem = true)
            }
        }
    }
}

@Composable
private fun LocalNetworkBlocked(
    address: NetworkAddress,
    onAllow: () -> Unit,
) {
    val access = rememberLocalNetworkAccess(onAllow)
    val body = if (access.opensSettings) R.string.local_network_settings_body else R.string.local_network_body
    val action = if (access.opensSettings) R.string.local_network_open_settings else R.string.local_network_allow
    FormNote(stringResource(body, address.text), icon = R.drawable.ic_lan)
    FilledTonalButton(onClick = access.request) { Text(stringResource(action)) }
}

@Composable
private fun HostKeyChanged(
    failure: HostKeyFailure,
    onForgetHostKey: () -> Unit,
) {
    FormNote(stringResource(R.string.host_key_changed_body, failure.host), isProblem = true)
    Fingerprint(failure.algorithm, failure.fingerprint)
    if (failure.trustAllowed) {
        TextButton(onClick = onForgetHostKey) { Text(stringResource(R.string.host_key_accept)) }
    }
}

@Composable
private fun ConnectionWarningTag.words(): String =
    when (this) {
        is ConnectionWarningTag.TlsNotUsed -> {
            stringResource(R.string.test_warning_tls)
        }

        is ConnectionWarningTag.EncryptionKeyNotUsed -> {
            stringResource(R.string.test_warning_key)
        }

        is ConnectionWarningTag.PasswordExpires -> {
            val days = days?.toInt() ?: 0
            if (days > 0) {
                pluralStringResource(R.plurals.test_warning_expires, days, days)
            } else {
                stringResource(R.string.test_warning_expired)
            }
        }
    }
