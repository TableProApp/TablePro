import Foundation
import TableProPluginKit

nonisolated enum OracleCertificateField: Sendable, Equatable {
    case certificateAuthority
    case clientCertificate
    case clientKey
}

nonisolated enum OracleRedirectFailure: Sendable, Equatable {
    case throughTunnel
    case unreadable
    case needsTLS
    case tooManyRedirects
}

nonisolated enum OracleEngineFailure: Sendable, Equatable {
    case notConnected
    case connectionFailed(String)
    case connectionRefused
    case listenerRefused(code: Int?)
    case listenerRedirectFailed(OracleRedirectFailure, target: String?)
    case loginDropped
    case loginTimedOut
    case connectTimedOut
    case verifierUnsupported(detail: String)
    case versionNotSupported
    case nativeEncryptionFailed(detail: String)
    case nativeEncryptionRequired
    case certificateUnavailable(OracleCertificateField, path: String)
    case certificateAuthorityRequired
    case clientIdentityIncomplete
    case queryFailed(String)
    case queryTimedOut
    // The server never said that it stopped.
    case queryTimedOutUnconfirmed
    case lockWaitTimedOut
    case sessionLimitReached
    case sessionBusy
    case valueUnreadable(detail: String)
    case valueNotExported(column: String)
    case containersDiffer(listed: String, editor: String)
    case tableScriptIncomplete
    case tableScriptPartitioned
    case scriptRunsCommands
    case connectionClosed
    case transactionLost
    case protocolError
    case unfilledParameters
    case severalStatements
    case conditionEndsStatement
    case unavailable
}

nonisolated struct OracleEngineError: PluginDriverError, Equatable {
    let failure: OracleEngineFailure
    var statementRanOnServer = false

    init(_ failure: OracleEngineFailure, statementRanOnServer: Bool = false) {
        self.failure = failure
        self.statementRanOnServer = statementRanOnServer
    }

    var pluginErrorMessage: String { failure.message }
}

