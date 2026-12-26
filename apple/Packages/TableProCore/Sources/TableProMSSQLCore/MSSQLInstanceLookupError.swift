import Foundation

public enum MSSQLInstanceLookupError: LocalizedError, Sendable, Equatable {
    case invalidName
    case hostNotFound(String)
    // Browser stays silent about a name it does not know, so a wrong name, a stopped service and a blocked port look alike.
    case noAnswer(host: String, instance: String)
    case tcpDisabled(host: String, instance: String)

    public var errorDescription: String? {
        switch self {
        case .invalidName:
            return String(localized: """
                The name after the backslash is not a SQL Server instance name. Correct it, enter the instance's real \
                port, or remove the backslash and the name if it listens on 1433.
                """)
        case .hostNotFound(let host):
            return String(format: String(localized: "The host %@ could not be found."), host)
        case .noAnswer(let host, let instance):
            return String(
                format: String(localized: """
                    %1$@ did not say which port %2$@ uses. Check the instance name, that the SQL Server Browser service \
                    is running, and that the firewall allows UDP port 1434. You can also enter the instance's \
                    real port, or remove the backslash and the name if it listens on 1433.
                    """),
                host,
                instance
            )
        case .tcpDisabled(let host, let instance):
            return String(
                format: String(localized: """
                    %1$@ on %2$@ does not accept TCP/IP connections. Turn on TCP/IP for it in SQL Server Configuration \
                    Manager, then restart the instance.
                    """),
                instance,
                host
            )
        }
    }
}
