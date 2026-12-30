package app.tablepro.interop

import java.util.concurrent.ConcurrentHashMap

/**
 * What was typed for a connect that failed before the server saw it, so trying again does not ask for it again. In
 * memory only, as a session keeps its own. A connection that is saved or deleted since has other secrets, or another
 * server to send them to.
 */
internal class UnprovedAnswers {
    private val attempts = ConcurrentHashMap<String, Attempt>()

    /** Each connect starts one, which takes over what the one before it was told. */
    fun start(connectionId: String): Attempt = Attempt().also { it.earlier = attempts.put(connectionId, it)?.answers }

    fun forget(connectionId: String) {
        attempts.remove(connectionId)
    }

    class Attempt {
        var earlier: SecretQuestions? = null

        /** Nobody finds them when the connection was forgotten in the meantime. */
        @Volatile
        var answers: SecretQuestions? = null
    }
}
