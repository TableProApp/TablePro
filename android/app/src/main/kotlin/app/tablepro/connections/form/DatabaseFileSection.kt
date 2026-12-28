package app.tablepro.connections.form

import android.text.format.Formatter
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts.OpenDocument
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.material3.Icon
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.ListItem
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import app.tablepro.R
import app.tablepro.common.errorDetails
import app.tablepro.ffi.EndpointInfo
import app.tablepro.model.connections.form.ConnectionFormUiState
import app.tablepro.model.connections.form.DraftDatabase
import app.tablepro.model.connections.form.FormField
import app.tablepro.model.connections.form.SecretField

/** The database file of an engine that has no server. It stays the connection's file once the connection is saved. */
@Composable
fun DatabaseFileSection(
    form: ConnectionFormUiState.Editing,
    actions: FormActions,
    anchors: FormAnchors,
    modifier: Modifier = Modifier,
) {
    val file = form.draft.file
    val choose =
        rememberLauncherForActivityResult(OpenDocument()) { uri ->
            if (uri != null) actions.pickDatabase(uri.toString())
        }
    FormSection(R.string.section_file, modifier.anchor(anchors, FormField.File)) {
        if (file != null) ChosenDatabase(file)
        if (form.isNew) {
            FlowRow(
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                // Most apps give a database no type of its own, so a filter would hide it.
                OutlinedButton(onClick = { choose.launch(arrayOf("*/*")) }) {
                    Text(stringResource(if (file == null) R.string.file_choose else R.string.file_choose_other))
                }
                if (file != DraftDatabase.Empty) {
                    OutlinedButton(onClick = actions.makeNewDatabase) { Text(stringResource(R.string.file_new)) }
                }
            }
        }
        if (form.copying == FormField.File) {
            FormNote(stringResource(R.string.file_copying))
            LinearProgressIndicator(Modifier.fillMaxWidth())
        }
        val refused = form.refused[FormField.File]
        when {
            refused != null -> FormNote(errorDetails(refused), isProblem = true)
            FormField.File in form.problems -> FormNote(stringResource(R.string.problem_file), isProblem = true)
        }
        if (file is DraftDatabase.Picked) PickedNotes(file)
        if (form.asksForFileKey) {
            FormSecretField(
                R.string.field_file_key,
                actions.secrets.database,
                { actions.setSecret(SecretField.Database, it) },
                problem = form.refused[FormField.FileKey]?.let { errorDetails(it) },
                hint = if (form.isNew) null else stringResource(R.string.password_saved_hint),
            )
        }
    }
}

private val ConnectionFormUiState.Editing.asksForFileKey: Boolean
    get() {
        val opensEncrypted = (engine.endpoint as? EndpointInfo.File)?.opensEncryptedFiles == true
        return when (val file = draft.file) {
            is DraftDatabase.Picked -> opensEncrypted && file.needsKey
            is DraftDatabase.Saved -> opensEncrypted
            else -> false
        }
    }

@Composable
private fun ChosenDatabase(file: DraftDatabase) {
    val name =
        when (file) {
            is DraftDatabase.Picked -> file.name
            is DraftDatabase.Saved -> file.name
            DraftDatabase.Empty -> stringResource(R.string.file_new)
        }
    val about =
        when (file) {
            is DraftDatabase.Picked -> Formatter.formatShortFileSize(LocalContext.current, file.sizeBytes)
            is DraftDatabase.Saved -> null
            DraftDatabase.Empty -> stringResource(R.string.file_new_note)
        }
    ListItem(
        modifier = Modifier.clip(MaterialTheme.shapes.medium),
        leadingContent = { Icon(painterResource(R.drawable.ic_database), contentDescription = null) },
        supportingContent = about?.let { { Text(it) } },
        colors = ListItemDefaults.colors(containerColor = MaterialTheme.colorScheme.surfaceContainer),
    ) { Text(name) }
}

@Composable
private fun PickedNotes(file: DraftDatabase.Picked) {
    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        val copy = if (file.isWritable) R.string.file_copy_note else R.string.file_copy_note_read_only
        FormNote(stringResource(copy))
        if (file.hasLog) FormNote(stringResource(R.string.file_log_note), icon = R.drawable.ic_warning)
        if (file.needsKey) FormNote(stringResource(R.string.file_locked_note), icon = R.drawable.ic_lock)
    }
}
