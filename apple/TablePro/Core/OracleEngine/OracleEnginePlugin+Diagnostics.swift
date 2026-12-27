import Foundation
import TableProPluginKit

nonisolated extension OracleEnginePlugin: PluginDiagnosticProvider {
    func diagnose(error: Error) -> PluginDiagnostic? {
        guard let failure = (error as? OracleEngineError)?.failure else { return nil }
        let message = failure.message
        let issuesURL = URL(string: "https://github.com/TableProApp/TablePro/issues")
        switch failure {
        case .verifierUnsupported(let detail):
            return PluginDiagnostic(
                title: String(localized: "Unsupported Password Verifier"),
                message: message,
                suggestedActions: [
                    String(localized: "Verify the user account exists and the password is correct."),
                    String(localized: """
                        Ask your DBA to confirm the user has a 10G, 11G or 12C password verifier \
                        (SELECT password_versions FROM dba_users WHERE username = '<USER>').
                        """),
                    String(localized: "If the verifier is brand-new (e.g. 23ai), file an issue with the server message below.")
                ],
                diagnosticInfo: [
                    DiagnosticEntry(label: String(localized: "Server message"), value: detail)
                ],
                supportURL: issuesURL
            )
        case .loginDropped:
            return PluginDiagnostic(
                title: String(localized: "Connection Dropped During Handshake"),
                message: message,
                suggestedActions: [
                    String(localized: "Check for a firewall, VPN, or load balancer between you and the server that closes connections mid-handshake."),
                    String(localized: "If the listener endpoint is TLS-only (TCPS), set the SSL mode in the connection's SSL settings."),
                    String(localized: "Confirm the host and port reach the database listener directly, not a proxy that resets unknown traffic.")
                ],
                supportURL: URL(string: "https://github.com/TableProApp/TablePro/issues/483")
            )
        case .versionNotSupported:
            return PluginDiagnostic(
                title: String(localized: "Server Version Not Supported"),
                message: message,
                suggestedActions: [
                    String(localized: "TablePro supports Oracle Database 11.2 and later. This server reports an older release."),
                    String(localized: "Upgrade the database to 11.2 or later.")
                ],
                supportURL: issuesURL
            )
        case .connectionClosed:
            return PluginDiagnostic(
                title: String(localized: "Connection Closed"),
                message: message,
                suggestedActions: [
                    String(localized: "Run it again. TablePro opens a new connection to the server automatically."),
                    String(localized: "If this keeps happening, check for a VPN, firewall or connection manager between you and the server that drops sessions."),
                    String(localized: "Ask your DBA whether a resource profile or an idle-session limit is ending the session.")
                ],
                supportURL: issuesURL
            )
        case .protocolError:
            return PluginDiagnostic(
                title: String(localized: "Connection Reset"),
                message: message,
                suggestedActions: [
                    String(localized: "Run the query again. TablePro reconnects to the server automatically."),
                    String(localized: "If the same query keeps failing, the server may be returning data the driver cannot decode. File an issue with your Oracle version.")
                ],
                supportURL: URL(string: "https://github.com/TableProApp/TablePro/issues/483")
            )
        case .nativeEncryptionFailed:
            return PluginDiagnostic(
                title: String(localized: "Native Network Encryption Not Completed"),
                message: message,
                suggestedActions: [
                    String(localized: "The server requires Oracle native network encryption, and negotiating it with this server did not complete."),
                    String(localized: "Ask the DBA which encryption and checksum algorithms the server requires. TablePro supports AES with a SHA-2, SHA-1 or MD5 checksum."),
                    String(localized: "File an issue with your Oracle version and the details below so the driver can add support.")
                ],
                supportURL: issuesURL
            )
        case .loginTimedOut:
            return PluginDiagnostic(
                title: String(localized: "Login Handshake Timed Out"),
                message: message,
                suggestedActions: [
                    String(localized: "Confirm the host and port reach the database listener directly."),
                    String(localized: "If the server stopped answering at the network encryption step, set Network Encryption to Rejected on the Advanced tab and connect again."),
                    String(localized: "Check for a firewall, VPN, or proxy between you and the server that stalls connections after the TCP handshake."),
                    String(localized: "File an issue with your Oracle version.")
                ],
                supportURL: issuesURL
            )
        case .nativeEncryptionRequired:
            return PluginDiagnostic(
                title: String(localized: "Native Network Encryption Required"),
                message: message,
                suggestedActions: [
                    String(localized: "Ask the DBA to allow Native Network Encryption for this client, or to turn it off for this connection."),
                    String(localized: "TLS is the alternative: set an SSL mode instead of relying on native network encryption.")
                ],
                supportURL: issuesURL
            )
        case .queryTimedOut, .queryTimedOutUnconfirmed:
            return PluginDiagnostic(
                title: String(localized: "Query Timed Out"),
                message: message,
                suggestedActions: [
                    String(localized: "If the query legitimately needs more time, raise this connection's query timeout in Options."),
                    String(localized: "If a metadata query timed out, the schema may hold a very large number of objects; try again once the server is less busy.")
                ],
                supportURL: issuesURL
            )
        case .certificateUnavailable:
            return PluginDiagnostic(
                title: String(localized: "Certificate Not Available"),
                message: message,
                suggestedActions: [
                    String(localized: "Check the certificate paths in the connection's SSL settings."),
                    String(localized: "Certificate files are not part of a synced connection, so a connection set up on another device needs its certificates added here.")
                ],
                supportURL: issuesURL
            )
        case .listenerRedirectFailed(let redirect, let target):
            return PluginDiagnostic(
                title: String(localized: "Listener Redirect Not Followed"),
                message: message,
                suggestedActions: Self.redirectActions(redirect),
                diagnosticInfo: target.map { [DiagnosticEntry(label: String(localized: "Redirect target"), value: $0)] } ?? [],
                supportURL: issuesURL
            )
        case .notConnected, .connectionFailed, .connectionRefused, .listenerRefused, .connectTimedOut,
             .certificateAuthorityRequired, .clientIdentityIncomplete, .queryFailed, .lockWaitTimedOut,
             .sessionLimitReached, .sessionBusy, .valueUnreadable, .valueNotExported, .transactionLost, .unfilledParameters,
             .containersDiffer, .tableScriptIncomplete, .tableScriptPartitioned, .scriptRunsCommands, .severalStatements, .conditionEndsStatement,
             .unavailable:
            return nil
        }
    }

    private static func redirectActions(_ failure: OracleRedirectFailure) -> [String] {
        switch failure {
        case .throughTunnel:
            return [
                String(localized: "Enter the host and port of the redirect target below as this connection's host and port, and keep the tunnel."),
                String(localized: "Or connect without the tunnel if this device reaches the redirect target directly.")
            ]
        case .needsTLS:
            return [String(localized: "Set an SSL mode in the connection's SSL settings so it connects over TCPS.")]
        case .tooManyRedirects:
            return [String(localized: "Ask the DBA to check the LOCAL_LISTENER and REMOTE_LISTENER settings, which may point the listeners at each other.")]
        case .unreadable:
            return [String(localized: "File an issue with your Oracle version and how the listener is set up.")]
        }
    }
}
