package app.tablepro.model.browse

import androidx.lifecycle.SavedStateHandle

/**
 * Keeps what was typed in a row's form, also while the system kills the app behind another one. Everything the system
 * keeps for an app goes through one small transaction, so a longer text is not kept there, only the fields around it.
 */
internal class SavedDrafts(
    private val state: SavedStateHandle,
) {
    // By name, since the table may have other columns when it is read again.
    private var typed: Map<String, FieldDraft>? = null

    /** What there is, by the name of its column. */
    val all: Map<String, FieldDraft> get() = typed ?: saved()

    fun keep(fields: List<EditField>) {
        val typed = fields.mapNotNull { field -> field.draft?.let { field.name to it } }
        this.typed = typed.toMap()
        var room = MAX_CHARS
        val kept = LinkedHashMap<String, String>()
        val dropped = ArrayList<String>()
        for ((name, draft) in typed) {
            val text = draft.encoded()
            if (text.length > room) {
                dropped += name
            } else {
                room -= text.length
                kept[name] = text
            }
        }
        state[NAMES] = ArrayList(kept.keys)
        state[DRAFTS] = ArrayList(kept.values)
        state[DROPPED] = dropped
    }

    fun restore(fields: List<EditField>): List<EditField> {
        val drafts = all
        val dropped = if (typed == null) state.get<ArrayList<String>>(DROPPED).orEmpty() else emptyList()
        return fields.map { field ->
            val draft = drafts[field.name]
            when {
                field.lock != null -> field
                draft != null && draft != field.start -> field.copy(draft = draft)
                else -> field.copy(wasDropped = field.name in dropped)
            }
        }
    }

    fun clear() {
        typed = null
        listOf(NAMES, DRAFTS, DROPPED).forEach { state.remove<ArrayList<String>>(it) }
    }

    private fun saved(): Map<String, FieldDraft> {
        val names = state.get<ArrayList<String>>(NAMES).orEmpty()
        val drafts = state.get<ArrayList<String>>(DRAFTS).orEmpty()
        return names.zip(drafts).mapNotNull { (name, text) -> text.decoded()?.let { name to it } }.toMap()
    }

    private fun FieldDraft.encoded() =
        when (this) {
            is FieldDraft.Text -> "t$text"
            is FieldDraft.Toggle -> if (value) "1" else "0"
            FieldDraft.Null -> "n"
            FieldDraft.Default -> "d"
        }

    private fun String.decoded(): FieldDraft? =
        when (firstOrNull()) {
            't' -> FieldDraft.Text(drop(1))
            '1' -> FieldDraft.Toggle(true)
            '0' -> FieldDraft.Toggle(false)
            'n' -> FieldDraft.Null
            'd' -> FieldDraft.Default
            else -> null
        }

    private companion object {
        const val NAMES = "draft_names"
        const val DRAFTS = "drafts"
        const val DROPPED = "dropped_drafts"

        /** Two bytes each, out of the 1 MB all of the app's saved state shares with the system. */
        const val MAX_CHARS = 50_000
    }
}
