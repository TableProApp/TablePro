package app.tablepro.benchmark

import android.content.Intent
import android.view.KeyEvent
import androidx.benchmark.macro.CompilationMode
import androidx.benchmark.macro.FrameTimingMetric
import androidx.benchmark.macro.junit4.MacrobenchmarkRule
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.uiautomator.By
import androidx.test.uiautomator.Until
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/** Gate G2 of the SQL editor. Its numbers count on a real phone only. */
@RunWith(AndroidJUnit4::class)
class EditorTypingBenchmark {
    @get:Rule
    val rule = MacrobenchmarkRule()

    @Test
    fun shortQuery() = type(2_000)

    @Test
    fun longQuery() = type(10_000)

    @Test
    fun script() = type(100_000)

    private fun type(length: Int) =
        rule.measureRepeated(
            packageName = APP,
            metrics = listOf(FrameTimingMetric()),
            compilationMode = CompilationMode.DEFAULT,
            iterations = 5,
            setupBlock = {
                // Otherwise it starts with what the iteration before typed.
                killProcess()
                startActivityAndWait(
                    Intent()
                        .setClassName(APP, "app.tablepro.benchmark.EditorActivity")
                        .putExtra("length", length),
                )
                checkNotNull(device.wait(Until.findObject(By.focused(true)), LOAD_MS)) { "The editor did not open." }
            },
        ) {
            repeat(5) {
                WORD.forEach { key ->
                    device.pressKeyCode(key)
                    // About as fast as a person types.
                    Thread.sleep(60)
                }
            }
        }

    private companion object {
        val WORD =
            listOf(
                KeyEvent.KEYCODE_S,
                KeyEvent.KEYCODE_E,
                KeyEvent.KEYCODE_L,
                KeyEvent.KEYCODE_E,
                KeyEvent.KEYCODE_C,
                KeyEvent.KEYCODE_T,
                KeyEvent.KEYCODE_SPACE,
            )
    }
}
