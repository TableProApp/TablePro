package app.tablepro.model

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.job
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.setMain
import org.junit.rules.ExternalResource

/** A JVM test has no main thread for `viewModelScope`. */
@OptIn(ExperimentalCoroutinesApi::class)
class MainDispatcherRule : ExternalResource() {
    private val viewModels = mutableListOf<ViewModel>()

    /** Ends [viewModel] with the test. One that lives on would use the main thread while the next test sets its own. */
    fun <T : ViewModel> owns(viewModel: T): T = viewModel.also(viewModels::add)

    override fun before() = Dispatchers.setMain(UnconfinedTestDispatcher())

    override fun after() {
        runBlocking {
            viewModels.forEach {
                it.viewModelScope.coroutineContext.job
                    .cancelAndJoin()
            }
        }
        Dispatchers.resetMain()
    }
}
