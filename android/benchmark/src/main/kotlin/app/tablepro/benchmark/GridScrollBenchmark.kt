package app.tablepro.benchmark

import androidx.benchmark.macro.CompilationMode
import androidx.benchmark.macro.FrameTimingMetric
import androidx.benchmark.macro.junit4.MacrobenchmarkRule
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.uiautomator.Direction
import androidx.test.uiautomator.UiObject2
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/** Gate G1 of the data grid. Its numbers count on a real phone only. */
@RunWith(AndroidJUnit4::class)
class GridScrollBenchmark {
    @get:Rule
    val rule = MacrobenchmarkRule()

    @Test
    fun rows() =
        scroll {
            repeat(3) { fling(Direction.DOWN) }
            repeat(3) { fling(Direction.UP) }
        }

    @Test
    fun columns() =
        scroll {
            repeat(3) { fling(Direction.RIGHT) }
            repeat(3) { fling(Direction.LEFT) }
        }

    private fun scroll(gestures: UiObject2.() -> Unit) {
        lateinit var grid: UiObject2
        rule.measureRepeated(
            packageName = APP,
            metrics = listOf(FrameTimingMetric()),
            compilationMode = CompilationMode.DEFAULT,
            iterations = 10,
            setupBlock = { grid = openGrid() },
        ) {
            grid.gestures()
        }
    }
}
