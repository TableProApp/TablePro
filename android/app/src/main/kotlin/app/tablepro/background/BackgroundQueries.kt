package app.tablepro.background

import android.content.Context
import android.content.Intent
import androidx.core.content.ContextCompat
import androidx.lifecycle.DefaultLifecycleObserver
import androidx.lifecycle.LifecycleOwner
import androidx.lifecycle.ProcessLifecycleOwner
import app.tablepro.model.query.QueryStore
import dagger.hilt.android.qualifiers.ApplicationContext
import javax.inject.Inject
import javax.inject.Singleton

/** Keeps the process alive for a query when the last screen of the app goes away. */
@Singleton
class BackgroundQueries
    @Inject
    constructor(
        @ApplicationContext private val context: Context,
        private val queries: QueryStore,
        private val notifications: QueryNotifications,
    ) : DefaultLifecycleObserver {
        fun watch() = ProcessLifecycleOwner.get().lifecycle.addObserver(this)

        override fun onStart(owner: LifecycleOwner) = notifications.clearEnded()

        override fun onStop(owner: LifecycleOwner) {
            if (!queries.hasRunning) return
            try {
                ContextCompat.startForegroundService(context, Intent(context, QueryService::class.java))
            } catch (_: IllegalStateException) {
                // Android refuses once the day's time is used up. The query goes on for as long as the process lives.
            }
        }
    }
