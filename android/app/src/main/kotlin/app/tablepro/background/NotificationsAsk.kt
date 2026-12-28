package app.tablepro.background

import android.Manifest
import android.annotation.SuppressLint
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts.RequestPermission
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import app.tablepro.R
import app.tablepro.common.Notice
import app.tablepro.common.NoticeAction
import app.tablepro.model.query.QueryProgress
import kotlinx.coroutines.delay
import kotlin.time.Duration.Companion.seconds

/** Asks for notifications once a query takes long, which is when one would help. */
@SuppressLint("InlinedApi")
@Composable
internal fun NotificationsAsk(
    running: QueryProgress,
    wasAsked: Boolean,
    onAnswer: () -> Unit,
) {
    val context = LocalContext.current
    var isLong by remember { mutableStateOf(running.startedAt.elapsedNow() >= LONG) }
    LaunchedEffect(running.startedAt) {
        delay(LONG - running.startedAt.elapsedNow())
        isLong = true
    }
    // Android's own dialog says no more when it was refused before, and the answer counts either way.
    val permission = rememberLauncherForActivityResult(RequestPermission()) { onAnswer() }
    if (wasAsked || !isLong || QueryNotifications.isAllowed(context)) return
    Notice(
        body = stringResource(R.string.notification_ask),
        color = MaterialTheme.colorScheme.secondaryContainer,
    ) {
        NoticeAction(stringResource(R.string.notification_ask_no), onClick = onAnswer)
        NoticeAction(stringResource(R.string.notification_ask_yes)) {
            permission.launch(Manifest.permission.POST_NOTIFICATIONS)
        }
    }
}

private val LONG = 5.seconds
