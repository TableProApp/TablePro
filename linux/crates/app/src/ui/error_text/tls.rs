use tablepro_core::TlsFailure;

/// Each TLS failure has a different next step, which is the whole point
/// of telling them apart.
pub(super) fn tls_message(failure: TlsFailure, detail: &str) -> String {
    match failure {
        TlsFailure::UnknownIssuer => crate::i18n::gettext(
            "The server's certificate was signed by an authority this machine does not know. Choose a CA certificate for this connection.",
        ),
        TlsFailure::NameMismatch => crate::i18n::gettext(
            "The server's certificate is for a different name. Set the TLS server name to the one on the certificate.",
        ),
        TlsFailure::Expired => crate::i18n::gettext("The server's certificate has expired."),
        TlsFailure::NotYetValid => crate::i18n::gettext("The server's certificate is not valid yet."),
        TlsFailure::Revoked => crate::i18n::gettext("The server's certificate was revoked."),
        TlsFailure::ServerRefusedTls => crate::i18n::gettext("The server does not accept TLS on this port."),
        TlsFailure::ServerRequiresTls => {
            crate::i18n::gettext("The server requires TLS. Turn TLS on for this connection.")
        }
        TlsFailure::ServerRefusedStrict => crate::i18n::gettext(
            "The server closed the strict connection. It does not take strict encryption (TDS 8.0), or has no certificate set up for it. Set Encryption to Verify full.",
        ),
        TlsFailure::ServerRequiresStrict => crate::i18n::gettext(
            "The server closed the connection before answering. A server that accepts only strict encryption does this. Set Encryption to Strict.",
        ),
        TlsFailure::HandshakeRejected => {
            log_library_text(failure, detail);
            crate::i18n::gettext("The server ended the secure handshake. It may require a client certificate.")
        }
        TlsFailure::CaFileInvalid => crate::i18n::gettext("The chosen CA certificate file could not be read."),
        TlsFailure::ClientIdentityInvalid => crate::i18n::gettext("The client certificate or key could not be read."),
        TlsFailure::Other => {
            log_library_text(failure, detail);
            crate::i18n::gettext("The secure connection failed.")
        }
    }
}

// The TLS library's text is English only, so the log is where it goes.
fn log_library_text(failure: TlsFailure, detail: &str) {
    tracing::warn!(?failure, %detail, "shown without the TLS library's text");
}
