package app.tablepro.common

import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextDirection

/**
 * This style for what comes out of a database, and for SQL. A date or a number has no letter that says which way it
 * reads, and in an app that reads from the right its parts would change places.
 */
internal fun TextStyle.forData(): TextStyle =
    copy(fontFamily = FontFamily.Monospace, textDirection = TextDirection.ContentOrLtr)
