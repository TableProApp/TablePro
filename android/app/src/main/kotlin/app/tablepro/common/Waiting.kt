package app.tablepro.common

import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import kotlinx.coroutines.delay
import kotlin.time.Duration.Companion.milliseconds

/** Whether something has taken long enough to say so. It counts from when the caller comes on the screen. */
@Composable
fun rememberIsLate(): Boolean {
    var isLate by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) {
        delay(200.milliseconds)
        isLate = true
    }
    return isLate
}
