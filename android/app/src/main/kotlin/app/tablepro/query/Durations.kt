package app.tablepro.query

import android.icu.text.MeasureFormat
import android.icu.text.NumberFormat
import android.icu.util.Measure
import android.icu.util.MeasureUnit
import android.text.format.DateUtils
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.produceState
import androidx.compose.ui.platform.LocalConfiguration
import kotlinx.coroutines.delay
import java.util.Locale
import kotlin.time.Duration
import kotlin.time.Duration.Companion.seconds
import kotlin.time.DurationUnit
import kotlin.time.TimeMark

/** How long something took, such as "18 ms" or "2.4 sec". */
@Composable
internal fun Duration.text(): String = text(LocalConfiguration.current.locales[0])

internal fun Duration.text(locale: Locale): String {
    val measure =
        when {
            this < 1.seconds -> Measure(inWholeMilliseconds, MeasureUnit.MILLISECOND)
            this < 60.seconds -> Measure(toDouble(DurationUnit.SECONDS), MeasureUnit.SECOND)
            else -> return DateUtils.formatElapsedTime(inWholeSeconds)
        }
    val number = NumberFormat.getInstance(locale).apply { maximumFractionDigits = 1 }
    return MeasureFormat.getInstance(locale, MeasureFormat.FormatWidth.SHORT, number).formatMeasures(measure)
}

/** Minutes and seconds since [start], as a clock shows them. */
@Composable
internal fun elapsedSince(start: TimeMark): String {
    val elapsed by produceState(start.elapsedNow(), start) {
        while (true) {
            value = start.elapsedNow()
            delay(1000 - value.inWholeMilliseconds % 1000)
        }
    }
    return DateUtils.formatElapsedTime(elapsed.inWholeSeconds)
}
