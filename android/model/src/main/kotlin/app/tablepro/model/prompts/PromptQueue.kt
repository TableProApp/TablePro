package app.tablepro.model.prompts

import app.tablepro.ffi.PromptRequest
import app.tablepro.interop.PromptReply
import app.tablepro.interop.Prompter
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update

/** One question of a connect, for the window that shows [owner]: a connection, or a form that tests one. */
public class Question internal constructor(
    public val owner: String,
    public val request: PromptRequest,
) {
    internal val reply = CompletableDeferred<PromptReply>()

    /** What was typed so far, kept in memory alone so a turned phone does not lose it. */
    public val typed: MutableList<String> = MutableList(request.fields.size) { "" }

    public fun answer(remember: Boolean = false) {
        reply.complete(PromptReply.Submitted(typed.toList(), remember))
    }

    public fun dismiss() {
        reply.complete(PromptReply.Dismissed)
    }

    override fun toString(): String = "Question"
}

/** What the core asks and nobody has answered yet, oldest first. A question leaves when its connect ends. */
public class PromptQueue {
    private val waiting = MutableStateFlow<List<Question>>(emptyList())

    public val questions: StateFlow<List<Question>> = waiting.asStateFlow()

    public fun on(owner: String): Prompter =
        Prompter { request ->
            val question = Question(owner, request)
            waiting.update { it + question }
            try {
                question.reply.await()
            } finally {
                waiting.update { it - question }
            }
        }
}
