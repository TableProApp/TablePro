package app.tablepro.browse

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.Button
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FlexibleBottomAppBar
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.paneTitle
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import app.tablepro.R
import app.tablepro.common.BarButton
import app.tablepro.common.ErrorNotice
import app.tablepro.common.ErrorPlaceholder
import app.tablepro.common.LoadingPlaceholder
import app.tablepro.common.MenuAction
import app.tablepro.common.MoreMenu
import app.tablepro.common.Notice
import app.tablepro.common.NoticeAction
import app.tablepro.common.PageBar
import app.tablepro.common.Place
import app.tablepro.common.Placeholder
import app.tablepro.common.SelectableContent
import app.tablepro.common.aboveKeyboard
import app.tablepro.common.barScrolling
import app.tablepro.common.forData
import app.tablepro.common.formBarScrolling
import app.tablepro.common.isWindowOnItsSide
import app.tablepro.common.withoutTop
import app.tablepro.ffi.EditLock
import app.tablepro.grid.Copier
import app.tablepro.grid.CopyProblemDialog
import app.tablepro.grid.rememberCopier
import app.tablepro.model.browse.FieldDraft
import app.tablepro.model.browse.FieldValue
import app.tablepro.model.browse.RowField
import app.tablepro.model.browse.RowUiState
import app.tablepro.model.browse.RowViewModel
import app.tablepro.model.browse.SaveStep
import app.tablepro.model.grid.GridCopied

/**
 * [unsaved] hears what would be lost by leaving. [onClose] leaves the page, and [onLook] shows its table without leaving.
 */
@Composable
fun RowScreen(
    tableName: String,
    place: Place,
    unsaved: UnsavedChanges,
    isBeside: Boolean,
    onClose: () -> Unit,
    viewModel: RowViewModel,
    onLook: () -> Unit = {},
) {
    val uiState by viewModel.uiState.collectAsStateWithLifecycle()
    val editing = uiState as? RowUiState.Editing
    SideEffect {
        unsaved.hasChanges = editing?.hasChanges == true
        unsaved.onDiscard = viewModel::discard
    }
    val currentOnClose by rememberUpdatedState(onClose)
    if (uiState == RowUiState.Done) LaunchedEffect(Unit) { currentOnClose() }
    BackHandler(enabled = editing != null) { unsaved.leave(Exit.Form) }

    RowScreen(
        tableName = tableName,
        place = place,
        isBeside = isBeside,
        uiState = uiState,
        actions =
            RowActions(
                onClose = { if (editing == null) onClose() else unsaved.leave(Exit.Form) },
                onRetry = viewModel::retry,
                onPrevious = viewModel::previous,
                onNext = viewModel::next,
                onShowMore = viewModel::showMore,
                onCopy = viewModel::copy,
                onEdit = viewModel::edit,
                onDelete = viewModel::askToDelete,
                form =
                    FormActions(
                        onChange = viewModel::change,
                        onCheck = viewModel::check,
                        onSave = viewModel::save,
                        onCheckAgain = viewModel::checkAgain,
                        onLook = onLook,
                    ),
                save =
                    SaveActions(
                        onConfirm = viewModel::confirmSave,
                        onStop = viewModel::stopSaving,
                        onDismiss = viewModel::dismissStep,
                    ),
                delete =
                    SaveActions(
                        onConfirm = viewModel::confirmDelete,
                        onStop = viewModel::stopSaving,
                        onDismiss = viewModel::dismissStep,
                    ),
            ),
    )
}

/** What a person can do with a row. */
class RowActions(
    val onClose: () -> Unit = {},
    val onRetry: () -> Unit = {},
    val onPrevious: () -> Unit = {},
    val onNext: () -> Unit = {},
    val onShowMore: (column: Int) -> Unit = {},
    val onCopy: suspend (column: Int) -> GridCopied? = { null },
    val onEdit: () -> Unit = {},
    val onDelete: () -> Unit = {},
    val form: FormActions = FormActions(),
    val save: SaveActions = SaveActions({}, {}, {}),
    val delete: SaveActions = SaveActions({}, {}, {}),
)

