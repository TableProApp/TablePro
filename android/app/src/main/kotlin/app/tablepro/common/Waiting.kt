package app.tablepro.common

import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.layout
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.zIndex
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

/** Says under a bar that something goes on, once it takes a while. It has no height, so what is below does not move. */
@Composable
internal fun ProgressLine(
    label: String,
    modifier: Modifier = Modifier,
) {
    if (!rememberIsLate()) return
    LinearProgressIndicator(
        modifier
            .fillMaxWidth()
            .zIndex(1f)
            .layout { line, constraints ->
                val placed = line.measure(constraints)
                layout(placed.width, 0) { placed.place(0, 0) }
            }.semantics { contentDescription = label },
    )
}
