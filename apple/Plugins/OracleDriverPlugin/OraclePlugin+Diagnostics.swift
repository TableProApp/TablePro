//
//  OraclePlugin+Diagnostics.swift
//  TablePro
//

import Foundation
import TableProOracleCore
import TableProPluginKit

extension OraclePlugin: PluginDiagnosticProvider {
    func diagnose(error: Error) -> PluginDiagnostic? {
        guard let oracleError = (error as? OraclePluginError)?.core else { return nil }
        let message = oracleError.errorDescription ?? ""
        let issuesURL = URL(string: "https://github.com/TableProApp/TablePro/issues")
        switch oracleError {
        case .authVerifierUnsupported(let flag):
            return PluginDiagnostic(
                title: String(localized: "Unsupported Password Verifier"),
                message: message,
                suggestedActions: [
                    String(localized: "Verify the user account exists and the password is correct."),
                    String(localized: "Ask your DBA to confirm the user has an 11G or 12C password verifier (SELECT password_versions FROM dba_users WHERE username = '<USER>')."),
                    String(localized: "If the verifier is brand-new (e.g. 23ai), file an issue with the verifier flag below.")
                ],
                diagnosticInfo: [
                    DiagnosticEntry(label: "Verifier flag", value: flag)
                ],
                supportURL: issuesURL
            )
        case .authConnectionDropped(let phase):
            return PluginDiagnostic(
                title: String(localized: "Connection Dropped During Handshake"),
                message: message,
                suggestedActions: [
                    String(localized: "Check for a firewall, VPN, or load balancer between you and the server that closes connections mid-handshake."),
                    String(localized: "If the listener endpoint is TLS-only (TCPS), set the SSL mode in the connection's SSL settings."),
                    String(localized: "Confirm the host and port reach the database listener directly, not a proxy that resets unknown traffic."),
                    String(localized: "If this is Oracle 11g, open an issue and include the handshake phase shown below.")
                ],
                diagnosticInfo: phase.map { [DiagnosticEntry(label: String(localized: "Handshake phase"), value: $0)] } ?? [],
                supportURL: URL(string: "https://github.com/TableProApp/TablePro/issues/483")
            )
        case .authVersionNotSupported:
            return PluginDiagnostic(
                title: String(localized: "Server Version Not Supported"),
                message: message,
                suggestedActions: [
                    String(localized: "TablePro supports Oracle Database 11.1 and later. This server reports an older release (10g or earlier)."),
                    String(localized: "Upgrade the database to 11.2 or later, or connect with a client that bundles Oracle's OCI client such as SQL Developer or DataGrip.")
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
                    String(localized: "Ask the DBA which encryption and checksum algorithms the server requires. The driver supports AES with a SHA-2 checksum."),
                    String(localized: "File an issue with your Oracle version and the details below so the driver can add support.")
                ],
                supportURL: issuesURL
            )
        case .loginTimedOut, .loginHandshakeStalled:
            return PluginDiagnostic(
                title: String(localized: "Login Handshake Timed Out"),
                message: message,
                suggestedActions: [
                    String(localized: "Confirm the host and port reach the database listener directly."),
                    String(localized: "If the server stopped answering at the network encryption step, set Network Encryption to Rejected on the Advanced tab and connect again."),
                    String(localized: "Check for a firewall, VPN, or proxy between you and the server that stalls connections after the TCP handshake."),
                    String(localized: "File an issue with your Oracle version and the step named above.")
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
        case .queryTimedOut:
            return PluginDiagnostic(
                title: String(localized: "Query Timed Out"),
                message: message,
                suggestedActions: [
                    String(localized: "Run the query again. TablePro reconnects to the server automatically."),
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
        case .listenerRedirectFailed(let failure, let target):
            return PluginDiagnostic(
                title: String(localized: "Listener Redirect Not Followed"),
                message: message,
                suggestedActions: Self.redirectActions(failure),
                diagnosticInfo: target.map { [DiagnosticEntry(label: String(localized: "Redirect target"), value: $0)] } ?? [],
                supportURL: issuesURL
            )
        case .notConnected, .connectionFailed, .queryFailed, .cancelled, .connectTimedOut, .tlsHandshakeFailed,
             .transactionLost, .certificateAuthorityRequired, .verifyIdentityNeedsHostName, .connectionRefused:
            return nil
        }
    }

    private static func redirectActions(_ failure: OracleRedirectFailure) -> [String] {
        switch failure {
        case .throughTunnel:
            return [
                String(localized: "Enter the host and port of the redirect target below as this connection's host and port, and keep the tunnel."),
                String(localized: "Or use an SSH tunnel or a SOCKS proxy, which follow the redirect through the same tunnel."),
                String(localized: "Or connect without the tunnel if this device reaches the redirect target directly.")
            ]
        case .forwardFailed:
            return [
                String(localized: "Check that the SSH server or SOCKS proxy can resolve and reach the redirect target below. RAC node addresses often resolve only on the server's network."),
                String(localized: "Or enter the host and port of the redirect target below as this connection's host and port, and keep the tunnel.")
            ]
        case .needsHostName:
            return [
                String(localized: "Set SSL Mode to Verify CA in the connection's SSL settings."),
                String(localized: "Or ask the DBA to have the listener redirect to host names, not IP addresses.")
            ]
        case .unreachable:
            return [
                String(localized: "Check that this device can resolve and reach the redirect target below. RAC node addresses often resolve only on the server's network."),
                String(localized: "Ask the DBA whether the listener can name an address clients reach, or connect to that address directly.")
            ]
        case .refused:
            return [
                String(localized: "Ask the DBA whether the service is registered with the listener at the redirect target below."),
                String(localized: "ORA-12516 there can mean that listener tried to redirect the connection again. Ask the DBA to check the listener settings.")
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
