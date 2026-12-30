package app.tablepro.connections.form

import androidx.annotation.DrawableRes
import androidx.annotation.StringRes
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.input.InputTransformation
import androidx.compose.foundation.text.input.TextFieldLineLimits
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.text.input.TextObfuscationMode
import androidx.compose.foundation.text.input.rememberTextFieldState
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExposedDropdownMenu
import androidx.compose.material3.ExposedDropdownMenuAnchorType
import androidx.compose.material3.ExposedDropdownMenuBox
import androidx.compose.material3.ExposedDropdownMenuDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedSecureTextField
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import app.tablepro.R
import app.tablepro.common.keepInView
import kotlinx.coroutines.flow.drop

@Composable
fun FormSection(
    @StringRes title: Int,
    modifier: Modifier = Modifier,
    content: @Composable () -> Unit,
) {
    Column(modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Text(
            stringResource(title),
            Modifier.semantics { heading() },
            color = MaterialTheme.colorScheme.primary,
            style = MaterialTheme.typography.titleSmall,
        )
        content()
    }
}

/** One line of text. [text] is where it starts: from then on the field has the text, and says each change. */
@Composable
fun FormTextField(
    @StringRes label: Int,
    text: String,
    onTextChange: (String) -> Unit,
    modifier: Modifier = Modifier,
    problem: String? = null,
    hint: String? = null,
    keyboard: KeyboardOptions = PlainText,
    transformation: InputTransformation? = null,
) {
    val field = rememberTextFieldState(text)
    OnTextChange(field, onTextChange)
    OutlinedTextField(
        state = field,
        modifier = modifier.keepInView().fillMaxWidth(),
        label = { Text(stringResource(label)) },
        supportingText = supportingText(problem ?: hint),
        isError = problem != null,
        inputTransformation = transformation,
        keyboardOptions = keyboard,
        lineLimits = TextFieldLineLimits.SingleLine,
    )
}

/** A password. The field has no saved state, which would go to disk. */
@Composable
fun FormSecretField(
    @StringRes label: Int,
    text: String,
    onTextChange: (String) -> Unit,
    modifier: Modifier = Modifier,
    problem: String? = null,
    hint: String? = null,
) {
    val field = remember { TextFieldState(text) }
    var isShown by remember { mutableStateOf(false) }
    OnTextChange(field, onTextChange)
    OutlinedSecureTextField(
        state = field,
        modifier = modifier.keepInView().fillMaxWidth(),
        label = { Text(stringResource(label)) },
        trailingIcon = {
            IconButton(onClick = { isShown = !isShown }) {
                Icon(
                    painterResource(if (isShown) R.drawable.ic_visibility_off else R.drawable.ic_visibility),
                    stringResource(if (isShown) R.string.password_hide else R.string.password_show),
                )
            }
        },
        supportingText = supportingText(problem ?: hint),
        isError = problem != null,
        textObfuscationMode = if (isShown) TextObfuscationMode.Visible else TextObfuscationMode.System,
        keyboardOptions = PlainText.copy(keyboardType = KeyboardType.Password),
    )
}

@Composable
private fun OnTextChange(
    field: TextFieldState,
    onTextChange: (String) -> Unit,
) {
    val currentOnTextChange by rememberUpdatedState(onTextChange)
    // The first value is the one it was given. Saying it back would end a test when the screen turns.
    LaunchedEffect(field) { snapshotFlow { field.text.toString() }.drop(1).collect { currentOnTextChange(it) } }
}

private fun supportingText(text: String?): (@Composable () -> Unit)? = text?.let { { Text(it) } }

/** One of a few [options]. [label] names one, and [hint] says what the chosen one means. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun <T> FormChoice(
    @StringRes title: Int,
    options: List<T>,
    chosen: T,
    onChoose: (T) -> Unit,
    label: @Composable (T) -> String,
    modifier: Modifier = Modifier,
    hint: String? = null,
    icon: (@Composable (T) -> Unit)? = null,
) {
    var isOpen by remember { mutableStateOf(false) }
    ExposedDropdownMenuBox(isOpen, onExpandedChange = { isOpen = it }, modifier.fillMaxWidth()) {
        OutlinedTextField(
            value = label(chosen),
            onValueChange = {},
            modifier = Modifier.fillMaxWidth().menuAnchor(ExposedDropdownMenuAnchorType.PrimaryNotEditable),
            readOnly = true,
            label = { Text(stringResource(title)) },
            leadingIcon = icon?.let { { it(chosen) } },
            trailingIcon = { ExposedDropdownMenuDefaults.TrailingIcon(isOpen) },
            supportingText = supportingText(hint),
            singleLine = true,
        )
        ExposedDropdownMenu(isOpen, onDismissRequest = { isOpen = false }) {
            options.forEach { option ->
                DropdownMenuItem(
                    text = { Text(label(option)) },
                    onClick = {
                        isOpen = false
                        onChoose(option)
                    },
                    leadingIcon = icon?.let { { it(option) } },
                    trailingIcon =
                        if (option == chosen) {
                            { Icon(painterResource(R.drawable.ic_check), contentDescription = null) }
                        } else {
                            null
                        },
                    contentPadding = ExposedDropdownMenuDefaults.ItemContentPadding,
                )
            }
        }
    }
}

/** Something to know about what is above it, read aloud when it appears. */
@Composable
fun FormNote(
    text: String,
    modifier: Modifier = Modifier,
    isProblem: Boolean = false,
    @DrawableRes icon: Int? = if (isProblem) R.drawable.ic_error else null,
) {
    val color = if (isProblem) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurfaceVariant
    Row(
        modifier.fillMaxWidth().semantics(mergeDescendants = true) { liveRegion = LiveRegionMode.Polite },
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalAlignment = Alignment.Top,
    ) {
        if (icon != null) Icon(painterResource(icon), contentDescription = null, Modifier.size(20.dp), tint = color)
        Text(text, Modifier.padding(top = 1.dp), color, style = MaterialTheme.typography.bodyMedium)
    }
}

// Autocorrect changes names it does not know, and a host or a user is one of those.
internal val PlainText =
    KeyboardOptions(
        capitalization = KeyboardCapitalization.None,
        autoCorrectEnabled = false,
        keyboardType = KeyboardType.Text,
        imeAction = ImeAction.Next,
    )
internal val HostText = PlainText.copy(keyboardType = KeyboardType.Uri)
internal val PortText = PlainText.copy(keyboardType = KeyboardType.Number)
internal val NameText = PlainText.copy(capitalization = KeyboardCapitalization.Sentences)
