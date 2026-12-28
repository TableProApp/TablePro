package app.tablepro.model

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.setMain
import org.junit.rules.ExternalResource

/** A JVM test has no main thread for `viewModelScope`. */
class MainDispatcherRule : ExternalResource() {
    override fun before() = main

    private companion object {
        // Set once for all tests. The core may still answer a view model when its test ends, and taking the thread away
        // at that moment fails the test.
        @OptIn(ExperimentalCoroutinesApi::class)
        val main by lazy { Dispatchers.setMain(Dispatchers.Unconfined) }
    }
}
