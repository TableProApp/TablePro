package app.tablepro.connections.form

import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts.OpenDocument
import androidx.annotation.DrawableRes
import androidx.annotation.StringRes
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.text.input.InputTransformation
import androidx.compose.foundation.text.input.maxLengthTrim
import androidx.compose.material3.Icon
import androidx.compose.material3.ListItem
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import app.tablepro.R
import app.tablepro.common.errorDetails
import app.tablepro.common.forData
import app.tablepro.ffi.TlsModeTag
import app.tablepro.model.connections.form.ConnectionFormUiState
import app.tablepro.model.connections.form.DraftFile
import app.tablepro.model.connections.form.FormField
import app.tablepro.model.connections.form.SecretField
import app.tablepro.model.connections.form.SshLogin

@Composable
fun ServerSection(
    form: ConnectionFormUiState.Editing,
    actions: FormActions,
    anchors: FormAnchors,
    modifier: Modifier = Modifier,
) {
    val draft = form.draft
    FormSection(R.string.section_server, modifier) {
        FormTextField(
            R.string.field_host,
            draft.host,
            { text -> actions.change { it.copy(host = text) } },
            Modifier.anchor(anchors, FormField.Host),
            problem = form.problem(FormField.Host),
            keyboard = HostText,
        )
        FormTextField(
            R.string.field_port,
            draft.port,
            { text -> actions.change { it.copy(port = text) } },
            Modifier.anchor(anchors, FormField.Port),
            problem = form.problem(FormField.Port),
            keyboard = PortText,
            transformation = InputTransformation.maxLengthTrim(PORT_DIGITS),
        )
        FormTextField(
            R.string.field_database,
            draft.database,
            { text -> actions.change { it.copy(database = text) } },
            Modifier.anchor(anchors, FormField.Database),
            problem = form.problem(FormField.Database),
            hint = if (form.engine.databaseRequired) null else stringResource(R.string.optional),
        )
        FormTextField(
            R.string.field_username,
            draft.username,
            { text -> actions.change { it.copy(username = text) } },
        )
        FormSecretField(
            R.string.field_password,
            actions.secrets.database,
            { actions.setSecret(SecretField.Database, it) },
            hint = secretHint(form),
        )
    }
}

@Composable
fun EncryptionSection(
    form: ConnectionFormUiState.Editing,
    actions: FormActions,
    modifier: Modifier = Modifier,
) {
    if (form.engine.supportedTlsModes.isEmpty()) return
    val draft = form.draft
    FormSection(R.string.section_encryption, modifier) {
        FormChoice(
            R.string.encryption_mode,
            form.engine.supportedTlsModes,
            draft.tlsMode,
            actions.chooseTlsMode,
            label = { stringResource(it.label) },
            hint = draft.tlsMode.note?.let { stringResource(it) },
        )
        if (draft.verifiesCertificate) {
            ChosenFile(
                R.string.ca_certificate,
                draft.caFile?.name ?: stringResource(R.string.ca_system),
                icon = R.drawable.ic_shield,
            )
            FileButtons(
                paste = R.string.ca_paste,
                onPick = actions.pickCaFile,
                onPaste = actions.pasteCaFile,
                onEmptyPaste = actions.nothingToPaste,
            ) {
                if (draft.caFile != null) {
                    OutlinedButton(onClick = actions.removeCaFile) { Text(stringResource(R.string.ca_remove)) }
                }
            }
            form.refused[FormField.CaFile]?.let { FormNote(errorDetails(it), isProblem = true) }
        }
    }
}

@Composable
fun SshSection(
    form: ConnectionFormUiState.Editing,
    actions: FormActions,
    anchors: FormAnchors,
    modifier: Modifier = Modifier,
) {
    val draft = form.draft
    FormSection(R.string.details_ssh, modifier) {
        ListItem(
            checked = draft.usesSsh,
            onCheckedChange = { isOn -> actions.change { it.copy(usesSsh = isOn) } },
            modifier = Modifier.clip(MaterialTheme.shapes.medium),
            supportingContent = { Text(stringResource(R.string.ssh_tunnel_note)) },
            trailingContent = { Switch(draft.usesSsh, onCheckedChange = null) },
            colors =
                ListItemDefaults.colors(
                    containerColor = MaterialTheme.colorScheme.surfaceContainer,
                    selectedContainerColor = MaterialTheme.colorScheme.surfaceContainer,
                    selectedContentColor = MaterialTheme.colorScheme.onSurface,
                    selectedSupportingContentColor = MaterialTheme.colorScheme.onSurfaceVariant,
                ),
        ) { Text(stringResource(R.string.ssh_tunnel)) }
        if (draft.usesSsh) SshFields(form, actions, anchors)
    }
}

