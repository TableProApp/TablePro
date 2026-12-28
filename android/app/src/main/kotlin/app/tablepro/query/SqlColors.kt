package app.tablepro.query

import androidx.compose.foundation.text.input.OutputTransformation
import androidx.compose.foundation.text.input.TextFieldBuffer
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.SpanStyle
import app.tablepro.interop.SyntaxKind
import app.tablepro.interop.SyntaxTokens

/** The same on every phone, whatever its wallpaper. The text says the same without them. */
@Immutable
internal class SqlPalette(
    val keyword: Color,
    val text: Color,
    val quoted: Color,
    val number: Color,
    val comment: Color,
) {
    fun color(kind: SyntaxKind): Color? =
        when (kind) {
            SyntaxKind.Keyword -> keyword
            SyntaxKind.Text -> text
            SyntaxKind.QuotedIdentifier -> quoted
            SyntaxKind.Number -> number
            SyntaxKind.Comment -> comment
            SyntaxKind.Identifier, SyntaxKind.Operator, SyntaxKind.Punctuation -> null
        }
}

internal val LightSql =
    SqlPalette(
        keyword = Color(0xFF0B57B0),
        text = Color(0xFF1C6B33),
        quoted = Color(0xFF00677A),
        number = Color(0xFF8A4600),
        comment = Color(0xFF666666),
    )

internal val DarkSql =
    SqlPalette(
        keyword = Color(0xFF9CC2FF),
        text = Color(0xFF92D69C),
        quoted = Color(0xFF82D3E4),
        number = Color(0xFFF5BA7A),
        comment = Color(0xFFA6A6A6),
    )

/**
 * Colors what the field shows and never the text it holds, so the keyboard does not notice. Between an edit and the
 * next [paint] the colors move along with the text.
 */
@Stable
internal class SqlColors(
    private val palette: SqlPalette,
) : OutputTransformation {
    private var painted by mutableStateOf<Painted?>(null)

    fun paint(
        text: CharSequence,
        tokens: SyntaxTokens?,
    ) {
        painted = tokens?.let { Painted(text, it) }
    }

    override fun TextFieldBuffer.transformOutput() {
        val painted = painted ?: return
        if (length > MAX_COLORED) return
        val edit = Edit.between(painted.text, asCharSequence())
        val tokens = painted.tokens
        for (index in 0 until tokens.size) {
            val color = palette.color(tokens.kind(index)) ?: continue
            val start = edit.startOf(tokens.start(index))
            val end = edit.endOf(tokens.end(index))
            if (start < end) addStyle(SpanStyle(color = color), start, end)
        }
    }

    private class Painted(
        val text: CharSequence,
        val tokens: SyntaxTokens,
    )

    companion object {
        /** A longer text stays in one color, since every key press lays all of it out again. */
        const val MAX_COLORED = 10_000
    }
}

/** The one place where two texts differ. Everything after it moved by [by]. */
internal class Edit(
    private val start: Int,
    private val end: Int,
    private val by: Int,
) {
    /** Where something that began at [place] begins now. */
    fun startOf(place: Int): Int =
        when {
            place < start -> place
            place < end -> end + by
            else -> place + by
        }

    /** Where something that ended at [place] ends now. What is typed at its end belongs to it until the core says. */
    fun endOf(place: Int): Int =
        when {
            place < start -> place
            place < end -> start
            else -> place + by
        }

    companion object {
        fun between(
            before: CharSequence,
            after: CharSequence,
        ): Edit {
            val shorter = minOf(before.length, after.length)
            var start = 0
            while (start < shorter && before[start] == after[start]) start++
            var tail = 0
            while (tail < shorter - start && before[before.lastIndex - tail] == after[after.lastIndex - tail]) tail++
            return Edit(start, end = before.length - tail, by = after.length - before.length)
        }
    }
}
