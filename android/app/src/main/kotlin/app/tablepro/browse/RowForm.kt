package app.tablepro.browse

import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.input.TextFieldLineLimits
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.text.input.setTextAndPlaceCursorAtEnd
import androidx.compose.material3.Checkbox
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExposedDropdownMenu
import androidx.compose.material3.ExposedDropdownMenuAnchorType
import androidx.compose.material3.ExposedDropdownMenuBox
import androidx.compose.material3.ExposedDropdownMenuDefaults
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.TextFieldLabelPosition
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusDirection
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.isAltPressed
import androidx.compose.ui.input.key.isCtrlPressed
import androidx.compose.ui.input.key.isMetaPressed
import androidx.compose.ui.input.key.isShiftPressed
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.error
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import app.tablepro.R
import app.tablepro.common.MenuAction
import app.tablepro.common.MoreMenu
import app.tablepro.common.SEPARATOR
import app.tablepro.common.fieldProblem
import app.tablepro.common.hasHardwareKeyboard
import app.tablepro.common.keepInView
import app.tablepro.ffi.ValueKind
import app.tablepro.model.browse.EditField
import app.tablepro.model.browse.FieldDraft
import app.tablepro.model.browse.RowUiState
import kotlinx.coroutines.flow.first

/** Every column as a field. One that cannot be changed is there to be read, with the reason under it. */
@Composable
internal fun RowForm(
    uiState: RowUiState.Editing,
    actions: FormActions,
    insets: PaddingValues,
    modifier: Modifier = Modifier,
) {
    val list = rememberLazyListState()
    val first = uiState.fields.indexOfFirst { it.lock == null }
    val focus = remember { FocusRequester() }
    var wasOpened by rememberSaveable { mutableStateOf(false) }
    // The button that opened the form is gone, and the focus with it.
    val isOpening = remember { !wasOpened }
    LaunchedEffect(Unit) {
        if (isOpening && first >= 0) {
            val shown = snapshotFlow { list.layoutInfo.visibleItemsInfo }.first { it.isNotEmpty() }
            if (shown.none { it.index == first }) list.scrollToItem(first)
            focus.requestFocus()
        }
        wasOpened = true
    }
    LazyColumn(modifier.fillMaxSize(), list, contentPadding = insets) {
        itemsIndexed(uiState.fields, key = { _, field -> field.column }) { index, field ->
            val isFirst = isOpening && index == first
            FieldEditor(
                field,
                onChange = { actions.onChange(field.column, it) },
                onCheck = { actions.onCheck(field.column) },
                Modifier
                    .padding(horizontal = 16.dp, vertical = 8.dp)
                    .then(if (isFirst) Modifier.focusRequester(focus) else Modifier),
                opensKeyboard = !isFirst,
            )
        }
    }
}

@Composable
private fun FieldEditor(
    field: EditField,
    onChange: (FieldDraft?) -> Unit,
    onCheck: () -> Unit,
    modifier: Modifier = Modifier,
    opensKeyboard: Boolean = true,
) {
    val choices = field.choices()
    when {
        field.lock != null -> LockedField(field, modifier)
        choices.isEmpty() -> TypedField(field, onChange, onCheck, modifier, opensKeyboard)
        else -> ChosenField(field, choices, onChange, modifier)
    }
}

@Composable
private fun LockedField(
    field: EditField,
    modifier: Modifier = Modifier,
) {
    val text = (field.current as? FieldDraft.Text)?.text ?: field.current.word().orEmpty()
    OutlinedTextField(
        value = text,
        onValueChange = {},
        modifier = modifier.fillMaxWidth(),
        readOnly = true,
        enabled = false,
        label = { Label(field) },
        supportingText = { field.lock?.let { Text(stringResource(it.reason)) } },
        // The reason is there to be read, whatever the field is.
        colors =
            OutlinedTextFieldDefaults
                .colors(disabledSupportingTextColor = MaterialTheme.colorScheme.onSurfaceVariant),
        maxLines = LINES,
    )
}

