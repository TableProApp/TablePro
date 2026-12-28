package app.tablepro.background

import android.annotation.SuppressLint
import android.app.Service
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.IBinder
import androidx.core.app.ServiceCompat
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.ProcessLifecycleOwner
import app.tablepro.model.background.RunningWrite
import app.tablepro.model.background.RunningWrites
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
 * Runs while a query or a write does and no screen of the app is on. It does no work of its own: that belongs to the
 * process, and this only keeps Android from freezing or ending it. It ends itself, since stopping one from outside
 * before it is in the foreground is a crash.
 */
@AndroidEntryPoint
class WorkService : Service() {
    @Inject
    lateinit var queries: QueryStore

    @Inject
    lateinit var writes: RunningWrites

    @Inject
    lateinit var notifications: WorkNotifications

    private val scope = MainScope()
    private var watching: Job? = null
    private var running = RunningWork()

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(
        intent: Intent?,
        flags: Int,
        startId: Int,
    ): Int {
        if (intent?.action == ACTION_STOP) running.stop()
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
        cut.stop()
        cut.queries.forEach(notifications::timedOut)
        stopSelf()
    }

    override fun onDestroy() {
        scope.cancel()
        super.onDestroy()
    }

    private suspend fun watch() =
        combine(queries.running, writes.running, ProcessLifecycleOwner.get().lifecycle.currentStateFlow) {
            queries,
            writes,
            process,
            ->
            RunningWork(queries, writes) to process.isAtLeast(Lifecycle.State.STARTED)
        }.collect { (now, isAppShown) ->
            if (!isAppShown) (running.queries - now.queries.toSet()).forEach(notifications::ended)
            running = now
            if (now.isEmpty || isAppShown) stopSelf() else notifications.showRunning(now)
        }

    // ServiceCompat leaves the type out where Android has none.
    @SuppressLint("InlinedApi")
    private fun enterForeground(): Boolean =
        try {
            ServiceCompat.startForeground(
                this,
                WorkNotifications.RUNNING_ID,
                notifications.running(running),
                ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC,
            )
            true
        } catch (_: IllegalStateException) {
            // Refused, as in BackgroundWork. Nothing is lost by it but the time.
            false
        }

    companion object {
        const val ACTION_STOP = "app.tablepro.STOP_WORK"
    }
}

/** What goes on without a screen. */
class RunningWork(
    val queries: List<OpenQuery> = emptyList(),
    val writes: List<RunningWrite> = emptyList(),
) {
    val isEmpty get() = queries.isEmpty() && writes.isEmpty()

    /** Half a file is worse than none, so a write to one goes on to its end. */
    val canStop get() = queries.isNotEmpty() || writes.any { it.stop != null }

    fun stop() {
        queries.forEach { it.stop() }
        writes.forEach { it.stop?.invoke() }
    }
}
