package app.tablepro.network

import android.Manifest
import android.annotation.SuppressLint
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.provider.Settings
import androidx.activity.compose.LocalActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts.RequestPermission
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalContext
import androidx.lifecycle.compose.LifecycleResumeEffect

/** How to get the permission for the local network: Android's question, or Settings once Android asks no more. */
class LocalNetworkAccess(
    val opensSettings: Boolean,
    val request: () -> Unit,
)

/** [onAllow] runs once the app may reach the local network, whichever way it was allowed. */
@Composable
fun rememberLocalNetworkAccess(onAllow: () -> Unit): LocalNetworkAccess {
    val context = LocalContext.current
    val activity = LocalActivity.current
    val currentOnAllow by rememberUpdatedState(onAllow)
    var opensSettings by rememberSaveable { mutableStateOf(false) }
    var isInSettings by rememberSaveable { mutableStateOf(false) }

    val question =
        rememberLauncherForActivityResult(RequestPermission()) { isAllowed ->
            // After a first no Android wants a reason given, and after a second it never asks again. A question that was
            // only closed looks like the second, and Settings works for that too.
            if (isAllowed) currentOnAllow() else opensSettings = activity?.shouldExplain() == false
        }

    LifecycleResumeEffect(Unit) {
        if (isInSettings) {
            isInSettings = false
            if (context.checkSelfPermission(LOCAL_NETWORK) == PackageManager.PERMISSION_GRANTED) currentOnAllow()
        }
        onPauseOrDispose {}
    }

    return LocalNetworkAccess(opensSettings) {
        if (opensSettings) {
            isInSettings = true
            val app = Uri.fromParts("package", context.packageName, null)
            context.startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, app))
        } else {
            question.launch(LOCAL_NETWORK)
        }
    }
}

private fun android.app.Activity.shouldExplain() = shouldShowRequestPermissionRationale(LOCAL_NETWORK)

// Older systems have no such permission and block nothing, so nobody gets here on one.
@SuppressLint("InlinedApi")
private const val LOCAL_NETWORK = Manifest.permission.ACCESS_LOCAL_NETWORK
