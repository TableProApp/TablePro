import Foundation
import os
import TableProDatabase
import TableProModels
import TableProOracleCore
import TableProPluginKit
import TableProRedisCore

// MARK: - Error Category

nonisolated enum AppErrorCategory: Sendable {
    case network
    case auth
    case permission
    case config
    case query
    case ssh
    case system
}

// iOS has no API that says a dial failed on the Local Network switch, only a probe that can catch it.
nonisolated enum LocalNetworkIssue: Sendable {
    case blocked
    case suspected
}

// MARK: - App Error

nonisolated struct AppError: LocalizedError, Sendable {
    let category: AppErrorCategory
    let title: String
    let message: String
    let recovery: String?
    let underlying: Error?
    // Set when an Oracle listener rejected the connect identifier and named the
    // mode it was given, so the form can offer the other mode in one tap.
    let suggestedOracleMode: OracleConnectionOptions.IdentifierMode?
    let opensEditor: Bool
    // Set when the Local Network switch in Settings is, or may be, what refused the dial.
    let localNetwork: LocalNetworkIssue?

    init(
        category: AppErrorCategory,
        title: String,
        message: String,
        recovery: String?,
        underlying: Error?,
        suggestedOracleMode: OracleConnectionOptions.IdentifierMode? = nil,
        opensEditor: Bool = false,
        localNetwork: LocalNetworkIssue? = nil
    ) {
        self.category = category
        self.title = title
        self.message = message
        self.recovery = recovery
        self.underlying = underlying
        self.suggestedOracleMode = suggestedOracleMode
        self.opensEditor = opensEditor
        self.localNetwork = localNetwork
    }

    var errorDescription: String? { message }
}

nonisolated extension AppError {
    // The device refuses these before any network work, so a second attempt fails the same way.
    var canRetry: Bool {
        switch underlying as? ConnectionError {
        case .driverNotFound?, .localSocketNotSupported?, .kerberosNotSupported?, .sslModeNotSupported?,
             .connectionTypeNotSupported?, .instancePortUnknownOverSSH?:
            return false
        default:
            return true
        }
    }
}

// MARK: - Error Context

nonisolated struct ErrorContext: Sendable {
    let operation: String
    let databaseType: DatabaseType?
    let host: String?
    let sshEnabled: Bool
    let signsInWithIAM: Bool

    init(
        operation: String,
        databaseType: DatabaseType? = nil,
        host: String? = nil,
        sshEnabled: Bool = false,
        signsInWithIAM: Bool = false
    ) {
        self.operation = operation
        self.databaseType = databaseType
        self.host = host
        self.sshEnabled = sshEnabled
        self.signsInWithIAM = signsInWithIAM
    }

    var isConnecting: Bool {
        ["connect", "reconnect", "testConnection"].contains(operation)
    }

    // For an error no rule below names: at least what was being done.
    var failureTitle: String {
        if isConnecting { return String(localized: "Couldn't Connect") }
        return switch operation {
        case "loadRows", "loadData", "loadPage": String(localized: "Couldn't Load the Rows")
        case "loadKeyContents": String(localized: "Couldn't Load the Key")
        case "loadStructure": String(localized: "Couldn't Load the Structure")
        case "executeQuery": String(localized: "Couldn't Run the Query")
        case "saveChanges": String(localized: "Couldn't Save the Row")
        case "insertRow": String(localized: "Couldn't Add the Row")
        case "deleteRow": String(localized: "Couldn't Delete the Row")
        case "checkRowKey": String(localized: "Couldn't Check the Row's Key")
        case "exportRows": String(localized: "Couldn't Export the Rows")
        default: String(localized: "Couldn't Complete the Action")
        }
    }
}

// MARK: - Error Classifier

