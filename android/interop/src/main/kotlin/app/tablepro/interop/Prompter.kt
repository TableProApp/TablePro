package app.tablepro.interop

import android.util.Log
import app.tablepro.ffi.HostPrompter
import app.tablepro.ffi.PromptAnswer
import app.tablepro.ffi.PromptRequest
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Job
import kotlinx.coroutines.runBlocking

/**
 * Asks the person what a connect needs: a password, a one-time code, or whether to trust a server's key, as
 * `PromptRequest.purpose` says. It is called off the main thread, and cancelled with the connect.
 */
public fun interface Prompter {
    public suspend fun ask(request: PromptRequest): PromptReply
}

public sealed interface PromptReply {
    /** One value per field asked for. Trusting a key or answering yes takes none. */
    public class Submitted(
        internal val values: List<String> = emptyList(),
        internal val remember: Boolean = false,
    ) : PromptReply {
        override fun toString(): String = "Submitted"
    }

    public data object Dismissed : PromptReply
}

/** The core blocks a thread it keeps for this until [prompter] answers or [questions] ends. */
internal class PrompterAdapter(
    private val prompter: Prompter,
    @Volatile var questions: Job,
) : HostPrompter {
    override fun prompt(prompt: PromptRequest): PromptAnswer =
        // What is thrown here would reach Rust as an answer (uniffi-rs#3138).
        try {
            when (val reply = runBlocking(questions) { prompter.ask(prompt) }) {
                is PromptReply.Submitted -> PromptAnswer.Submitted(reply.values, reply.remember)
                PromptReply.Dismissed -> PromptAnswer.Cancelled
            }
        } catch (_: CancellationException) {
            PromptAnswer.Cancelled
        } catch (error: Throwable) {
            Log.e("TablePro", "the prompt failed, so it counts as dismissed", error)
            PromptAnswer.Cancelled
        }
}
