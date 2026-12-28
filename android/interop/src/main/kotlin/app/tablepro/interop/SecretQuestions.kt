package app.tablepro.interop

import app.tablepro.ffi.ConnectionRecord
import app.tablepro.ffi.ErrorInfo
import app.tablepro.ffi.PromptFieldInfo
import app.tablepro.ffi.PromptPurposeTag
import app.tablepro.ffi.PromptReasonTag
import app.tablepro.ffi.PromptRequest
import app.tablepro.ffi.SecretKindTag

/**
 * The questions for a secret that is not stored. The core reads the stored ones before it logs in and only says which
 * one is missing, so the app asks and calls again. What an SSH server asks comes through [askForServer] instead.
 */
internal class SecretQuestions(
    private val prompter: Prompter,
    secrets: TypedSecrets,
    keep: TypedSecrets = TypedSecrets.None,
    /** A test stores nothing, and its form shows what is wrong with a secret typed there. */
    private val isTest: Boolean = false,
    private val record: suspend () -> ConnectionRecord?,
) {
    private val asked = mutableSetOf<SecretKindTag>()

    var secrets: TypedSecrets = secrets
        private set
    var keep: TypedSecrets = keep
        private set

    suspend fun <T> answering(call: suspend (secrets: TypedSecrets, keep: TypedSecrets) -> T): T {
        while (true) {
            try {
                return call(secrets, keep)
            } catch (error: TableProException) {
                val (kind, reason) = error.info.missingSecret() ?: throw error
                ask(kind, request(error.info, kind, reason) ?: throw error)
            }
        }
    }

    /**
     * Asks what the core asks during a login. It offers to remember only the answer that takes the place of the
     * connection's own secret, which the next call has to send too.
     */
    suspend fun askForServer(request: PromptRequest): PromptReply {
        val reply = prompter.ask(request)
        val kind =
            when (request.purpose) {
                is PromptPurposeTag.SshPassword -> SecretKindTag.SSH_PASSWORD
                is PromptPurposeTag.SshPassphrase -> SecretKindTag.SSH_PASSPHRASE
                else -> null
            }
        if (request.offerRemember && kind != null && reply is PromptReply.Submitted) take(kind, reply)
        return reply
    }

    private suspend fun ask(
        kind: SecretKindTag,
        request: PromptRequest,
    ) {
        val reply = prompter.ask(request) as? PromptReply.Submitted ?: throw TableProException.cancelled()
        take(kind, reply)
    }

    private fun take(
        kind: SecretKindTag,
        reply: PromptReply.Submitted,
    ) {
        val secret = reply.values.firstOrNull().orEmpty()
        asked += kind
        secrets = secrets.with(kind, secret)
        // One that turned out wrong before is forgotten with its choice.
        keep = keep.with(kind, secret.takeIf { reply.remember })
    }

    private fun ErrorInfo.missingSecret(): Pair<SecretKindTag, PromptReasonTag>? {
        val kind = secret ?: SecretKindTag.DATABASE_PASSWORD
        return when (code) {
            "keyring.secret_not_stored" -> kind to PromptReasonTag.NotStored

            "keyring.secret" -> (kind to PromptReasonTag.KeyringUnavailable(message)).takeIf { kind !in asked }

            "driver.file_key_required" -> kind to PromptReasonTag.NotStored

            "driver.file_key_refused" -> (kind to PromptReasonTag.Rejected).takeIf { kind in asked || !isTest }

            // A stored password that is refused may as well be the wrong user, which only the settings can change.
            "driver.auth" -> (kind to PromptReasonTag.Rejected).takeIf { kind in asked }

            else -> null
        }
    }

    private suspend fun request(
        error: ErrorInfo,
        kind: SecretKindTag,
        reason: PromptReasonTag,
    ): PromptRequest? {
        val connection = record() ?: return null
        val ssh = connection.ssh
        val path = error.path
        val (purpose, target) =
            when (kind) {
                SecretKindTag.SSH_PASSWORD -> {
                    PromptPurposeTag.SshPassword(reason) to login(ssh?.username, ssh?.host)
                }

                SecretKindTag.SSH_PASSPHRASE -> {
                    PromptPurposeTag.SshPassphrase(path.orEmpty(), reason) to login(ssh?.username, ssh?.host)
                }

                SecretKindTag.DATABASE_PASSWORD -> {
                    if (path != null) {
                        PromptPurposeTag.FileKey(path, reason) to path.substringAfterLast('/')
                    } else {
                        PromptPurposeTag.DatabasePassword(reason) to login(connection.username, connection.host)
                    }
                }
            }
        val canKeep = !isTest && reason !is PromptReasonTag.KeyringUnavailable
        return PromptRequest(purpose, target, listOf(PromptFieldInfo("Password", secret = true)), canKeep)
    }

    private fun login(
        username: String?,
        host: String?,
    ) = listOfNotNull(username?.ifEmpty { null }, host).joinToString("@")
}
