import Foundation

public enum CassandraContactPoints {
    // The ASCII white space the C driver trims from each entry. Any other padding leaves it a name to resolve.
    private static let padding = CharacterSet(charactersIn: " \t\n\r\u{0B}\u{0C}")

    // The C driver's identity check matches the certificate against the address it dialed, never a name, so a contact
    // point given by name trusts whichever address DNS returns for it.
    public static func firstHostName(in contactPoints: String) -> String? {
        contactPoints.split(separator: ",", omittingEmptySubsequences: false).lazy
            .map { $0.trimmingCharacters(in: padding) }
            .first { !$0.isEmpty && !isIPAddress($0) }
    }

    private static func isIPAddress(_ name: String) -> Bool {
        var ipv4 = in_addr()
        var ipv6 = in6_addr()
        return inet_pton(AF_INET, name, &ipv4) == 1 || inet_pton(AF_INET6, name, &ipv6) == 1
    }
}