class FormActions(
    val onChange: (column: Int, FieldDraft?) -> Unit = { _, _ -> },
    val onCheck: (column: Int) -> Unit = {},
    val onSave: () -> Unit = {},
    val onCheckAgain: () -> Unit = {},
    val onLook: () -> Unit = {},
)

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun RowScreen(
    tableName: String,
    place: Place,
    uiState: RowUiState,
    actions: RowActions,
    modifier: Modifier = Modifier,
    isBeside: Boolean = false,
) {
    val isLow = isWindowOnItsSide()
    val scrolling = if (uiState is RowUiState.Editing) formBarScrolling() else barScrolling()
    val viewing = (uiState as? RowUiState.Viewing)?.takeIf { it.hasPrevious || it.hasNext }
    val title = rowTitle(uiState, tableName)
    var wasEditing by remember { mutableStateOf(false) }
    if (uiState is RowUiState.Editing) SideEffect { wasEditing = true }
    Scaffold(
        modifier =
            modifier.nestedScroll(scrolling.nestedScrollConnection).semantics {
                // The form takes the place of the row, which TalkBack can't see.
                if (uiState is RowUiState.Editing) paneTitle = title
            },
        topBar = {
            val editing = uiState as? RowUiState.Editing
            PageBar(
                title = title,
                place = place,
                detail = tableName,
                onBack = actions.onClose,
                closes = isBeside || editing != null,
                scrolling = scrolling,
            ) {
                when (uiState) {
                    is RowUiState.Viewing -> {
                        if (isLow && viewing != null) RowButtons(viewing, actions)
                        ViewingActions(uiState, actions, takesFocus = wasEditing, onFocus = { wasEditing = false })
                    }

                    is RowUiState.Editing -> {
                        val canSave = uiState.hasChanges || uiState.isNew
                        Button(
                            onClick = actions.form.onSave,
                            modifier = Modifier.padding(end = 8.dp),
                            enabled = canSave && uiState.step !is SaveStep.Saving,
                        ) { Text(stringResource(R.string.save)) }
                    }

                    else -> {}
                }
            }
        },
        bottomBar = {
            // At the top they would leave no room for where the row is.
            if (!isLow && viewing != null) {
                FlexibleBottomAppBar(horizontalArrangement = Arrangement.SpaceBetween) { RowButtons(viewing, actions) }
            }
        },
    ) { insets ->
        val whole = Modifier.padding(insets)
        when (uiState) {
            RowUiState.Loading, RowUiState.Done -> {
                LoadingPlaceholder(stringResource(R.string.loading), whole)
            }

            is RowUiState.Failed -> {
                val title = if (uiState.wasSaved) R.string.row_saved_unread else R.string.row_failed
                ErrorPlaceholder(stringResource(title), uiState.error, actions.onRetry, whole)
            }

            is RowUiState.Gone -> {
                Placeholder(
                    icon = R.drawable.ic_table,
                    title = stringResource(R.string.row_gone),
                    modifier = whole,
                    body = stringResource(R.string.row_gone_body),
                    actionLabel = stringResource(R.string.row_go_back),
                    onAction = actions.onClose,
                    more = { Typed(uiState.typed) },
                )
            }

            is RowUiState.Viewing -> {
                Fields(uiState, actions, insets)
            }

            is RowUiState.Editing -> {
                Column(Modifier.fillMaxSize().imePadding()) {
                    Column(Modifier.padding(top = insets.calculateTopPadding())) { FormNotices(uiState, actions) }
                    RowForm(uiState, actions.form, insets.withoutTop().aboveKeyboard())
                }
            }
        }
    }
    if (uiState is RowUiState.Viewing) DeleteDialog(uiState.delete, tableName, actions.delete)
    if (uiState is RowUiState.Editing) {
        when (val step = uiState.step) {
            is SaveStep.Asking -> {
                SaveDialog(step, place.connection, actions.save)
            }

            SaveStep.AskingAgain -> {
                SaveAgainDialog(actions.save)
            }

            SaveStep.Saving -> {
                SavingDialog(stringResource(R.string.row_saving), actions.save.onStop)
            }

            else -> {}
        }
    }
}

