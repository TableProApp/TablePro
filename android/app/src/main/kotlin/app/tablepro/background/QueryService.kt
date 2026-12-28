package app.tablepro.background

import android.annotation.SuppressLint
import android.app.Service
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.IBinder
import androidx.core.app.ServiceCompat
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.ProcessLifecycleOwner
import app.tablepro.model.query.OpenQuery
import app.tablepro.model.query.QueryStore
import dagger.hilt.android.AndroidEntryPoint
import kotlinx.coroutines.Job
import kotlinx.coroutines.MainScope
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.launch
import javax.inject.Inject

/**
 * Runs while a query does and no screen of the app is on. It does no work of its own: the queries belong to the
 * process, and this only keeps Android from freezing it. It ends itself, since stopping one from outside before it is
 * in the foreground is a crash.
 */
@AndroidEntryPoint
class QueryService : Service() {
    @Inject
    lateinit var queries: QueryStore

    @Inject
    lateinit var notifications: QueryNotifications

    private val scope = MainScope()
    private var watching: Job? = null
    private var running = emptyList<OpenQuery>()

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(
        intent: Intent?,
        flags: Int,
        startId: Int,
    ): Int {
        if (intent?.action == ACTION_STOP) running.forEach { it.stop() }
        if (watching == null && !enterForeground()) {
            stopSelf()
        } else if (watching == null) {
            watching = scope.launch { watch() }
        }
        return START_NOT_STICKY
    }

    /** Android 15 gives work like this six hours a day, then a few seconds to end. */
    override fun onTimeout(
        startId: Int,
        fgsType: Int,
    ) {
        val cut = running
        scope.cancel()
        cut.forEach { it.stop() }
        cut.forEach(notifications::timedOut)
        stopSelf()
    }

    override fun onDestroy() {
        scope.cancel()
        super.onDestroy()
    }

    private suspend fun watch() =
        combine(queries.running, ProcessLifecycleOwner.get().lifecycle.currentStateFlow) { running, process ->
            running to process.isAtLeast(Lifecycle.State.STARTED)
        }.collect { (now, isAppShown) ->
            if (!isAppShown) (running - now.toSet()).forEach(notifications::ended)
            running = now
            if (now.isEmpty() || isAppShown) stopSelf() else notifications.showRunning(now)
        }

    // ServiceCompat leaves the type out where Android has none.
    @SuppressLint("InlinedApi")
    private fun enterForeground(): Boolean =
        try {
            ServiceCompat.startForeground(
                this,
                QueryNotifications.RUNNING_ID,
                notifications.running(running),
                ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC,
            )
            true
        } catch (_: IllegalStateException) {
            // Refused, as in BackgroundQueries. Nothing is lost by it but the time.
            false
        }

    companion object {
        const val ACTION_STOP = "app.tablepro.STOP_QUERIES"
    }
}
