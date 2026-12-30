package app.tablepro.query

import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.text.input.InputTransformation
import androidx.compose.foundation.text.input.TextFieldBuffer
import androidx.compose.foundation.text.input.insert

/** A new line starts as far in as the one before it. */
@OptIn(ExperimentalFoundationApi::class)
internal object KeepIndent : InputTransformation {
    override fun TextFieldBuffer.transformInput() {
        if (changes.changeCount != 1) return
        val typed = changes.getRange(0)
        if (typed.length != 1 || charAt(typed.start) != '\n') return
        val text = asCharSequence()
        val line = text.subSequence(0, typed.start).let { it.substring(it.lastIndexOf('\n') + 1) }
        val indent = line.takeWhile { it == ' ' || it == '\t' }
        if (indent.isEmpty()) return
        insert(typed.end, indent)
        placeCursorBeforeCharAt(typed.end + indent.length)
    }
}
