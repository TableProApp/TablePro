package app.tablepro.benchmark

import androidx.benchmark.macro.junit4.BaselineProfileRule
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.uiautomator.Direction
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/** Lists the code to compile when the app is installed: `./gradlew :app:generateReleaseBaselineProfile`. */
@RunWith(AndroidJUnit4::class)
class BaselineProfileGenerator {
    @get:Rule
    val rule = BaselineProfileRule()

    @Test
    fun start() = rule.collect(APP, includeInStartupProfile = true) { startActivityAndWait() }

    @Test
    fun grid() =
        rule.collect(APP) {
            val grid = openGrid()
            Direction.entries.forEach(grid::fling)
        }
}
