package app.tablepro.common

import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.plus
import androidx.compose.ui.unit.dp

/** Lets a list scroll its last item out from under the floating button. */
fun PaddingValues.withRoomForButton(): PaddingValues = this + PaddingValues(bottom = 88.dp)
