package app.tablepro.interop

import app.tablepro.ffi.PromptAnswer
import app.tablepro.ffi.PromptPurposeTag
import app.tablepro.ffi.PromptRequest
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test

class PrompterAdapterTest {
    private val hostKey =
        PromptRequest(
            purpose = PromptPurposeTag.SshHostKey("db.example.com", "ssh-ed25519", "SHA256:abc"),
            target = "me@db.example.com",
            fields = emptyList(),
            offerRemember = false,
        )
    private val questions = Job()

    @Test
    fun `a trusted host key is an answer with no values`() {
        val asked = mutableListOf<PromptRequest>()
        val adapter =
            PrompterAdapter({ request ->
                asked += request
                PromptReply.Submitted()
            }, questions)

        assertEquals(PromptAnswer.Submitted(emptyList(), false), adapter.prompt(hostKey))
        assertEquals(listOf(hostKey), asked)
    }

    @Test
    fun `a dismissed question is cancelled`() {
        assertSame(PromptAnswer.Cancelled, PrompterAdapter({ PromptReply.Dismissed }, questions).prompt(hostKey))
    }

    @Test
    fun `a prompter that fails cancels its question and nothing else`() {
        assertSame(PromptAnswer.Cancelled, PrompterAdapter({ TODO("no dialog yet") }, questions).prompt(hostKey))
        assertFalse(questions.isCancelled)
    }

    @Test
    fun `a question on screen ends with the connect`() =
        runBlocking<Unit> {
            val asked = Job()
            val adapter =
                PrompterAdapter({
                    asked.complete()
                    awaitCancellation()
                }, questions)
            val answer = async(Dispatchers.IO) { adapter.prompt(hostKey) }
            asked.join()
            questions.cancel()

            assertSame(PromptAnswer.Cancelled, answer.await())
        }

    @Test
    fun `a session's own questions outlive the connect`() {
        val adapter = PrompterAdapter({ PromptReply.Submitted() }, questions)

        adapter.questions = Job()
        questions.cancel()

        assertEquals(PromptAnswer.Submitted(emptyList(), false), adapter.prompt(hostKey))
    }

    @Test
    fun `what was typed is not printed`() {
        assertTrue(
            "hunter2" !in "${PromptReply.Submitted(listOf("hunter2"))}${TypedSecrets(databasePassword = "hunter2")}",
        )
    }
}
