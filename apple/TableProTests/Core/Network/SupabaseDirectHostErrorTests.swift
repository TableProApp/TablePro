import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

struct SupabaseDirectHostErrorTests {
    private static let host = "db.abcdefghijklmnopqrst.supabase.co"

    private struct DriverFailure: PluginDriverError {
        let message: String
        var sqlState: String?

        var pluginErrorMessage: String { message }
        var pluginSqlState: String? { sqlState }
    }

    @Test("an address or routing failure names the session pooler", arguments: [
        "could not translate host name \"\(host)\" to address: nodename nor servname provided, or not known",
        "connection to server at \"\(host)\" (2a05:d014::1), port 5432 failed: No route to host",
        "connection to server at \"\(host)\" (2a05:d014::1), port 5432 failed: Network is unreachable",
        "connection to server at \"\(host)\" (2a05:d014::1), port 5432 failed: Operation timed out",
    ])
    func routingFailureIsExplained(message: String) throws {
        let error = try #require(SupabaseDirectHostError(explaining: DriverFailure(message: message), hosts: [Self.host]))

        let info = ConnectionFailureClassifier.info(for: error)

        #expect(info.message.contains(Self.host))
        #expect(info.recoverySuggestion?.contains("Session pooler") == true)
        #expect(info.recoverySuggestion?.contains("paused") == true)
        #expect(info.details == message)
        #expect(ConnectionFailureClassifier.recoveryAction(for: error) == .editConnection)
        #expect(!ConnectionFailureClassifier.isAuthenticationFailure(error))
    }

    @Test("a server that answered keeps its own error", arguments: [
        DriverFailure(message: "password authentication failed for user \"postgres\"", sqlState: "28P01"),
        DriverFailure(message: "connection to server failed: FATAL:  password authentication failed for user \"postgres\""),
        DriverFailure(message: "FATAL:  Operation timed out"),
        DriverFailure(message: "canceling statement: timeout expired", sqlState: "57014"),
        DriverFailure(message: "connection to server at \"\(host)\", port 5432 failed: Connection refused"),
        DriverFailure(message: "connection to server at \"\(host)\", port 5432 failed: SSL SYSCALL error: Operation timed out"),
        DriverFailure(message: String(localized: "Timed out while connecting to the server")),
    ])
    private func answeredFailureIsKept(error: DriverFailure) {
        #expect(SupabaseDirectHostError(explaining: error, hosts: [Self.host]) == nil)
    }

    @Test("a connect that ran out of time keeps its own error, since the host may have answered")
    func connectTimeoutIsKept() {
        #expect(SupabaseDirectHostError(explaining: ConnectionTimeoutError(endpoint: .database("App"), configuredSeconds: 10), hosts: [Self.host]) == nil)
    }

    @Test("other hosts keep the driver's error", arguments: [
        ["db.example.com"],
        ["aws-0-eu-central-1.pooler.supabase.com"],
        [host, "db.example.com"],
        [],
    ])
    func otherHostsAreLeftAlone(hosts: [String]) {
        #expect(SupabaseDirectHostError(explaining: DriverFailure(message: "No route to host"), hosts: hosts) == nil)
    }
}
