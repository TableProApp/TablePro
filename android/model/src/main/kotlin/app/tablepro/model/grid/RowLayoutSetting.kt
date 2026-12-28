package app.tablepro.model.grid

import androidx.datastore.core.DataStore
import androidx.datastore.core.IOException
import androidx.datastore.preferences.core.Preferences
import androidx.datastore.preferences.core.edit
import androidx.datastore.preferences.core.emptyPreferences
import androidx.datastore.preferences.core.stringPreferencesKey
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.catch
import kotlinx.coroutines.flow.map
import javax.inject.Inject

public enum class RowLayout { Cards, Grid }

/** How this person likes to see rows on this device, for tables and results alike. */
public class RowLayoutSetting
    @Inject
    constructor(
        private val settings: DataStore<Preferences>,
    ) {
        /** Null until they choose, when the window's width decides. */
        public val chosen: Flow<RowLayout?> =
            settings.data
                .catch { if (it is IOException) emit(emptyPreferences()) else throw it }
                .map { stored -> RowLayout.entries.find { it.name == stored[KEY] } }

        public suspend fun choose(layout: RowLayout) {
            try {
                settings.edit { it[KEY] = layout.name }
            } catch (_: IOException) {
                // The disk is full. The rows still show, in the layout the width asks for.
            }
        }

        private companion object {
            val KEY = stringPreferencesKey("row_layout")
        }
    }
