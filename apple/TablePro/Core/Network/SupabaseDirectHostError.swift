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
                IPv4 add-on, and this network may not support IPv6. The same happens when the project is paused, the \
                host name is mistyped, or this Mac is offline.
                """
            ),
            host
        )
    }

    internal var recoverySuggestion: String? {
        String(
            localized: """
            In the Supabase dashboard, check that the project isn't paused. Then click Connect, choose Session pooler, \
            and use the host, port and username it shows.
            """
        )
    }

    // libpq reports these in its own words with no SQLSTATE. A connect that ran out of time is left out: the host may have
    // answered and stalled during sign-in, and the error doesn't say.
    private static let failurePhrases = [
        "could not translate host name", "nodename nor servname", "no route to host", "network is unreachable",
        "can't assign requested address", "failed: operation timed out",
    ]

    private static func isAddressOrRoutingFailure(_ error: any Error) -> Bool {
        let driverError = error as? any PluginDriverError
        guard driverError?.pluginSqlState == nil else { return false }
        let message = (driverError?.pluginErrorMessage ?? error.localizedDescription).lowercased()
        return !message.contains("fatal:") && failurePhrases.contains { message.contains($0) }
    }
}