/** Without [opensKeyboard] the field has the focus and waits for a tap, until somebody has been to another one. */
@Composable
private fun TypedField(
    field: EditField,
    onChange: (FieldDraft?) -> Unit,
    onCheck: () -> Unit,
    modifier: Modifier = Modifier,
    opensKeyboard: Boolean = true,
) {
    val currentOnChange by rememberUpdatedState(onChange)
    val typed = remember(field.column) { TypedText(field.current.text()) { currentOnChange(it) } }
    LaunchedEffect(typed) { snapshotFlow { typed.state.text.toString() }.collect(typed::onType) }
    var hadFocus by remember { mutableStateOf(false) }
    var isQuiet by remember { mutableStateOf(!opensKeyboard) }
    val keyboard =
        if (isQuiet && !hasHardwareKeyboard()) field.keyboard().copy(showKeyboardOnFocus = false) else field.keyboard()
    val word = field.word()
    OutlinedTextField(
        state = typed.state,
        modifier =
            modifier
                .keepInView()
                .fillMaxWidth()
                .onFocusChanged {
                    if (hadFocus && !it.isFocused) {
                        onCheck()
                        isQuiet = false
                    }
                    hadFocus = it.isFocused
                }.leaveOnTab()
                .semantics {
                    // The field's own answer to TalkBack's double tap opens nothing before the first tap of a finger.
                    if (isQuiet) onClick { true.also { isQuiet = false } }
                }.withProblem(field),
        textStyle = LocalTextStyle.current.copy(fontFamily = FontFamily.Monospace),
        labelPosition = TextFieldLabelPosition.Cutout(isAlwaysMinimized = true),
        label = { Label(field) },
        placeholder = word?.let { { Text(it) } },
        trailingIcon = { FieldMenu(field) { typed.replace(it, shown = it ?: field.start) } },
        supportingText = field.supporting(),
        isError = field.problem != null,
        keyboardOptions = keyboard,
        lineLimits =
            if (field.isLong()) {
                TextFieldLineLimits.MultiLine(maxHeightInLines = LINES)
            } else {
                TextFieldLineLimits.SingleLine
            },
    )
}

/** A field of more than one line would take Tab for its text. In a form it goes to the next field, as from any other. */
@Composable
private fun Modifier.leaveOnTab(): Modifier {
    val focus = LocalFocusManager.current
    return onPreviewKeyEvent {
        val isTab = it.key == Key.Tab && !it.isCtrlPressed && !it.isAltPressed && !it.isMetaPressed
        if (isTab && it.type == KeyEventType.KeyDown) {
            focus.moveFocus(if (it.isShiftPressed) FocusDirection.Previous else FocusDirection.Next)
        }
        isTab
    }
}

/** What is in the field, and the way back to the model, which must not hear its own answer as typing. */
@Stable
private class TypedText(
    initial: String,
    private val onChange: (FieldDraft?) -> Unit,
) {
    val state = TextFieldState(initial)
    private var known = initial

    fun onType(text: String) {
        if (text == known) return
        known = text
        onChange(FieldDraft.Text(text))
    }

    /** [draft] is null to go back to what is in the database, which is [shown] then. */
    fun replace(
        draft: FieldDraft?,
        shown: FieldDraft,
    ) {
        val text = shown.text()
        known = text
        state.setTextAndPlaceCursorAtEnd(text)
        onChange(draft)
    }
}

/** One of a few values, or any number of them. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun ChosenField(
    field: EditField,
    choices: List<Choice>,
    onChange: (FieldDraft?) -> Unit,
    modifier: Modifier = Modifier,
) {
    var isOpen by remember { mutableStateOf(false) }
    val current = field.current
    ExposedDropdownMenuBox(expanded = isOpen, onExpandedChange = { isOpen = it }, modifier) {
        OutlinedTextField(
            value = (current as? FieldDraft.Text)?.text ?: field.word().orEmpty(),
            onValueChange = {},
            modifier =
                Modifier
                    .fillMaxWidth()
                    .menuAnchor(ExposedDropdownMenuAnchorType.PrimaryNotEditable)
                    .withProblem(field),
            readOnly = true,
            label = { Label(field) },
            trailingIcon = { ExposedDropdownMenuDefaults.TrailingIcon(isOpen) },
            supportingText = field.supporting(),
            isError = field.problem != null,
            singleLine = true,
        )
        ExposedDropdownMenu(expanded = isOpen, onDismissRequest = { isOpen = false }) {
            choices.forEach { choice ->
                DropdownMenuItem(
                    text = { Text(choice.label) },
                    onClick = {
                        if (!choice.staysOpen) isOpen = false
                        onChange(choice.draft)
                    },
                    leadingIcon =
                        choice.isPicked?.let { isPicked -> { Checkbox(isPicked, onCheckedChange = null) } },
                )
            }
        }
    }
}

private class Choice(
    val label: String,
    val draft: FieldDraft?,
    /** Null where only one can be picked. */
    val isPicked: Boolean? = null,
    val staysOpen: Boolean = false,
)