@Composable
private fun rowTitle(
    uiState: RowUiState,
    tableName: String,
): String =
    when (uiState) {
        is RowUiState.Viewing -> {
            uiState.number?.let { stringResource(R.string.row_title, it.text()) }
                ?: stringResource(R.string.row_title_alone)
        }

        is RowUiState.Editing -> {
            val number = uiState.number
            when {
                uiState.isNew -> stringResource(R.string.row_new_title)
                number == null -> stringResource(R.string.row_edit)
                else -> stringResource(R.string.row_edit_title, number.text())
            }
        }

        else -> {
            tableName
        }
    }

@Composable
private fun RowButtons(
    uiState: RowUiState.Viewing,
    actions: RowActions,
) {
    BarButton(
        R.drawable.ic_chevron_left,
        stringResource(R.string.row_previous),
        actions.onPrevious,
        enabled = uiState.hasPrevious,
    )
    BarButton(
        R.drawable.ic_chevron_right,
        stringResource(R.string.row_next),
        actions.onNext,
        enabled = uiState.hasNext,
    )
}

@Composable
private fun ViewingActions(
    uiState: RowUiState.Viewing,
    actions: RowActions,
    takesFocus: Boolean,
    onFocus: () -> Unit,
) {
    if (!uiState.isInTable || uiState.lock != null) return
    val focus = remember { FocusRequester() }
    BarButton(R.drawable.ic_edit, stringResource(R.string.row_edit), actions.onEdit, Modifier.focusRequester(focus))
    // The form is gone, and the focus with it.
    val currentOnFocus by rememberUpdatedState(onFocus)
    if (takesFocus) {
        LaunchedEffect(Unit) {
            focus.requestFocus()
            currentOnFocus()
        }
    }
    MoreMenu { close -> MenuAction(stringResource(R.string.row_delete), close, onClick = actions.onDelete) }
}

/** How the last save went, when it did not go through for sure. What was typed is below it. */
@Composable
private fun FormNotices(
    uiState: RowUiState.Editing,
    actions: RowActions,
) {
    val step = uiState.step
    if (uiState.isUnsure) {
        Notice(
            title = stringResource(R.string.save_unknown),
            body = stringResource(if (uiState.isNew) R.string.save_unknown_new_body else R.string.save_unknown_body),
            color = MaterialTheme.colorScheme.errorContainer,
        ) {
            if (uiState.isNew) {
                NoticeAction(stringResource(R.string.save_look), onClick = actions.form.onLook)
            } else {
                NoticeAction(stringResource(R.string.save_check), onClick = actions.form.onCheckAgain)
            }
        }
    }
    if (step == SaveStep.Stopped) {
        Notice(
            body = stringResource(R.string.save_failed),
            color = MaterialTheme.colorScheme.secondaryContainer,
            isShort = true,
        ) {
            NoticeAction(stringResource(R.string.close), onClick = actions.save.onDismiss)
        }
    }
    if (step is SaveStep.Failed) {
        ErrorNotice(stringResource(R.string.save_failed), step.error, onClose = actions.save.onDismiss)
    }
    if (step is SaveStep.NotChecked) {
        ErrorNotice(
            stringResource(R.string.save_check_failed),
            step.error,
            actionLabel = stringResource(R.string.save_check).takeUnless { uiState.isUnsure },
            onAction = actions.form.onCheckAgain,
            onClose = actions.save.onDismiss,
        )
    }
}

/** What was put in the form of a row that is gone, to be taken along. */
@Composable
private fun Typed(fields: Map<String, FieldDraft>) {
    if (fields.isEmpty()) return
    val copier = rememberCopier()
    Column(Modifier.widthIn(max = 480.dp).fillMaxWidth()) {
        Text(
            stringResource(R.string.row_gone_typed),
            Modifier.semantics { heading() },
            style = MaterialTheme.typography.titleSmall,
        )
        fields.forEach { (name, draft) ->
            Row(verticalAlignment = Alignment.CenterVertically) {
                Column(Modifier.weight(1f).padding(vertical = 8.dp).semantics(mergeDescendants = true) {}) {
                    FieldName(name, typeName = "", isKey = false)
                    ValueText(draft.toValue())
                }
                if (draft is FieldDraft.Text) {
                    BarButton(
                        R.drawable.ic_content_copy,
                        stringResource(R.string.row_copy_field, name),
                        onClick = { copier.copyText(draft.text) },
                    )
                }
            }
        }
    }
    CopyProblemDialog(copier)
}

