package app.tablepro.benchmark

import android.content.Intent
import androidx.benchmark.macro.MacrobenchmarkScope
import androidx.test.uiautomator.By
import androidx.test.uiautomator.UiObject2
import androidx.test.uiautomator.Until

internal const val APP = "app.tablepro"

internal const val LOAD_MS = 20_000L

/** Opens the 1,000 rows by 30 columns that the benchmark builds of :app have, and waits until they are drawn. */
internal fun MacrobenchmarkScope.openGrid(): UiObject2 {
    startActivityAndWait(Intent().setClassName(APP, "app.tablepro.benchmark.GridActivity"))
    val grid = checkNotNull(device.wait(Until.findObject(By.scrollable(true)), LOAD_MS)) { "The grid did not open." }
    // A drag that starts at the edge of the screen is the system's back.
    grid.setGestureMarginPercentage(0.2f)
    return grid
}
