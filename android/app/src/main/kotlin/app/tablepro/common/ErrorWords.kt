package app.tablepro.common

import androidx.annotation.StringRes
import androidx.compose.runtime.Composable
import androidx.compose.ui.res.stringResource
import app.tablepro.R
import app.tablepro.ffi.ErrorInfo
import app.tablepro.ffi.NetworkAddress
import app.tablepro.ffi.TlsFailureTag
import app.tablepro.interop.TableProException
import app.tablepro.model.files.FileException
import app.tablepro.model.files.FileProblem

/** The sentence for each of the core's codes. A test holds that the core still has every one of them. */
internal val ERROR_WORDS: Map<String, Int> =
    mapOf(
        "transport.local_network_blocked" to R.string.error_local_network_blocked,
        "transport.name_resolution" to R.string.error_name_resolution,
        "transport.refused" to R.string.error_refused,
        "transport.unreachable" to R.string.error_unreachable,
        "transport.timeout" to R.string.error_timeout,
        "transport.ssh" to R.string.error_ssh,
        "driver.timeout" to R.string.error_timeout,
        "driver.connection_lost" to R.string.error_connection_lost,
        "driver.busy" to R.string.error_busy,
        "driver.auth" to R.string.error_auth,
        "driver.login_refused" to R.string.error_login_refused,
        "driver.database_not_found" to R.string.error_database_not_found,
        "driver.tls" to R.string.error_tls,
        "driver.server" to R.string.error_statement,
        "driver.read_only" to R.string.error_read_only,
        "driver.not_a_database" to R.string.error_not_a_database,
        "driver.file_key_required" to R.string.error_file_key_required,
        "driver.file_key_refused" to R.string.error_file_key_refused,
        "driver.file_not_found" to R.string.error_file_missing,
        "driver.file_access_denied" to R.string.error_file_denied,
        "driver.file_io" to R.string.error_file_io,
        "config.database_required" to R.string.error_database_required,
        "config.empty_host" to R.string.error_host,
        "config.invalid_host" to R.string.error_host,
        "config.invalid_port" to R.string.error_port,
        "config.ca_file" to R.string.error_tls_ca_file,
        "connect.unknown_driver" to R.string.error_unknown_driver,
        "ssh.authentication_rejected" to R.string.error_ssh_login,
        "ssh.too_many_authentication_failures" to R.string.error_ssh_too_many,
        "ssh.channel_open_failed" to R.string.error_ssh_channel,
        "ssh.forward_rejected" to R.string.error_ssh_channel,
        "ssh.protocol" to R.string.error_ssh_protocol,
        "ssh.no_common_algorithm" to R.string.error_ssh_algorithm,
        "ssh.host_key_unknown" to R.string.error_ssh_host_key_unknown,
        "ssh.host_key_changed" to R.string.error_ssh_host_key_changed,
        "ssh.host_key_revoked" to R.string.error_ssh_host_key_revoked,
        "ssh.identity_file_unreadable" to R.string.error_ssh_key_unreadable,
        "ssh.identity_file_invalid" to R.string.error_ssh_key_unreadable,
        "ssh.not_a_private_key" to R.string.error_ssh_not_a_key,
        "keyring.secret" to R.string.error_secret,
        "library.name_required" to R.string.error_name_required,
        "storage.connection_not_found" to R.string.error_connection_gone,
        "storage.document_newer_version" to R.string.error_storage_newer,
        "storage.io" to R.string.error_storage,
        "storage.write" to R.string.error_storage,
    )

/** What went wrong in [error], a `TableProException` or a `FileException`, in the app's words. */
@Composable
fun errorWords(error: Exception): String =
    when (error) {
        is TableProException -> errorWords(error.info)
        is FileException -> stringResource(error.problem.words)
        else -> stringResource(R.string.error_fallback)
    }

@Composable
fun errorWords(info: ErrorInfo): String {
    val blocked = info.blocked
    if (blocked != null) return stringResource(R.string.error_local_network_blocked, blocked.text)
    return stringResource(info.tlsFailure?.words ?: info.words ?: R.string.error_fallback)
}

/** The app's words, then the server's own. A cause this app has no words for shows its code, for a report. */
@Composable
fun errorDetails(error: Exception): String {
    val info = (error as? TableProException)?.info ?: return errorWords(error)
    val said = info.server?.message
    val code = stringResource(R.string.error_code, info.code).takeUnless { info.hasOwnWords }
    val words = errorWords(info).takeIf { info.hasOwnWords || info.words != null || said == null }
    return listOfNotNull(words, said, code).joinToString("\n\n")
}

internal val NetworkAddress.text: String
    get() = if (':' in host) "[$host]:$port" else "$host:$port"

private val ErrorInfo.hasOwnWords: Boolean
    get() = blocked != null || tlsFailure?.words != null || code in ERROR_WORDS || code in EDIT_WORDS

// The last code is the cause, and the ones before it say what it was a part of.
private val ErrorInfo.words: Int?
    @StringRes get() = codes.asReversed().firstNotNullOfOrNull { ERROR_WORDS[it] ?: EDIT_WORDS[it] }

private val TlsFailureTag.words: Int?
    @StringRes get() =
        when (this) {
            TlsFailureTag.UNKNOWN_ISSUER -> R.string.error_tls_unknown_issuer

            TlsFailureTag.NAME_MISMATCH -> R.string.error_tls_name_mismatch

            TlsFailureTag.EXPIRED -> R.string.error_tls_expired

            TlsFailureTag.NOT_YET_VALID -> R.string.error_tls_not_yet_valid

            TlsFailureTag.REVOKED -> R.string.error_tls_revoked

            TlsFailureTag.SERVER_REFUSED_TLS -> R.string.error_tls_refused

            TlsFailureTag.SERVER_REQUIRES_TLS -> R.string.error_tls_required

            TlsFailureTag.HANDSHAKE_REJECTED -> R.string.error_tls_handshake

            TlsFailureTag.CA_FILE_INVALID -> R.string.error_tls_ca_file

            TlsFailureTag.SERVER_REFUSED_STRICT,
            TlsFailureTag.SERVER_REQUIRES_STRICT,
            TlsFailureTag.CLIENT_IDENTITY_INVALID,
            TlsFailureTag.OTHER,
            -> null
        }

private val FileProblem.words: Int
    @StringRes get() =
        when (this) {
            FileProblem.Gone -> R.string.error_document_gone
            FileProblem.Unreadable -> R.string.error_document_unreadable
            FileProblem.Unwritable -> R.string.error_document_unwritable
            FileProblem.NoSpace -> R.string.error_no_space
            FileProblem.TooLarge -> R.string.error_document_too_large
            FileProblem.NotACertificate -> R.string.error_not_a_certificate
        }