nonisolated extension OracleEngineFailure {
    var message: String {
        switch self {
        case .notConnected:
            return String(localized: "Not connected to database")
        case .connectionFailed(let detail):
            return detail.isEmpty ? String(localized: "Failed to establish connection") : detail
        case .connectionRefused:
            return String(localized: "The server refused the connection. Check the host and port, and that the Oracle listener is running.")
        case .listenerRefused(let code):
            return Self.listenerRefusal(code: code)
        case .listenerRedirectFailed(let failure, let target):
            return Self.redirectMessage(failure, target: target)
        case .loginDropped:
            return String(localized: "The Oracle server closed the connection during the login handshake.")
        case .loginTimedOut:
            return String(localized: "Timed out during the Oracle login handshake. The server accepted the network connection but did not finish logging in.")
        case .connectTimedOut:
            return String(localized: "The Oracle connection did not finish setup within the configured connection timeout.")
        case .verifierUnsupported(let detail):
            return Self.sentence(
                String(localized: "This account uses a password verifier the database driver does not support."), detail: detail
            )
        case .versionNotSupported:
            return String(localized: "This Oracle server is older than release 11.2, which the database driver does not support.")
        case .nativeEncryptionFailed(let detail):
            let base = String(localized: """
                Could not complete Oracle native network encryption with this server. It may \
                require an encryption or checksum algorithm the driver does not support.
                """)
            return Self.sentence(base, detail: detail)
        case .nativeEncryptionRequired:
            return String(localized: """
                This connection requires Native Network Encryption, and the server does not offer it. Ask the DBA to \
                enable it, or use TLS instead by setting an SSL mode.
                """)
        case .certificateUnavailable(let field, let path):
            return String(format: Self.certificateUnavailableFormat(for: field), path)
        case .certificateAuthorityRequired:
            return String(localized: "Verify CA needs a CA certificate. Choose the CA certificate that signed the server's certificate.")
        case .clientIdentityIncomplete:
            return String(localized: "A client certificate needs both the certificate file and its key file. Choose both in the connection's SSL settings.")
        case .queryFailed(let detail):
            return detail.isEmpty ? String(localized: "Query execution failed") : detail
        case .queryTimedOut:
            return String(localized: "The query did not finish within the configured timeout, so it was stopped.")
        case .queryTimedOutUnconfirmed:
            return String(localized: """
                The statement did not finish within the configured timeout, and the server didn't confirm that it \
                stopped. It may still finish and commit, so check what it changed before you run it again.
                """)
        case .lockWaitTimedOut:
            return String(localized: "Another session holds a lock this statement needs. Run it again once that session has finished.")
        case .sessionLimitReached:
            return String(localized: "The Oracle server has no room for another session. Close other connections to it, or ask the DBA to raise its limit.")
        case .sessionBusy:
            return String(localized: "This connection is still reading the rows of another statement. Wait for it to finish, or stop it.")
        case .valueUnreadable(let detail):
            return String(format: String(localized: "The result holds a value the driver could not read (%@)."), detail)
        case .valueNotExported(let column):
            return String(format: String(localized: """
                Column “%@” holds a value TablePro can't read, so a copy of these rows would lose it. Leave the column \
                out, or read it with TO_CHAR in a query.
                """), column)
        case .containersDiffer(let listed, let editor):
            return String(format: String(localized: """
                The SQL editor works in container %1$@, and TablePro lists the objects and users of %2$@. Nothing was \
                read or changed. Run ALTER SESSION SET CONTAINER = %2$@, or connect to %1$@.
                """), editor, listed)
        case .tableScriptIncomplete:
            return String(localized: """
                This table has a key, an index or a comment that this account can't read or a file can't hold, so \
                TablePro doesn't write its definition without it.
                """)
        case .tableScriptPartitioned:
            return String(localized: "This table is partitioned, and TablePro can't write its partitions into a definition yet.")
        case .scriptRunsCommands:
            return String(localized: "SQL*Plus would run a line of this definition as a command, so TablePro doesn't write it to a file.")
        case .connectionClosed:
            return String(localized: "The Oracle connection closed while the statement was running. Run it again.")
        case .transactionLost:
            return String(localized: "The connection was lost while a transaction was open. Check which of its changes were saved before running them again.")
        case .protocolError:
            return String(localized: "The server sent an unexpected message and the connection was reset. Run the query again.")
        case .unfilledParameters:
            return String(localized: "The statement has a parameter with no value. Give every parameter a value and run it again.")
        case .severalStatements:
            return String(localized: "Oracle takes one statement at a time, and this text holds several. Nothing was run.")
        case .conditionEndsStatement:
            return String(localized: "The filter ends the statement, with a “;” or a line holding only “/”. Take it out and apply the filter again.")
        case .unavailable:
            return String(localized: "This build of TablePro cannot do that on Oracle.")
        }
    }

    private static func sentence(_ base: String, detail: String) -> String {
        detail.isEmpty ? base : String(format: String(localized: "%1$@ (%2$@)"), base, detail)
    }

    // iOS offers the other identifier kind when the text names ORA-12514 or ORA-12505.
    private static func listenerRefusal(code: Int?) -> String {
        guard let code else {
            return String(localized: "The Oracle listener refused the connection.")
        }
        guard let reason = listenerReason(forCode: code) else {
            return String(format: String(localized: "The Oracle listener refused the connection (ORA-%ld)."), code)
        }
        return String(format: String(localized: "%1$@ (ORA-%2$ld)."), reason, code)
    }

    private static func listenerReason(forCode code: Int) -> String? {
        switch code {
        case 12_514:
            return String(localized: "The listener does not know the requested service name")
        case 12_505:
            return String(localized: "The listener does not know the requested SID")
        case 12_516, 12_519, 12_520:
            return String(localized: "The listener has no handler available for the requested service")
        case 12_526, 12_528:
            return String(localized: "The listener is blocking new connections to the requested service")
        default:
            return nil
        }
    }

    private static func redirectMessage(_ failure: OracleRedirectFailure, target: String?) -> String {
        switch (failure, target) {
        case (.throughTunnel, let target?):
            return String(
                format: String(localized: """
                    The Oracle listener redirected the connection to %@, which the tunnel does not forward. Enter that \
                    host and port as this connection's host and port so the tunnel reaches them.
                    """),
                target
            )
        case (.needsTLS, let target?):
            return String(
                format: String(localized: "The Oracle listener redirected the connection to %@, which expects TLS. Set an SSL mode for this connection."),
                target
            )
        case (.tooManyRedirects, let target?):
            return String(
                format: String(localized: "The Oracle listeners redirected the connection too many times. The last address was %@."),
                target
            )
        case (.tooManyRedirects, nil):
            return String(localized: "The Oracle listeners redirected the connection too many times.")
        case (.unreadable, _), (.throughTunnel, nil), (.needsTLS, nil):
            return String(localized: "The Oracle listener redirected the connection to an address TablePro could not read.")
        }
    }

    private static func certificateUnavailableFormat(for field: OracleCertificateField) -> String {
        switch field {
        case .certificateAuthority:
            return String(localized: """
                This connection's CA certificate is not readable on this device (%@). Certificate files do not \
                sync between devices, so add the certificate here or lower the SSL mode to Required.
                """)
        case .clientCertificate:
            return String(localized: """
                This connection's client certificate is not readable on this device (%@). Certificate files do \
                not sync between devices, so add the certificate here before connecting.
                """)
        case .clientKey:
            return String(localized: """
                This connection's client key is not readable on this device (%@). Key files do not sync between \
                devices, so add the key here before connecting.
                """)
        }
    }
}
