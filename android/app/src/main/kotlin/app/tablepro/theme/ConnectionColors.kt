package app.tablepro.theme

import androidx.annotation.StringRes
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color
import app.tablepro.R
import app.tablepro.model.connections.ConnectionColor

/** A connection color with what is drawn on it. They are the same whatever the wallpaper is. */
data class ConnectionTint(
    val ground: Color,
    val content: Color,
)

@Composable
fun ConnectionColor.tint(darkTheme: Boolean = isSystemInDarkTheme()): ConnectionTint =
    if (darkTheme) ConnectionTint(onDark, Color.Black) else ConnectionTint(onLight, Color.White)

val ConnectionColor.label: Int
    @StringRes get() =
        when (this) {
            ConnectionColor.Blue -> R.string.color_blue
            ConnectionColor.Teal -> R.string.color_teal
            ConnectionColor.Green -> R.string.color_green
            ConnectionColor.Yellow -> R.string.color_yellow
            ConnectionColor.Orange -> R.string.color_orange
            ConnectionColor.Red -> R.string.color_red
            ConnectionColor.Pink -> R.string.color_pink
            ConnectionColor.Purple -> R.string.color_purple
            ConnectionColor.Slate -> R.string.color_slate
        }

private val ConnectionColor.onLight: Color
    get() =
        when (this) {
            ConnectionColor.Blue -> Color(0xFF0063B1)
            ConnectionColor.Teal -> Color(0xFF00777A)
            ConnectionColor.Green -> Color(0xFF107C10)
            ConnectionColor.Yellow -> Color(0xFF8A6A00)
            ConnectionColor.Orange -> Color(0xFFB54A00)
            ConnectionColor.Red -> Color(0xFFC42B1C)
            ConnectionColor.Pink -> Color(0xFFBF0077)
            ConnectionColor.Purple -> Color(0xFF744DA9)
            ConnectionColor.Slate -> Color(0xFF56606B)
        }

private val ConnectionColor.onDark: Color
    get() =
        when (this) {
            ConnectionColor.Blue -> Color(0xFF60CDFF)
            ConnectionColor.Teal -> Color(0xFF4FD1D1)
            ConnectionColor.Green -> Color(0xFF6CCB5F)
            ConnectionColor.Yellow -> Color(0xFFFCE100)
            ConnectionColor.Orange -> Color(0xFFFF9349)
            ConnectionColor.Red -> Color(0xFFFF99A4)
            ConnectionColor.Pink -> Color(0xFFFF8CCE)
            ConnectionColor.Purple -> Color(0xFFC2A8FF)
            ConnectionColor.Slate -> Color(0xFFA9B4BF)
        }
