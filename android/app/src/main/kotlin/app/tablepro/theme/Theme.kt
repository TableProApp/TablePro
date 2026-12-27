package app.tablepro.theme

import android.os.Build
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.dynamicDarkColorScheme
import androidx.compose.material3.dynamicLightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.platform.LocalContext

/** Material 3 in the wallpaper's colors where Android has them, else in the brand's. */
@Composable
fun TableProTheme(
    darkTheme: Boolean = isSystemInDarkTheme(),
    content: @Composable () -> Unit,
) {
    val colors =
        when {
            Build.VERSION.SDK_INT < Build.VERSION_CODES.S -> if (darkTheme) DarkColors else LightColors
            darkTheme -> dynamicDarkColorScheme(LocalContext.current)
            else -> dynamicLightColorScheme(LocalContext.current)
        }
    MaterialTheme(colorScheme = colors, content = content)
}
