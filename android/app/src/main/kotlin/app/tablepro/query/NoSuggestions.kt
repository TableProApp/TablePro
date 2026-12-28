package app.tablepro.query

import android.text.InputType
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputConnection
import androidx.compose.runtime.Composable
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.platform.InterceptPlatformTextInput
import androidx.compose.ui.platform.PlatformTextInputMethodRequest

/**
 * Asks the keyboard to suggest nothing in [content], which `KeyboardOptions` has no option for. Gboard still ends a word
 * that lacks its last letters. Only the type of a password field stops that, and Vietnamese can't be typed in one.
 */
@OptIn(ExperimentalComposeUiApi::class)
@Composable
internal fun NoSuggestions(content: @Composable () -> Unit) =
    InterceptPlatformTextInput(
        interceptor = { request, next ->
            next.startInputMethod(
                object : PlatformTextInputMethodRequest by request {
                    override fun createInputConnection(outAttributes: EditorInfo): InputConnection =
                        request.createInputConnection(outAttributes).also {
                            outAttributes.inputType =
                                outAttributes.inputType or InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
                        }
                },
            )
        },
        content = content,
    )
