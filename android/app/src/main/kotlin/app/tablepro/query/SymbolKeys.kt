package app.tablepro.query

import android.content.res.Configuration
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import app.tablepro.R
import app.tablepro.common.BarButton

/** What SQL needs often and a phone's keyboard hides behind another page of keys. */
private enum class SymbolKey(
    val symbol: String,
    val label: Int,
) {
    Tab("\t", R.string.query_key_tab),

    // The keyboard for an address has a slash in its place: SqlField.
    Comma(",", R.string.query_key_comma),
    Quote("'", R.string.query_key_quote),
    DoubleQuote("\"", R.string.query_key_double_quote),
    Open("(", R.string.query_key_open),
    Close(")", R.string.query_key_close),
    Star("*", R.string.query_key_star),
    Equals("=", R.string.query_key_equals),
    Semicolon(";", R.string.query_key_semicolon),
}

/** One row above the keyboard. It scrolls when it is too narrow for all of them. */
@Composable
internal fun EditKeys(
    field: TextFieldState,
    hasSymbols: Boolean,
    modifier: Modifier = Modifier,
) = Row(modifier.horizontalScroll(rememberScrollState())) {
    if (hasSymbols) {
        SymbolKey.entries.forEach { key ->
            val label = stringResource(key.label)
            TextButton(
                onClick = { field.type(key.symbol) },
                modifier =
                    Modifier.widthIn(min = 48.dp).semantics {
                        if (key != SymbolKey.Tab) contentDescription = label
                    },
                contentPadding = PaddingValues(horizontal = 12.dp),
                colors = ButtonDefaults.textButtonColors(contentColor = LocalContentColor.current),
            ) {
                if (key == SymbolKey.Tab) {
                    Text(label)
                } else {
                    Text(
                        key.symbol,
                        Modifier.clearAndSetSemantics {},
                        fontFamily = FontFamily.Monospace,
                        style = MaterialTheme.typography.titleMedium,
                    )
                }
            }
        }
    }
    val undo = field.undoState
    BarButton(R.drawable.ic_undo, stringResource(R.string.undo), undo::undo, enabled = undo.canUndo)
    BarButton(R.drawable.ic_redo, stringResource(R.string.query_redo), undo::redo, enabled = undo.canRedo)
}

/** In place of the selection, as a key would. */
internal fun TextFieldState.type(symbol: String) =
    edit {
        val start = selection.min
        replace(start, selection.max, symbol)
        placeCursorBeforeCharAt(start + symbol.length)
    }

/** A hardware keyboard has these keys itself. */
@Composable
internal fun hasHardwareKeyboard(): Boolean =
    LocalConfiguration.current.hardKeyboardHidden == Configuration.HARDKEYBOARDHIDDEN_NO
