package app.tablepro.background

import android.Manifest
import android.annotation.SuppressLint
import android.app.Notification
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import androidx.core.app.NotificationChannelCompat
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.ContextCompat
import app.tablepro.R
import app.tablepro.common.SEPARATOR
import app.tablepro.model.background.RunningWrite
import app.tablepro.model.query.OpenQuery
import app.tablepro.model.query.QueryResults
import app.tablepro.model.query.QueryStore
import app.tablepro.query.text
import dagger.hilt.android.qualifiers.ApplicationContext
import java.text.NumberFormat
import javax.inject.Inject
import javax.inject.Singleton

/**
 * What is said about queries and writes while the app is not on the screen. A statement is never in it, nor a value or
 * what the server said, which may repeat both: anybody may be looking.
 */
@Singleton
class WorkNotifications
    @Inject
    constructor(
        @ApplicationContext private val context: Context,
        private val queries: QueryStore,
    ) {
        private val manager = NotificationManagerCompat.from(context)

        /** The one that stays while [work] goes on. It has a clock when there is only one query to time. */
        fun running(work: RunningWork): Notification {
            val running = work.queries
            val only = running.singleOrNull().takeIf { work.writes.isEmpty() }
            val startedAt =
                only
                    ?.state
                    ?.value
                    ?.running
                    ?.startedAt
            val connections = (running.map { it.key.connectionId } + work.writes.map { it.connectionId }).distinct()
            val stop =
                PendingIntent.getService(
                    context,
                    0,
                    Intent(context, WorkService::class.java).setAction(WorkService.ACTION_STOP),
                    PendingIntent.FLAG_IMMUTABLE,
                )
            return builder(RUNNING_CHANNEL)
                .setContentTitle(
                    when {
                        running.size > 1 -> {
                            words.getQuantityString(R.plurals.notification_running, running.size, running.size)
                        }

                        running.size == 1 -> {
                            words.getString(R.string.notification_running_one)
                        }

                        work.writes.any { it.kind == RunningWrite.Kind.File } -> {
                            words.getString(R.string.notification_saving_file)
                        }

                        else -> {
                            words.getString(R.string.notification_saving_rows)
                        }
                    },
                ).setContentText(connections.singleOrNull()?.let(queries::connectionName))
                .setOngoing(true)
                .setSilent(true)
                .setCategory(NotificationCompat.CATEGORY_PROGRESS)
                .setUsesChronometer(startedAt != null)
                .setShowWhen(startedAt != null)
                .setWhen(System.currentTimeMillis() - (startedAt?.elapsedNow()?.inWholeMilliseconds ?: 0))
                .apply { if (work.canStop) addAction(R.drawable.ic_stop, words.getString(R.string.stop), stop) }
                .build()
        }

        fun showRunning(work: RunningWork) = notify(null, RUNNING_ID, running(work))

        /** A query came to its end by itself, or by Stop in the notification. */
        fun ended(query: OpenQuery) {
            val state = query.state.value
            val results = state.results
            val title =
                when {
                    state.failure != null || results?.failure != null -> R.string.notification_failed
                    results?.isStopped == true -> R.string.notification_stopped
                    else -> R.string.notification_finished
                }
            show(query, title, results?.takeIf { it.failure == null }?.let(::outcome))
        }

        fun timedOut(query: OpenQuery) =
            show(query, R.string.notification_stopped, words.getString(R.string.notification_time_up))

        fun clearEnded() =
            manager.activeNotifications.filter { it.id == ENDED_ID }.forEach { manager.cancel(it.tag, it.id) }

        private fun show(
            query: OpenQuery,
            title: Int,
            body: String?,
        ) {
            val name = connectionName(query)
            val text = listOfNotNull(name, body).joinToString("\n")
            val notification =
                builder(ENDED_CHANNEL)
                    .setContentTitle(words.getString(title))
                    .setContentText(listOfNotNull(name, body).joinToString(SEPARATOR))
                    .setStyle(NotificationCompat.BigTextStyle().bigText(text))
                    .setAutoCancel(true)
                    .build()
            notify(query.key.id, ENDED_ID, notification)
        }

        private fun outcome(results: QueryResults): String? {
            val rows = results.rows.sumOf { it.count }
            val end =
                when {
                    results.rows.isNotEmpty() -> count(R.plurals.query_rows, rows)
                    else -> results.rowsAffected?.let { count(R.plurals.query_rows_changed, it) }
                }
            return listOfNotNull(end, results.elapsed.text(context.resources.configuration.locales[0]))
                .joinToString(SEPARATOR)
        }

        private fun count(
            word: Int,
            count: Long,
        ) = words.getQuantityString(
            word,
            count.coerceAtMost(Int.MAX_VALUE.toLong()).toInt(),
            NumberFormat.getInstance().format(count),
        )

        private fun connectionName(query: OpenQuery) = queries.connectionName(query.key.connectionId)

        private fun builder(channel: String): NotificationCompat.Builder {
            createChannels()
            val open = checkNotNull(context.packageManager.getLaunchIntentForPackage(context.packageName))
            return NotificationCompat
                .Builder(context, channel)
                .setSmallIcon(R.drawable.ic_queries)
                .setContentIntent(PendingIntent.getActivity(context, 0, open, PendingIntent.FLAG_IMMUTABLE))
        }

        @SuppressLint("MissingPermission")
        private fun notify(
            tag: String?,
            id: Int,
            notification: Notification,
        ) {
            if (isAllowed(context)) manager.notify(tag, id, notification)
        }

        /** Here, so their names follow the language of the system. */
        private fun createChannels() {
            val running =
                NotificationChannelCompat
                    .Builder(RUNNING_CHANNEL, NotificationManagerCompat.IMPORTANCE_LOW)
                    .setName(words.getString(R.string.notification_channel_running))
                    .build()
            val ended =
                NotificationChannelCompat
                    .Builder(ENDED_CHANNEL, NotificationManagerCompat.IMPORTANCE_DEFAULT)
                    .setName(words.getString(R.string.notification_channel_ended))
                    .build()
            manager.createNotificationChannelsCompat(listOf(running, ended))
        }

        private val words get() = context.resources

        companion object {
            const val RUNNING_ID = 1
            private const val ENDED_ID = 2
            private const val RUNNING_CHANNEL = "queries_running"
            private const val ENDED_CHANNEL = "queries_ended"

            /** Before Android 13 there was nothing to ask. */
            fun isAllowed(context: Context): Boolean =
                Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU ||
                    ContextCompat.checkSelfPermission(context, Manifest.permission.POST_NOTIFICATIONS) ==
                    PackageManager.PERMISSION_GRANTED
        }
    }