@Composable
private fun FieldDraft.toValue(): FieldValue =
    when (this) {
        FieldDraft.Null -> FieldValue.Null
        is FieldDraft.Text -> FieldValue.Text(text, isCut = false)
        FieldDraft.Default, is FieldDraft.Toggle -> FieldValue.Text(word().orEmpty(), isCut = false)
    }

@Composable
private fun Fields(
    uiState: RowUiState.Viewing,
    actions: RowActions,
    insets: PaddingValues,
    modifier: Modifier = Modifier,
) {
    val copier = rememberCopier()
    LazyColumn(modifier.fillMaxSize(), contentPadding = insets) {
        val lock = uiState.lock
        if (uiState.isInTable && lock != null) item(contentType = "lock") { LockLine(lock) }
        items(uiState.fields, key = RowField::column, contentType = { "field" }) { field ->
            FieldItem(field, copier, actions)
            HorizontalDivider(Modifier.padding(horizontal = 16.dp))
        }
    }
    CopyProblemDialog(copier)
}

@Composable
private fun LockLine(lock: EditLock) =
    Surface(color = MaterialTheme.colorScheme.surfaceContainer) {
        Row(
            Modifier.fillMaxWidth().padding(16.dp),
            horizontalArrangement = Arrangement.spacedBy(16.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(painterResource(R.drawable.ic_lock), contentDescription = null)
            Text(lockReason(lock), style = MaterialTheme.typography.bodyMedium)
        }
    }

@Composable
private fun FieldItem(
    field: RowField,
    copier: Copier,
    actions: RowActions,
) {
    val value = field.value
    Row(Modifier.fillMaxWidth().padding(start = 16.dp, top = 12.dp, end = 4.dp, bottom = 12.dp)) {
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
            // TalkBack reads a name with its value, not one after the other.
            Column(Modifier.semantics(mergeDescendants = true) {}, verticalArrangement = Arrangement.spacedBy(4.dp)) {
                FieldName(field.name, field.typeName, field.isKey)
                ValueText(value)
            }
            if (value is FieldValue.Text && value.isCut) {
                TextButton(onClick = { actions.onShowMore(field.column) }) {
                    Text(stringResource(R.string.row_show_more))
                }
            }
            if (value is FieldValue.Text && value.isLongest) {
                Text(
                    stringResource(R.string.row_longest),
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    style = MaterialTheme.typography.bodySmall,
                )
            }
        }
        if (value is FieldValue.Text) {
            BarButton(
                R.drawable.ic_content_copy,
                stringResource(R.string.row_copy_field, field.name),
                onClick = { copier.copy { actions.onCopy(field.column) } },
            )
        }
    }
}

@Composable
internal fun FieldName(
    name: String,
    typeName: String,
    isKey: Boolean,
    modifier: Modifier = Modifier,
) {
    // The type goes below a name that needs the whole line.
    FlowRow(
        modifier,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        itemVerticalAlignment = Alignment.CenterVertically,
    ) {
        if (isKey) {
            Icon(
                painterResource(R.drawable.ic_key),
                stringResource(R.string.row_key),
                Modifier.size(16.dp),
                tint = MaterialTheme.colorScheme.primary,
            )
        }
        Text(name, style = MaterialTheme.typography.labelLarge)
        if (typeName.isNotEmpty()) {
            Text(
                typeName,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                style = MaterialTheme.typography.labelMedium,
            )
        }
    }
}

@Composable
private fun ValueText(value: FieldValue) {
    val word =
        when (value) {
            FieldValue.Null -> stringResource(R.string.grid_null)
            FieldValue.Unreadable -> stringResource(R.string.row_unreadable)
            is FieldValue.Text -> if (value.text.isEmpty()) stringResource(R.string.row_empty_text) else null
        }
    if (word != null) {
        Text(
            word,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            fontStyle = FontStyle.Italic,
            style = MaterialTheme.typography.bodyLarge,
        )
    } else {
        SelectableContent {
            Text(
                (value as FieldValue.Text).text,
                style = MaterialTheme.typography.bodyLarge.forData(),
            )
        }
    }
}
