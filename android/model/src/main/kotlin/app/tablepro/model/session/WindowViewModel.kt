package app.tablepro.model.session

import androidx.lifecycle.ViewModel
import app.tablepro.interop.DatabaseSession
import dagger.hilt.android.lifecycle.HiltViewModel
import javax.inject.Inject

/** One window. It holds the connections opened in it until it is closed for good, so going back to the list keeps them. */
@HiltViewModel
public class WindowViewModel
    @Inject
    constructor(
        private val sessions: SessionStore<DatabaseSession>,
    ) : ViewModel() {
        private val holds = mutableMapOf<String, AutoCloseable>()

        public fun hold(connectionId: String) {
            if (connectionId !in holds) holds[connectionId] = sessions.hold(connectionId)
        }

        override fun onCleared() {
            holds.values.forEach(AutoCloseable::close)
        }
    }
