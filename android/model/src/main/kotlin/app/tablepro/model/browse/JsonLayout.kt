package app.tablepro.model.browse

/**
 * Puts a JSON [text] on lines of its own without reading its values, so a long number or a key given twice stays as
 * the server sent it. Text that is not JSON comes out readable but not right, which is no worse than one line.
 */
internal fun layOutJson(text: String): String =
    buildString(text.length * 2) {
        var depth = 0
        var isInString = false
        var isEscaped = false

        fun newLine() {
            append('\n')
            repeat(depth) { append("  ") }
        }
        text.forEachIndexed { index, char ->
            when {
                isInString -> {
                    append(char)
                    if (!isEscaped && char == '"') isInString = false
                    isEscaped = char == '\\' && !isEscaped
                }

                char == '"' -> {
                    append(char)
                    isInString = true
                }

                char == '{' || char == '[' -> {
                    append(char)
                    depth += 1
                    if (text.nextMark(index) != char.closing) newLine()
                }

                char == '}' || char == ']' -> {
                    depth = (depth - 1).coerceAtLeast(0)
                    if (text.previousMark(index)?.closing != char) newLine()
                    append(char)
                }

                char == ',' -> {
                    append(char)
                    newLine()
                }

                char == ':' -> {
                    append(": ")
                }

                !char.isWhitespace() -> {
                    append(char)
                }
            }
        }
    }

private val Char.closing: Char?
    get() =
        when (this) {
            '{' -> '}'
            '[' -> ']'
            else -> null
        }

private fun String.nextMark(index: Int) = (index + 1..lastIndex).firstOrNull { !this[it].isWhitespace() }?.let(::get)

private fun String.previousMark(index: Int) = (index - 1 downTo 0).firstOrNull { !this[it].isWhitespace() }?.let(::get)