/** What a column that allows only a few values allows. Empty for any other. */
@Composable
private fun EditField.choices(): List<Choice> {
    val values =
        when {
            kind == ValueKind.BOOL -> {
                listOf(
                    Choice(stringResource(R.string.row_true), FieldDraft.Toggle(true)),
                    Choice(stringResource(R.string.row_false), FieldDraft.Toggle(false)),
                )
            }

            labels.isEmpty() -> {
                return emptyList()
            }

            takesMany -> {
                val picked =
                    (current as? FieldDraft.Text)
                        ?.text
                        .orEmpty()
                        .split(',')
                        .filter(String::isNotEmpty)
                labels.map { label ->
                    val isPicked = label in picked
                    val next = labels.filter { if (it == label) !isPicked else it in picked }
                    Choice(label, FieldDraft.Text(next.joinToString(",")), isPicked, staysOpen = true)
                }
            }

            else -> {
                labels.map { Choice(it, FieldDraft.Text(it)) }
            }
        }
    val others =
        listOfNotNull(
            Choice(stringResource(R.string.grid_null), FieldDraft.Null).takeIf { takesNull },
            Choice(stringResource(R.string.row_default), FieldDraft.Default).takeIf { takesDefault },
            Choice(stringResource(R.string.row_undo), null).takeIf { draft != null },
        )
    return values + others
}

@Composable
private fun Label(field: EditField) =
    Text(listOf(field.name, field.typeName).filter(String::isNotEmpty).joinToString(SEPARATOR))

@Composable
private fun EditField.supporting(): (@Composable () -> Unit)? {
    val text =
        when {
            problem != null -> fieldProblem(problem.orEmpty())
            wasDropped -> stringResource(R.string.row_dropped)
            draft != null -> stringResource(R.string.row_changed)
            else -> null
        }
    return text?.let { { Text(it) } }
}

@Composable
private fun Modifier.withProblem(field: EditField): Modifier {
    val problem = field.problem?.let { fieldProblem(it) } ?: return this
    return semantics { error(problem) }
}

/** What stands for a value that is not text. */
@Composable
internal fun FieldDraft.word(): String? =
    when (this) {
        FieldDraft.Null -> stringResource(R.string.grid_null)
        FieldDraft.Default -> stringResource(R.string.row_default)
        is FieldDraft.Toggle -> stringResource(if (value) R.string.row_true else R.string.row_false)
        is FieldDraft.Text -> if (text.isEmpty()) stringResource(R.string.row_empty_text) else null
    }

/** An empty field is NULL where the column has no empty value, as the core reads it. */
@Composable
private fun EditField.word(): String? {
    val isEmpty = current == FieldDraft.Text("")
    return when {
        isRequired && draft == null -> stringResource(R.string.row_required)
        !isEmpty || takesEmpty -> current.word()
        takesNull -> FieldDraft.Null.word()
        else -> null
    }
}

private fun FieldDraft.text() = (this as? FieldDraft.Text)?.text.orEmpty()

/** Text and JSON may go over lines. Everything else fits one. */
private fun EditField.isLong() =
    kind in LONG_KINDS || (current as? FieldDraft.Text)?.text.orEmpty().let { it.length > SHORT || '\n' in it }

private fun EditField.keyboard(): KeyboardOptions {
    val type =
        when (kind) {
            ValueKind.INTEGER, ValueKind.UNSIGNED_INTEGER, ValueKind.WIDE_INTEGER -> KeyboardType.Number
            ValueKind.FLOAT, ValueKind.DECIMAL -> KeyboardType.Decimal
            ValueKind.UUID, ValueKind.BYTES, ValueKind.BITS, ValueKind.NETWORK -> KeyboardType.Ascii
            else -> KeyboardType.Text
        }
    return KeyboardOptions(
        capitalization = KeyboardCapitalization.None,
        autoCorrectEnabled = false,
        keyboardType = type,
        imeAction = if (isLong()) ImeAction.Default else ImeAction.Next,
    )
}

private val LONG_KINDS = setOf(ValueKind.TEXT, ValueKind.JSON, ValueKind.XML, ValueKind.ARRAY, ValueKind.OTHER)
private const val SHORT = 60
private const val LINES = 8

/** What typing cannot say. */
@Composable
private fun FieldMenu(
    field: EditField,
    onPick: (FieldDraft?) -> Unit,
) {
    val hasDraft = field.draft != null
    if (!field.takesNull && !field.takesEmpty && !field.takesDefault && !hasDraft) return
    MoreMenu(label = stringResource(R.string.options_for, field.name)) { close ->
        if (field.takesNull && field.current != FieldDraft.Null) {
            MenuAction(stringResource(R.string.row_set_null), close) { onPick(FieldDraft.Null) }
        }
        if (field.takesEmpty && field.current != FieldDraft.Text("")) {
            MenuAction(stringResource(R.string.row_set_empty), close) { onPick(FieldDraft.Text("")) }
        }
        if (field.takesDefault && field.current != FieldDraft.Default) {
            MenuAction(stringResource(R.string.row_set_default), close) { onPick(FieldDraft.Default) }
        }
        if (hasDraft) MenuAction(stringResource(R.string.row_undo), close) { onPick(null) }
    }
}
