package app.tablepro.model.prompts

import app.tablepro.ffi.PromptFieldInfo
import app.tablepro.ffi.PromptPurposeTag
import app.tablepro.ffi.PromptReasonTag
import app.tablepro.ffi.PromptRequest
import app.tablepro.interop.DatabaseSession
import app.tablepro.interop.PromptReply
import app.tablepro.model.MainDispatcherRule
import app.tablepro.model.onMain
import app.tablepro.model.session.SessionStore
import app.tablepro.model.session.WindowViewModel
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.cancelChildren
import kotlinx.coroutines.flow.filterNotNull
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class PromptQueueTest {
    @get:Rule
    val main = MainDispatcherRule()

    private val prompts = PromptQueue()

    @Test
    fun `an answer goes to the connect that asked`() =
        runTest {
            val first = async { prompts.on("a").ask(password("a")) }
            val second = async { prompts.on("b").ask(password("b")) }
            runCurrent()

            prompts.questions.value
                .single { it.owner == "b" }
                .apply { typed[0] = "secret" }
                .answer(remember = true)

            assertTrue(second.await() is PromptReply.Submitted)
            assertEquals(listOf("a"), prompts.questions.value.map { it.owner })
            prompts.questions.value
                .single()
                .dismiss()
            assertSame(PromptReply.Dismissed, first.await())
        }

    @Test
    fun `a question goes away with its connect`() =
        runTest {
            val connect = launch { prompts.on("a").ask(password("a")) }
            runCurrent()

            connect.cancelAndJoin()

            assertEquals(emptyList<Question>(), prompts.questions.value)
        }

    @Test
    fun `a window asks what it started, one question at a time`() =
        onMain {
            val window = WindowViewModel(SessionStore<DatabaseSession>(this) { _, _ -> awaitCancellation() }, prompts)
            launch { prompts.on("other window").ask(password("x")) }
            launch { prompts.on("a").ask(password("first")) }
            launch { prompts.on("b").ask(password("second")) }
            prompts.questions.first { it.size == 3 }
            assertNull(window.question.value)

            window.hold("a")
            window.showQuestionsOf("b")
            val first = window.question.filterNotNull().first()
            assertEquals("first", first.request.target)

            first.dismiss()
            assertEquals(
                "second",
                window.question
                    .filterNotNull()
                    .first { it !== first }
                    .request.target,
            )
            coroutineContext.cancelChildren()
        }

    private fun password(target: String) =
        PromptRequest(
            purpose = PromptPurposeTag.DatabasePassword(PromptReasonTag.NotStored),
            target = target,
            fields = listOf(PromptFieldInfo("Password", secret = true)),
            offerRemember = true,
        )
}