nonisolated enum ErrorClassifier {
    private static let logger = Logger(subsystem: "com.TablePro", category: "Error")

    /// ORA-12514 and ORA-12505 each name the identifier kind the listener was
    /// given, so the failure itself says which mode was wrong.
    static func oracleIdentifierMismatch(_ lowercasedMessage: String, error: Error) -> AppError? {
        if lowercasedMessage.contains("ora-12514") {
            return AppError(
                category: .config,
                title: String(localized: "Service Name Not Found"),
                message: error.localizedDescription,
                recovery: String(localized: "The listener does not know this service name. Check it with your DBA, or switch to SID if this is an older database."),
                underlying: error,
                suggestedOracleMode: .sid
            )
        }
        if lowercasedMessage.contains("ora-12505") {
            return AppError(
                category: .config,
                title: String(localized: "SID Not Found"),
                message: error.localizedDescription,
                recovery: String(localized: "The listener does not know this SID. Databases from 12c onward are usually reached by service name instead."),
                underlying: error,
                suggestedOracleMode: .service
            )
        }
        return nil
    }

    static func classify(_ error: Error, context: ErrorContext) -> AppError {
        let message = error.localizedDescription.lowercased()

        logger.error("[\(context.operation, privacy: .public)] \(error.localizedDescription, privacy: .private)")

        if let fileError = error as? LocalDatabaseFileError {
            return AppError(
                category: .config,
                title: String(localized: "Database File Unavailable"),
                message: fileError.localizedDescription,
                recovery: fileError.recoverySuggestion,
                underlying: error
            )
        }

        if let connectionError = error as? ConnectionError {
            return connectionFailure(connectionError)
        }

        if let signInError = signInFailure(error, context: context) {
            return signInError
        }

        if let tlsError = error as? SSLHandshakeError {
            return tlsFailure(tlsError)
        }

        if let tunnelError = error as? SSHTunnelError, let classified = sshTunnelFailure(tunnelError) {
            return classified
        }

        if let redisError = error as? RedisError, let classified = redisFailure(redisError, context: context) {
            return classified
        }

        if error is LocalNetworkPermissionError {
            return AppError(
                category: .network,
                title: String(localized: "Local Network Access Required"),
                message: error.localizedDescription,
                recovery: String(localized: "Open Settings > Privacy & Security > Local Network and turn TablePro on, then try again."),
                underlying: error,
                localNetwork: .blocked
            )
        }

        if context.databaseType == .oracle, let mismatch = oracleIdentifierMismatch(message, error: error) {
            return mismatch
        }

        if context.databaseType?.connectionMode == .apiOnly, isAPICredentialFailure(error) {
            return auth(error, context: context)
        }

        let host = context.host ?? ""
        let mayUseLocalNetwork = context.sshEnabled || LocalNetworkPermission.mayBeLocalNetworkHost(host)
        let timedOut = message.contains("timeout") || message.contains("timed out") || message.contains("operation timed out") || message.contains("system error: 60")
        if mayUseLocalNetwork && timedOut {
            return network(error, context: context)
        }

        if message.contains("ssh") || message.contains("tunnel") || message.contains("handshake") {
            return ssh(error, context: context)
        }

        // Auth errors
        if message.contains("authentication") || message.contains("password") ||
            message.contains("denied") || message.contains("credential") ||
            message.contains("permission") || message.contains("access denied") ||
            message.contains("fe_sendauth")
        {
            return auth(error, context: context)
        }

        // Network errors
        if message.contains("timeout") || message.contains("timed out") ||
            message.contains("connection refused") || message.contains("unreachable") ||
            message.contains("network") || message.contains("could not connect") ||
            message.contains("no route") || message.contains("connection reset")
        {
            return network(error, context: context)
        }

        // Query errors. A dial runs no query of the person's: there, a database or a role is what "does not exist".
        if !context.isConnecting, message.contains("syntax") || message.contains("no such table") ||
            message.contains("does not exist") || message.contains("constraint") ||
            message.contains("duplicate") || message.contains("violation") ||
            message.contains("unknown column")
        {
            return query(error, context: context)
        }

        // Config errors
        if message.contains("not found") || message.contains("unsupported") ||
            message.contains("invalid") || message.contains("no driver")
        {
            return config(error, context: context)
        }

        // Default
        return AppError(
            category: .system,
            title: context.failureTitle,
            message: error.localizedDescription,
            recovery: nil,
            underlying: error
        )
    }

    // By case, never by text: the substring rules read a name the user typed, such as "Prod Tunnel".
    static func connectionFailure(_ error: ConnectionError) -> AppError {
        switch error {
        case .previousSessionStillClosing:
            return AppError(
                category: .system,
                title: String(localized: "Still Closing"),
                message: String(localized: "The previous session has not finished closing."),
                recovery: String(localized: "Try again in a moment."),
                underlying: error
            )
        case .driverNotFound:
            return AppError(
                category: .config,
                title: String(localized: "Opens on Mac Only"),
                message: error.localizedDescription,
                recovery: String(localized: "Open it in TablePro on your Mac."),
                underlying: error
            )
        case .notConnected:
            return AppError(
                category: .system,
                title: String(localized: "Not Connected"),
                message: error.localizedDescription,
                recovery: String(localized: "Reconnect and try again."),
                underlying: error
            )
        case .sshNotSupported:
            return AppError(
                category: .config,
                title: String(localized: "SSH Unavailable"),
                message: error.localizedDescription,
                recovery: String(localized: "Turn off the SSH tunnel for this connection."),
                underlying: error
            )
        case .localSocketNotSupported:
            return AppError(
                category: .config,
                title: String(localized: "Socket Unavailable"),
                message: error.localizedDescription,
                recovery: String(localized: "Open it on the Mac, or change it there to connect by host and port."),
                underlying: error
            )
        case .kerberosNotSupported:
            return AppError(
                category: .config,
                title: String(localized: "Kerberos Unavailable"),
                message: error.localizedDescription,
                recovery: String(localized: "Open it on the Mac, or change it there to sign in with a password."),
                underlying: error
            )
        case .instancePortUnknownOverSSH:
            return AppError(
                category: .config,
                title: String(localized: "Port Needed"),
                message: error.localizedDescription,
                recovery: nil,
                underlying: error
            )
        case .connectionTypeNotSupported:
            return AppError(
                category: .config,
                title: String(localized: "Connection Type Unavailable"),
                message: error.localizedDescription,
                recovery: String(localized: "Open it in TablePro on the Mac, or change its Connection Type there to Local File."),
                underlying: error
            )
        case .sslModeNotSupported:
            return AppError(
                category: .config,
                title: String(localized: "SSL Mode Unavailable"),
                message: error.localizedDescription,
                recovery: String(localized: "Choose another SSL mode in the connection's settings, or open it on the Mac."),
                underlying: error,
                opensEditor: true
            )
        }
    }

    /// A Redis reply is read by its error class, never by its words, because the server echoes the
    /// user's own arguments back: `FOO password` answers `ERR unknown command 'FOO', with args
    /// beginning with: 'password'`. A transport or setup failure returns nil and is read as text.
    private static func redisFailure(_ error: RedisError, context: ErrorContext) -> AppError? {
        switch error {
        case .authenticationFailed, .sessionUnverified(.unauthenticated):
            return auth(error, context: context)
        case .queryFailed(let serverMessage), .sessionUnverified(.refused(let serverMessage)):
            return redisReplyFailure(error, serverMessage: serverMessage, context: context)
        case .commandQueued:
            return redisQueryFailure(error)
        case .notConnected:
            return AppError(
                category: .system,
                title: String(localized: "Not Connected"),
                message: error.localizedDescription,
                recovery: String(localized: "Reconnect and try again."),
                underlying: error
            )
        case .keyNotFound:
            return AppError(
                category: .query,
                title: String(localized: "Key Not Found"),
                message: error.localizedDescription,
                recovery: String(localized: "Pull down on the key list to refresh it."),
                underlying: error
            )
        case .keyTypeNotBrowsable:
            return AppError(
                category: .config,
                title: String(localized: "Unsupported Key Type"),
                message: error.localizedDescription,
                recovery: String(localized: "Read it with a command in Query."),
                underlying: error
            )
        case .sessionUnverified(.established), .connectionFailed, .unsupported:
            return nil
        }
    }

    private static func redisReplyFailure(_ error: RedisError, serverMessage: String, context: ErrorContext) -> AppError {
        switch RedisConnectProbe.errorClass(of: serverMessage) {
        case "NOAUTH", "WRONGPASS":
            return auth(error, context: context)
        case "NOPERM":
            return permissionDenied(error)
        default:
            return redisQueryFailure(error)
        }
    }

    private static func redisQueryFailure(_ error: RedisError) -> AppError {
        AppError(
            category: .query,
            title: String(localized: "Query Error"),
            message: error.localizedDescription,
            recovery: nil,
            underlying: error
        )
    }

    private static func permissionDenied(_ error: Error) -> AppError {
        AppError(
            category: .permission,
            title: String(localized: "Permission Denied"),
            message: error.localizedDescription,
            recovery: String(
                localized: "This connection's Redis user is not allowed to run this command or reach this key. Ask an administrator to grant it in the user's ACL."
            ),
            underlying: error
        )
    }

    private static func ssh(_ error: Error, context: ErrorContext) -> AppError {
        let msg = error.localizedDescription
        let recovery: String

        if msg.lowercased().contains("authentication") || msg.lowercased().contains("key") {
            recovery = String(localized: "Check your SSH username, password, or private key.")
        } else if msg.lowercased().contains("handshake") {
            recovery = String(localized: "The SSH server may be unreachable or running a different protocol.")
        } else if msg.lowercased().contains("channel") {
            recovery = String(localized: "The SSH tunnel connected but could not forward to the database port.")
        } else {
            recovery = String(localized: "Check your SSH host, port, and credentials.")
        }

        return AppError(
            category: .ssh,
            title: String(localized: "SSH Tunnel Failed"),
            message: msg,
            recovery: recovery,
            underlying: error
        )
    }

    // The plugin's text is localized, so the English substring rules in `classify` miss it in another language: its
    // two missing-field errors are matched whole, and a refused request by its status.
    private static func isAPICredentialFailure(_ error: Error) -> Bool {
        if let httpError = error as? D1HttpError, let status = httpError.statusCode {
            return status == 401 || status == 403
        }
        let message = error.localizedDescription
        return message == String(localized: "API Token is required") || message == String(localized: "Account ID is required")
    }

    private static func auth(_ error: Error, context: ErrorContext) -> AppError {
        let dbName = context.databaseType?.rawValue ?? String(localized: "Database")
        let recovery: String
        if context.signsInWithIAM {
            recovery = String(localized: "This connection signs in with IAM, not a password. Check that the database user is set up for IAM sign-in.")
        } else if context.databaseType?.connectionMode == .apiOnly {
            // An engine reached through an API signs in with a token for an account, never a username.
            recovery = String(localized: "Check the API token and account of this connection.")
        } else {
            recovery = String(format: String(localized: "Check your %@ username and password."), dbName)
        }
        return AppError(
            category: .auth,
            title: String(localized: "Authentication Failed"),
            message: error.localizedDescription,
            recovery: recovery,
            underlying: error
        )
    }

    private static func network(_ error: Error, context: ErrorContext) -> AppError {
        let msg = error.localizedDescription
        let lowered = msg.lowercased()
        let recovery: String

        let isTimeout = lowered.contains("timeout") || lowered.contains("timed out") || lowered.contains("operation timed out") || lowered.contains("system error: 60")
        let host = context.host ?? ""
        let mayUseLocalNetwork = context.sshEnabled || LocalNetworkPermission.mayBeLocalNetworkHost(host)

        if isTimeout && mayUseLocalNetwork {
            recovery = String(localized: "Local Network access may be blocked. Open Settings > Privacy & Security > Local Network and turn TablePro on.")
        } else if isTimeout {
            recovery = String(localized: "The server is not responding. Check the host and port.")
        } else if lowered.contains("refused") {
            recovery = String(localized: "Connection refused. The server may not be running or the port is incorrect.")
        } else {
            recovery = String(localized: "Check your network connection and server availability.")
        }

        return AppError(
            category: .network,
            title: String(localized: "Connection Failed"),
            message: msg,
            recovery: recovery,
            underlying: error,
            localNetwork: isTimeout && mayUseLocalNetwork ? .suspected : nil
        )
    }

    private static func query(_ error: Error, context: ErrorContext) -> AppError {
        let msg = error.localizedDescription
        let recovery: String

        if msg.lowercased().contains("syntax") {
            recovery = String(localized: "Check your SQL syntax.")
        } else if msg.lowercased().contains("constraint") || msg.lowercased().contains("duplicate") {
            recovery = String(localized: "The operation violates a database constraint.")
        } else if msg.lowercased().contains("no such table") || msg.lowercased().contains("does not exist") {
            recovery = String(localized: "The table or column does not exist.")
        } else {
            recovery = String(localized: "Check your query and try again.")
        }

        return AppError(
            category: .query,
            title: String(localized: "Query Error"),
            message: msg,
            recovery: recovery,
            underlying: error
        )
    }

    private static func config(_ error: Error, context: ErrorContext) -> AppError {
        AppError(
            category: .config,
            title: String(localized: "Configuration Error"),
            message: error.localizedDescription,
            recovery: String(localized: "Check your connection settings."),
            underlying: error
        )
    }
}
