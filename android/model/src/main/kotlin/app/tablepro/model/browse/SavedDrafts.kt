package app.tablepro.model.browse

import androidx.lifecycle.SavedStateHandle

/**
 * Keeps what was typed in a row's form while the system kills the app behind another one. Everything the system keeps
 * for an app goes through one small transaction, so a longer text is not kept, only the fields around it.
 */
internal class SavedDrafts(
    private val state: SavedStateHandle,
) {
    fun keep(fields: List<EditField>) {
        var room = MAX_CHARS
        val kept =
            fields.mapNotNull { field ->
                val text = field.draft?.encoded() ?: return@mapNotNull null
                room -= text.length
                if (room < 0) null else field.name to text
            }
        state[NAMES] = kept.mapTo(ArrayList()) { it.first }
        state[DRAFTS] = kept.mapTo(ArrayList()) { it.second }
    }

    /** By name, since the table may have other columns now. */
    fun restore(fields: List<EditField>): List<EditField> {
        val names = state.get<ArrayList<String>>(NAMES).orEmpty()
        val drafts = names.zip(state.get<ArrayList<String>>(DRAFTS).orEmpty()).toMap()
        return fields.map { field ->
            val draft = drafts[field.name]?.decoded()
            if (field.lock != null || draft == null || draft == field.start) field else field.copy(draft = draft)
        }
    }

    fun clear() {
        state.remove<ArrayList<String>>(NAMES)
        state.remove<ArrayList<String>>(DRAFTS)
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

        /** Two bytes each, out of the 1 MB all of the app's saved state shares with the system. */
        const val MAX_CHARS = 50_000
    }
}
