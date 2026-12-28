package app.tablepro.model.grid

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import dagger.hilt.android.lifecycle.HiltViewModel
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.launch
import javax.inject.Inject

/** [RowLayoutSetting] for a screen that shows rows. */
@HiltViewModel
public class RowLayoutViewModel
    @Inject
    constructor(
        private val setting: RowLayoutSetting,
    ) : ViewModel() {
        /** Null until they choose, when the window's width decides. */
        public val chosen: StateFlow<RowLayout?> =
            setting.chosen.stateIn(viewModelScope, SharingStarted.Eagerly, null)

        public fun choose(layout: RowLayout) {
            viewModelScope.launch { setting.choose(layout) }
        }
    }
