package app.tablepro.interop

import app.tablepro.ffi.ConnectionRecord
import app.tablepro.ffi.ConnectionWarningTag
import app.tablepro.ffi.Core
import app.tablepro.ffi.FileOpenRequest
import app.tablepro.ffi.HostKeyFailure
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.job
import app.tablepro.ffi.DatabaseSession as CoreDatabaseSession

/** Opens connections. Whoever opens one closes it. */
public class Sessions internal constructor(
    private val core: Core,
    private val library: ConnectionLibrary,
    private val unproved: UnprovedAnswers,
) {
    /**
     * Connects to a saved connection. [secrets] go before the stored ones, and [keep] is stored once it has logged in.
     * [database] opens another of the server's databases.
     */
    public suspend fun connect(
        connectionId: String,
        prompter: Prompter,
        database: String? = null,
        secrets: TypedSecrets = TypedSecrets.None,
        keep: TypedSecrets = TypedSecrets.None,
    ): DatabaseSession {
        val attempt = unproved.start(connectionId)
        val before = attempt.earlier
        val questions =
            SecretQuestions(prompter, before?.secrets ?: secrets, before?.keep ?: keep) { library.find(connectionId) }
        return asking(questions) { host ->
            val session =
                try {
                    questions.answering { typed, kept ->
                        coreOpen(::disconnect) { cancel ->
                            core.connectSaved(connectionId, database, typed.toCore(), kept.toCore(), host, cancel)
                        }
                    }
                } catch (error: TableProException) {
                    // The server never saw the answers, so trying again must not ask for them again.
                    val isBeforeLogin = error.code.startsWith("transport.") || error.info.hostKey != null
                    if (isBeforeLogin) attempt.answers = questions
                    throw error
                }
            library.opened()
            // A reconnect the person asks for can have a question too.
            val later = SupervisorJob()
            host.questions = later
            session.wrapped(later)
        }
    }

    /**
     * Opens a database file that is not saved as a connection. [path] is absolute. Without a [driverId] the core tells
     * the engine from the file.
     */
    public suspend fun openFile(
        path: String,
        create: Boolean = false,
        readOnly: Boolean = false,
        key: String? = null,
        driverId: String? = null,
    ): DatabaseSession {
        val request = FileOpenRequest(path, driverId, readOnly, create, key)
        return coreOpen(::disconnect) { cancel -> core.openFile(request, cancel) }.wrapped()
    }

    /** Logs in with a connection as it stands in a form, and closes it again. */
    public suspend fun test(
        record: ConnectionRecord,
        secrets: TypedSecrets,
        prompter: Prompter,
    ): List<ConnectionWarningTag> =
        SecretQuestions(prompter, secrets, isTest = true) { record }.let { questions ->
            asking(questions) { host ->
                questions.answering { typed, _ ->
                    coreCall { cancel -> core.testConnection(record, typed.toCore(), host, cancel) }
                }
            }
        }

    /** Forgets the key a server used to have, after the person has read [failure] and trusts the new one. */
    public suspend fun forgetHostKey(
        record: ConnectionRecord,
        failure: HostKeyFailure,
    ): Unit = coreCall { _ -> core.forgetChangedHostKey(record, failure.host, failure.knownHosts) }

    /** Ends a question still on the screen when the call ends, so the core's thread is free again. */
    private suspend fun <T> asking(
        answers: SecretQuestions,
        call: suspend (PrompterAdapter) -> T,
    ): T {
        val questions = SupervisorJob(currentCoroutineContext().job)
        try {
            return call(PrompterAdapter(answers::askForServer, questions))
        } finally {
            questions.cancel()
        }
    }

    private suspend fun disconnect(session: CoreDatabaseSession) = session.wrapped().close()

    private fun CoreDatabaseSession.wrapped(questions: Job? = null): DatabaseSession =
        DatabaseSession(this, core.drivers().first { it.id == driverId() }.dataModel, questions)
}
