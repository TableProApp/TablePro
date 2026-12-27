package app.tablepro.connections.form

import androidx.activity.compose.BackHandler
import androidx.annotation.StringRes
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.relocation.BringIntoViewRequester
import androidx.compose.foundation.relocation.bringIntoViewRequester
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.platform.LocalResources
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.tablepro.R
import app.tablepro.common.ErrorPlaceholder
import app.tablepro.common.LoadingPlaceholder
import app.tablepro.common.Placeholder
import app.tablepro.common.errorDetails
import app.tablepro.common.rememberMessages
import app.tablepro.common.scrollingContent
import app.tablepro.ffi.EndpointInfo
import app.tablepro.model.connections.form.ConnectionFormUiState
import app.tablepro.model.connections.form.ConnectionFormViewModel
import app.tablepro.model.connections.form.DraftDatabase
import app.tablepro.model.connections.form.FormField
import kotlinx.coroutines.launch

/** [onConnect] names whose questions a test asks, before there are any. */
@Composable
fun ConnectionFormScreen(
    onClose: () -> Unit,
    onSave: (ConnectionFormUiState.Saved) -> Unit,
    onConnect: (owner: String) -> Unit,
    viewModel: ConnectionFormViewModel,
) {
    val uiState by viewModel.uiState.collectAsStateWithLifecycle()
    val currentOnSave by rememberUpdatedState(onSave)
    val currentOnConnect by rememberUpdatedState(onConnect)
    LaunchedEffect(uiState) { (uiState as? ConnectionFormUiState.Saved)?.let { currentOnSave(it) } }
    LaunchedEffect(viewModel) { currentOnConnect(viewModel.promptOwner) }

    val messages = rememberMessages()
    val resources = LocalResources.current
    val actions =
        remember(viewModel) {
            FormActions(
                secrets = viewModel.secrets,
                change = viewModel::change,
                setSecret = viewModel::setSecret,
                chooseTlsMode = viewModel::chooseTlsMode,
                pickDatabase = viewModel::pickDatabase,
                makeNewDatabase = viewModel::makeNewDatabase,
                pickCaFile = viewModel::pickCaFile,
                pasteCaFile = viewModel::pasteCaFile,
                removeCaFile = viewModel::removeCaFile,
                pickSshKey = viewModel::pickSshKey,
                pasteSshKey = viewModel::pasteSshKey,
                nothingToPaste = { messages.show(resources.getString(R.string.paste_empty)) },
                test = viewModel::test,
                cancelTest = viewModel::cancelTest,
                forgetHostKey = viewModel::forgetHostKey,
                save = viewModel::save,
                saveFailureShown = viewModel::saveFailureShown,
            )
        }
    ConnectionFormScreen(uiState, actions, onClose, onRetry = viewModel::load, snackbars = messages.host)
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ConnectionFormScreen(
    uiState: ConnectionFormUiState,
    actions: FormActions,
    onClose: () -> Unit,
    onRetry: () -> Unit,
    modifier: Modifier = Modifier,
    snackbars: SnackbarHostState = remember { SnackbarHostState() },
) {
    val form = uiState as? ConnectionFormUiState.Editing
    val anchors = remember { FormAnchors() }
    val scrolling = TopAppBarDefaults.pinnedScrollBehavior()
    val scope = rememberCoroutineScope()
    var asksToDiscard by rememberSaveable { mutableStateOf(false) }

    // Read from the draft and not from the state, which says so a frame later.
    fun showProblem() {
        val first = form?.run { draft.problems(engine).keys.minOrNull() } ?: return
        scope.launch { anchors.show(first) }
    }

    BackHandler(form?.isChanged == true) { asksToDiscard = true }
    Scaffold(
        modifier = modifier.nestedScroll(scrolling.nestedScrollConnection),
        topBar = {
            Column {
                TopAppBar(
                    title = { if (form != null) Text(stringResource(form.title)) },
                    subtitle = { if (form != null) Text(form.engine.displayName) },
                    navigationIcon = {
                        IconButton(onClick = { if (form?.isChanged == true) asksToDiscard = true else onClose() }) {
                            Icon(painterResource(R.drawable.ic_close), stringResource(R.string.close))
                        }
                    },
                    actions = {
                        if (form != null) {
                            Button(
                                onClick = {
                                    actions.save()
                                    showProblem()
                                },
                                modifier = Modifier.padding(end = 8.dp),
                                enabled = !form.isSaving && form.copying == null,
                            ) { Text(stringResource(R.string.form_save)) }
                        }
                    },
                    scrollBehavior = scrolling,
                )
                if (form?.isSaving == true) LinearProgressIndicator(Modifier.fillMaxWidth())
            }
        },
        snackbarHost = { SnackbarHost(snackbars) },
    ) { insets ->
        when (uiState) {
            // A form that was saved is on its way out.
            ConnectionFormUiState.Loading, is ConnectionFormUiState.Saved -> {
                LoadingPlaceholder(stringResource(R.string.loading), Modifier.padding(insets))
            }

            ConnectionFormUiState.Gone -> {
                Placeholder(
                    icon = R.drawable.ic_database,
                    title = stringResource(R.string.form_gone),
                    modifier = Modifier.padding(insets),
                    actionLabel = stringResource(R.string.close),
                    onAction = onClose,
                )
            }

            is ConnectionFormUiState.Failed -> {
                ErrorPlaceholder(
                    stringResource(R.string.form_failed),
                    uiState.error,
                    onRetry,
                    Modifier.padding(insets),
                )
            }

            is ConnectionFormUiState.Editing -> {
                Fields(
                    uiState,
                    actions,
                    anchors,
                    onTest = {
                        actions.test()
                        showProblem()
                    },
                    insets,
                )
            }
        }
    }

    form?.saveFailure?.let { error ->
        AlertDialog(
            onDismissRequest = actions.saveFailureShown,
            icon = { Icon(painterResource(R.drawable.ic_error), contentDescription = null) },
            title = { Text(stringResource(R.string.form_save_failed)) },
            text = { Text(errorDetails(error), Modifier.verticalScroll(rememberScrollState())) },
            confirmButton = {
                TextButton(onClick = actions.saveFailureShown) { Text(stringResource(R.string.close)) }
            },
        )
    }
    if (asksToDiscard) {
        AlertDialog(
            onDismissRequest = { asksToDiscard = false },
            title = { Text(stringResource(R.string.form_discard_title)) },
            text = { Text(stringResource(R.string.form_discard_body)) },
            confirmButton = { TextButton(onClick = onClose) { Text(stringResource(R.string.form_discard)) } },
            dismissButton = {
                TextButton(onClick = { asksToDiscard = false }) { Text(stringResource(R.string.form_keep_editing)) }
            },
        )
    }
}

private val ConnectionFormUiState.Editing.title: Int
    @StringRes get() = if (isNew) R.string.connection_new else R.string.form_edit_title

@Composable
private fun Fields(
    form: ConnectionFormUiState.Editing,
    actions: FormActions,
    anchors: FormAnchors,
    onTest: () -> Unit,
    insets: PaddingValues,
    modifier: Modifier = Modifier,
) {
    val draft = form.draft
    val bottom = Modifier.padding(bottom = insets.calculateBottomPadding())
    Box(modifier.scrollingContent(PaddingValues(top = insets.calculateTopPadding())), Alignment.TopCenter) {
        Column(
            Modifier.widthIn(max = 640.dp).padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(28.dp),
        ) {
            if (form.lostSecrets) LostSecretsNote()
            FormTextField(
                R.string.field_name,
                draft.name,
                { text -> actions.change { it.copy(name = text) } },
                Modifier.anchor(anchors, FormField.Name),
                problem = form.problem(FormField.Name),
                hint =
                    draft.suggestedName.takeIf { it.isNotEmpty() && draft.name.isBlank() }?.let {
                        stringResource(R.string.field_name_suggested, it)
                    },
                keyboard = NameText,
            )
            if (form.engine.endpoint is EndpointInfo.File) {
                DatabaseFileSection(form, actions, anchors)
            } else {
                ServerSection(form, actions, anchors)
                EncryptionSection(form, actions)
                SshSection(form, actions, anchors)
            }
            OptionsSection(form, actions)
            // A database that is made on save has nothing to connect to yet.
            if (draft.file != DraftDatabase.Empty) {
                TestSection(form.test, onTest, actions.cancelTest, actions.forgetHostKey, bottom)
            } else {
                Spacer(bottom)
            }
        }
    }
}

// The form comes back scrolled to where it was, which can be below this.
@Composable
private fun LostSecretsNote() {
    val place = remember { BringIntoViewRequester() }
    var isSeen by rememberSaveable { mutableStateOf(false) }
    LaunchedEffect(Unit) {
        if (!isSeen) place.bringIntoView()
        isSeen = true
    }
    FormNote(
        stringResource(R.string.form_lost_secrets),
        Modifier.bringIntoViewRequester(place),
        icon = R.drawable.ic_warning,
    )
}
