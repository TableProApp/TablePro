package app.tablepro.model

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.setMain
import org.junit.rules.ExternalResource

/** A JVM test has no main thread for `viewModelScope`. */
@OptIn(ExperimentalCoroutinesApi::class)
class MainDispatcherRule : ExternalResource() {
    override fun before() = Dispatchers.setMain(UnconfinedTestDispatcher())

    override fun after() = Dispatchers.resetMain()
}
