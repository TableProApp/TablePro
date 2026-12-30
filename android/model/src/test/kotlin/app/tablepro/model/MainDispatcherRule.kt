package app.tablepro.model

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.MainCoroutineDispatcher
import kotlinx.coroutines.Runnable
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.test.setMain
import kotlinx.coroutines.withContext
import org.junit.rules.ExternalResource
import java.util.concurrent.Executors
import kotlin.coroutines.CoroutineContext

/** A JVM test has no main thread for `viewModelScope`. */
class MainDispatcherRule : ExternalResource() {
    override fun before() = main

    private companion object {
        // Set once for all tests. The core may still answer a view model when its test ends, and taking the thread away
        // at that moment fails the test.
        @OptIn(ExperimentalCoroutinesApi::class)
        val main by lazy { Dispatchers.setMain(MainThread) }
    }
}

// A view model is only called on the main thread, so its tests do that too. A body that blocks it waits forever.
fun onMain(body: suspend CoroutineScope.() -> Unit) = runBlocking { withContext(Dispatchers.Main, body) }

private object MainThread : MainCoroutineDispatcher() {
    @Volatile
    private var thread: Thread? = null

    private val executor =
        Executors.newSingleThreadExecutor { work ->
            Thread(work, "main").also {
                it.isDaemon = true
                thread = it
            }
        }

    // Runs in place on the main thread, as Android's does.
    override val immediate =
        object : MainCoroutineDispatcher() {
            override val immediate get() = this

            override fun isDispatchNeeded(context: CoroutineContext) = Thread.currentThread() !== thread

            override fun dispatch(
                context: CoroutineContext,
                block: Runnable,
            ) = executor.execute(block)
        }

    override fun dispatch(
        context: CoroutineContext,
        block: Runnable,
    ) = executor.execute(block)
}
