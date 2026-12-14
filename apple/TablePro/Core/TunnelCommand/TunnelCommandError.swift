//
//  TunnelCommandError.swift
//  TablePro
//

import Foundation

enum TunnelCommandError: Error, LocalizedError, Equatable {
    case commandEmpty
    case missingLocalPortPlaceholder
    case unbalancedQuote
    case executableNotFound(String)
    case sharedRowExecutableNotFound(String)
    case noAvailablePort
    case startupFailed(stderrTail: String)
    case readinessTimeout(stderrTail: String)
    case storeNotTrusted
    case ssmTargetNotFound(tagKey: String, tagValue: String, region: String)
    case ssmTargetOffline(tagKey: String, tagValue: String, nodes: [SSMManagedNode])
    case ssmLookupDenied(stderrTail: String)
    case ssmLookupFailed(tagKey: String, tagValue: String, detail: String)

    var errorDescription: String? {
        switch self {
        case .commandEmpty:
            return String(localized: "This connection has no tunnel command to run.")
        case .missingLocalPortPlaceholder:
            return String(
                format: String(localized: "The tunnel command must contain %@, where the local port goes."),
                TunnelCommandLine.localPortPlaceholder
            )
        case .unbalancedQuote:
            return String(localized: "The tunnel command has an unclosed quote.")
        case .executableNotFound(let name), .sharedRowExecutableNotFound(let name):
            return String(format: String(localized: "%@ was not found."), name)
        case .noAvailablePort:
            return String(localized: "No local port was free for the tunnel.")
        case .startupFailed(let tail):
            return tail.isEmpty
                ? String(localized: "The tunnel command exited before the port was open.")
                : String(
                    format: String(localized: "The tunnel command exited before the port was open:\n\n%@"),
                    tail
                )
        case .readinessTimeout(let tail):
            return tail.isEmpty
                ? String(localized: "The tunnel command did not open its local port in time.")
                : String(
                    format: String(localized: "The tunnel command did not open its local port in time:\n\n%@"),
                    tail
                )
        case .storeNotTrusted:
            return String(localized: """
                Your connections file was changed outside TablePro, so this connection's tunnel \
                command was not run. Open the connection and save it again to confirm the change.
                """)
        case .ssmTargetNotFound(let key, let value, let region):
            return region.isEmpty
                ? String(
                    format: String(localized: "No instance tagged %1$@ = %2$@ is registered with Systems Manager."),
                    key,
                    value
                )
                : String(
                    format: String(localized: "No instance tagged %1$@ = %2$@ is registered with Systems Manager in %3$@."),
                    key,
                    value,
                    region
                )
        case .ssmTargetOffline(let key, let value, let nodes):
            return String(
                format: String(localized: "No EC2 instance tagged %1$@ = %2$@ is online in Systems Manager, which lists %3$@."),
                key,
                value,
                nodes.map(\.statusDescription).joined(separator: ", ")
            )
        case .ssmLookupDenied:
            return String(localized: "Your AWS identity cannot list Systems Manager instances.")
        case .ssmLookupFailed(let key, let value, let detail):
            return detail.isEmpty
                ? String(format: String(localized: "The instance tagged %1$@ = %2$@ could not be looked up."), key, value)
                : String(
                    format: String(localized: "The instance tagged %1$@ = %2$@ could not be looked up:\n\n%3$@"),
                    key,
                    value,
                    detail
                )
        }
    }

    var failureReason: String? {
        guard case .ssmLookupDenied(let tail) = self, !tail.isEmpty else { return nil }
        return tail
    }

    var recoverySuggestion: String? {
        switch self {
        case .executableNotFound(let name):
            guard !name.contains("/") else { return String(localized: "Check the path in the connection.") }
            return Self.naming(
                String(localized: "Give its full path in the connection, or put its folder on your login shell's PATH.")
            )
        case .sharedRowExecutableNotFound:
            return Self.naming(
                String(localized: "A shared connection cannot name its path, so put its folder on your login shell's PATH.")
            )
        case .startupFailed, .readinessTimeout, .ssmLookupFailed:
            return String(localized: "Run the command in Terminal to see what it reports.")
        case .ssmTargetNotFound:
            return String(localized: """
                Check the tag, the AWS profile and the region. A new instance shows up once its SSM Agent has \
                registered.
                """)
        case .ssmTargetOffline:
            return String(localized: "Start the instance or wait for its SSM Agent to reconnect.")
        case .ssmLookupDenied:
            return String(localized: "Ask for the ssm:DescribeInstanceInformation permission, or use the instance ID.")
        default:
            return nil
        }
    }

    // The folders a lookup reads, once the login shell's PATH is known; a message never waits for it.
    private static func naming(_ advice: String) -> String {
        guard let path = ShellEnvironmentService.shared.lastKnown?.path, !path.isEmpty else { return advice }
        let folders = path.split(separator: ":")
            .map { (String($0) as NSString).abbreviatingWithTildeInPath }
            .formatted(.list(type: .and))
        return String(format: String(localized: "Looked for it in %@."), folders) + " " + advice
    }
}
