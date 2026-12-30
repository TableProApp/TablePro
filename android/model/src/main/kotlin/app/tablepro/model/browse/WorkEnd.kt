package app.tablepro.model.browse

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import kotlinx.coroutines.job

/**
 * Closes what this view model's work uses once the last of it has stopped. Work inside the core goes on for a moment
 * after the view model is cleared, so `onCleared` is too early.
 */
internal fun ViewModel.onWorkEnd(close: () -> Unit) {
    viewModelScope.coroutineContext.job.invokeOnCompletion { close() }
}