@Composable
private fun SshFields(
    form: ConnectionFormUiState.Editing,
    actions: FormActions,
    anchors: FormAnchors,
) {
    val draft = form.draft
    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        FormTextField(
            R.string.field_ssh_host,
            draft.sshHost,
            { text -> actions.change { it.copy(sshHost = text) } },
            Modifier.anchor(anchors, FormField.SshHost),
            problem = form.problem(FormField.SshHost),
            keyboard = HostText,
        )
        FormTextField(
            R.string.field_ssh_port,
            draft.sshPort,
            { text -> actions.change { it.copy(sshPort = text) } },
            Modifier.anchor(anchors, FormField.SshPort),
            problem = form.problem(FormField.SshPort),
            hint = stringResource(R.string.ssh_port_hint),
            keyboard = PortText,
            transformation = InputTransformation.maxLengthTrim(PORT_DIGITS),
        )
        FormTextField(
            R.string.field_ssh_username,
            draft.sshUsername,
            { text -> actions.change { it.copy(sshUsername = text) } },
            Modifier.anchor(anchors, FormField.SshUsername),
            problem = form.problem(FormField.SshUsername),
        )
        SshLoginChoice(draft.sshLogin) { login -> actions.change { it.copy(sshLogin = login) } }
        when (draft.sshLogin) {
            SshLogin.Password -> {
                FormSecretField(
                    R.string.field_ssh_password,
                    actions.secrets.ssh,
                    { actions.setSecret(SecretField.Ssh, it) },
                    hint = secretHint(form),
                )
            }

            SshLogin.PrivateKey -> {
                SshKeyFields(form, actions, anchors)
            }
        }
    }
}

@Composable
private fun SshLoginChoice(
    chosen: SshLogin,
    onChoose: (SshLogin) -> Unit,
) {
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Text(stringResource(R.string.ssh_login), style = MaterialTheme.typography.labelLarge)
        SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth()) {
            SshLogin.entries.forEach { login ->
                SegmentedButton(
                    selected = login == chosen,
                    onClick = { onChoose(login) },
                    shape = SegmentedButtonDefaults.itemShape(login.ordinal, SshLogin.entries.size),
                ) {
                    val label =
                        when (login) {
                            SshLogin.Password -> R.string.ssh_login_password
                            SshLogin.PrivateKey -> R.string.ssh_login_key
                        }
                    Text(stringResource(label))
                }
            }
        }
    }
}

@Composable
private fun SshKeyFields(
    form: ConnectionFormUiState.Editing,
    actions: FormActions,
    anchors: FormAnchors,
) {
    val key = form.draft.sshKey
    Column(
        Modifier.anchor(anchors, FormField.SshKey),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        ChosenFile(R.string.ssh_key, key)
        FileButtons(
            paste = R.string.ssh_key_paste,
            onPick = actions.pickSshKey,
            onPaste = actions.pasteSshKey,
            onEmptyPaste = actions.nothingToPaste,
        )
        val refused = form.refused[FormField.SshKey]
        when {
            refused != null -> FormNote(errorDetails(refused), isProblem = true)
            FormField.SshKey in form.problems -> FormNote(stringResource(R.string.problem_ssh_key), isProblem = true)
        }
        if (key?.hasOwnPassphrase == true) {
            FormSecretField(
                R.string.field_passphrase,
                actions.secrets.sshPassphrase,
                { actions.setSecret(SecretField.SshPassphrase, it) },
                hint = stringResource(R.string.password_new_hint),
            )
        }
    }
}

@Composable
private fun ChosenFile(
    @StringRes label: Int,
    file: DraftFile?,
) {
    ChosenFile(label, file?.name ?: stringResource(R.string.ssh_key_none), file?.detail)
}

@Composable
private fun ChosenFile(
    @StringRes label: Int,
    name: String,
    detail: String? = null,
    @DrawableRes icon: Int = R.drawable.ic_key,
) {
    ListItem(
        modifier = Modifier.clip(MaterialTheme.shapes.medium),
        overlineContent = { Text(stringResource(label)) },
        leadingContent = { Icon(painterResource(icon), contentDescription = null) },
        supportingContent = detail?.let { { Text(it, style = LocalTextStyle.current.forData()) } },
        colors = ListItemDefaults.colors(containerColor = MaterialTheme.colorScheme.surfaceContainer),
    ) { Text(name) }
}

/** A certificate or a key comes as a file, or as text copied from somewhere. */
@Composable
private fun FileButtons(
    @StringRes paste: Int,
    onPick: (uri: String) -> Unit,
    onPaste: (String) -> Unit,
    onEmptyPaste: () -> Unit,
    more: @Composable () -> Unit = {},
) {
    val choose = rememberLauncherForActivityResult(OpenDocument()) { uri -> uri?.let { onPick(it.toString()) } }
    val pasteText = rememberPaste(onPaste, onEmptyPaste)
    FlowRow(
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        OutlinedButton(onClick = { choose.launch(arrayOf("*/*")) }) { Text(stringResource(R.string.file_choose)) }
        OutlinedButton(onClick = pasteText) { Text(stringResource(paste)) }
        more()
    }
}

@Composable
private fun secretHint(form: ConnectionFormUiState.Editing): String =
    stringResource(if (form.isNew) R.string.password_new_hint else R.string.password_saved_hint)

private val TlsModeTag.label: Int
    @StringRes get() =
        when (this) {
            TlsModeTag.DISABLE -> R.string.tls_disable
            TlsModeTag.PREFER -> R.string.tls_prefer
            TlsModeTag.REQUIRE -> R.string.tls_require
            TlsModeTag.VERIFY_CA -> R.string.tls_verify_ca
            TlsModeTag.VERIFY_FULL -> R.string.tls_verify_full
            TlsModeTag.STRICT -> R.string.tls_strict
        }

private val TlsModeTag.note: Int?
    @StringRes get() =
        when (this) {
            TlsModeTag.DISABLE -> R.string.tls_disable_note
            TlsModeTag.PREFER -> R.string.tls_prefer_note
            TlsModeTag.REQUIRE -> R.string.tls_require_note
            TlsModeTag.VERIFY_CA, TlsModeTag.VERIFY_FULL, TlsModeTag.STRICT -> null
        }

private const val PORT_DIGITS = 5
