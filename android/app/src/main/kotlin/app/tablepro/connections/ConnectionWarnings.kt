package app.tablepro.connections

import androidx.compose.runtime.Composable
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import app.tablepro.R
import app.tablepro.ffi.ConnectionWarningTag

/** What a person should know about a connection that works. */
@Composable
internal fun ConnectionWarningTag.words(): String =
    when (this) {
        is ConnectionWarningTag.TlsNotUsed -> {
            stringResource(R.string.test_warning_tls)
        }

        is ConnectionWarningTag.EncryptionKeyNotUsed -> {
            stringResource(R.string.test_warning_key)
        }

        is ConnectionWarningTag.PasswordExpires -> {
            val days = days?.toInt() ?: 0
            if (days > 0) {
                pluralStringResource(R.plurals.test_warning_expires, days, days)
            } else {
                stringResource(R.string.test_warning_expired)
            }
        }
    }
