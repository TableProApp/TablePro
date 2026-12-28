package app.tablepro.model.grid

import app.tablepro.interop.TableProException

/** What goes to the clipboard, or why it cannot. */
public sealed interface GridCopied {
    public data class Text(
        public val text: String,
    ) : GridCopied

    /** More than Android passes from one app to another. */
    public data object TooLarge : GridCopied

    public data class Failed(
        public val error: TableProException,
    ) : GridCopied
}

/** Two bytes each. A transaction between apps carries 1 MB, and others use the same room. */
private const val MAX_COPIED_CHARS = 250_000

internal inline fun copied(text: () -> String): GridCopied =
    try {
        text().let { if (it.length > MAX_COPIED_CHARS) GridCopied.TooLarge else GridCopied.Text(it) }
    } catch (error: TableProException) {
        GridCopied.Failed(error)
    }
