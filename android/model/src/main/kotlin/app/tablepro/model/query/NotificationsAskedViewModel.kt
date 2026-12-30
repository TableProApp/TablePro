package app.tablepro.model.query

import androidx.datastore.core.DataStore
import androidx.datastore.core.IOException
import androidx.datastore.preferences.core.Preferences
import androidx.datastore.preferences.core.booleanPreferencesKey
import androidx.datastore.preferences.core.edit
import androidx.datastore.preferences.core.emptyPreferences
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import dagger.hilt.android.lifecycle.HiltViewModel
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.catch
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.launch
import javax.inject.Inject

/** Whether this person was asked about notifications. Once is enough: a query runs the same without them. */
@HiltViewModel
public class NotificationsAskedViewModel
    @Inject
    constructor(
        private val settings: DataStore<Preferences>,
    ) : ViewModel() {
        /** True until it is known, so nothing is asked too early. */
        public val wasAsked: StateFlow<Boolean> =
            settings.data
                .catch { if (it is IOException) emit(emptyPreferences()) else throw it }
                .map { it[KEY] == true }
                .stateIn(viewModelScope, SharingStarted.Eagerly, true)

        public fun answered() {
            viewModelScope.launch {
                try {
                    settings.edit { it[KEY] = true }
                } catch (_: IOException) {
                    // The disk is full, so the question comes once more.
                }
            }
        }

        private companion object {
            val KEY = booleanPreferencesKey("notifications_asked")
        }
    }
