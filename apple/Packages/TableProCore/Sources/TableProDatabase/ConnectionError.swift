import Foundation

public enum ConnectionError: Error, LocalizedError, Equatable {
    case driverNotFound(String)
    case notConnected
    case sshNotSupported
    case localSocketNotSupported
    case kerberosNotSupported
    case sslModeNotSupported(mode: String, typeName: String)
    // The Connection Type as the form names it, or as stored when this build has no name for it.
    case connectionTypeNotSupported(String)
    case instancePortUnknownOverSSH
    case previousSessionStillClosing

    public var errorDescription: String? {
        switch self {
        case .driverNotFound(let type):
            return String(format: String(localized: "TablePro on iPhone and iPad can't open %@ connections."), type)
        case .notConnected:
            return String(localized: "Not connected to database")
        case .sshNotSupported:
            return String(localized: "SSH tunneling is not available on this platform")
        case .localSocketNotSupported:
            return String(localized: "This connection uses a socket on a Mac and cannot be opened on iPhone or iPad.")
        case .kerberosNotSupported:
            return String(localized: "This connection signs in with Kerberos, which TablePro on iPhone and iPad can't do.")
        case .sslModeNotSupported(let mode, let typeName):
            return String(
                format: String(localized: "TablePro on iPhone and iPad can't connect to %1$@ with the SSL mode %2$@."),
                typeName,
                mode
            )
        case .connectionTypeNotSupported(let connectionType):
            return String(
                format: String(localized: "This connection's Connection Type is “%@”, which TablePro on iPhone and iPad can't open."),
                connectionType
            )
        case .instancePortUnknownOverSSH:
            return String(localized: """
                An SSH tunnel can't carry the lookup of a SQL Server instance's port. Enter the instance's port, or \
                remove the backslash and the name if it is 1433.
                """)
        case .previousSessionStillClosing:
            return String(localized: "The previous session is still closing")
        }
    }
}
