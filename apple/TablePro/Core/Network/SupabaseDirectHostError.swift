import Foundation
import TableProFFI
import TableProPluginKit

// A Supabase project's direct host has an IPv6 address only, unless the project has the IPv4 add-on. The driver only
// saw an unreachable host, so its error is kept for Copy Details.
internal struct SupabaseDirectHostError: Error, LocalizedError {
    internal let host: String
    internal let underlying: any Error

    internal init?(explaining error: any Error, hosts: [String]) {
        guard let host = hosts.first, hosts.allSatisfy({ isSupabaseDirectHost(host: $0) }),
              Self.isAddressOrRoutingFailure(error)
        else { return nil }
        self.host = host
        underlying = error
    }

    internal var errorDescription: String? {
        String(
            format: String(
                localized: """
                TablePro couldn't reach %@. Supabase gives this host only an IPv6 address unless the project has the \
                IPv4 add-on, and this network may not support IPv6.
                """
            ),
            host
        )
    }

    internal var recoverySuggestion: String? {
        String(
            localized: "In the Supabase dashboard, click Connect, choose Session pooler, and use the host, port and username it shows."
        )
    }

    // libpq reports these in its own words with no SQLSTATE; a server that answered sends one, or a FATAL.
    private static let failurePhrases = [
        "could not translate host name", "nodename nor servname", "no route to host", "network is unreachable",
        "can't assign requested address", "operation timed out", "timeout expired",
    ]

    private static func isAddressOrRoutingFailure(_ error: any Error) -> Bool {
        if error is ConnectionTimeoutError { return true }
        let driverError = error as? any PluginDriverError
        guard driverError?.pluginSqlState == nil else { return false }
        let message = driverError?.pluginErrorMessage ?? error.localizedDescription
        // The PostgreSQL driver's own wording, in the app's language.
        if message == String(localized: "Timed out while connecting to the server") { return true }
        let lowered = message.lowercased()
        return !lowered.contains("fatal:") && failurePhrases.contains { lowered.contains($0) }
    }
}
