package app.tablepro.model.query

private val Space = Regex("\\s+")

/** For a list, where the line breaks and the indentation of a statement only take room. */
internal fun String.toOneLine(): String = take(MAX_CHARS).trim().replace(Space, " ")

private const val MAX_CHARS = 400
