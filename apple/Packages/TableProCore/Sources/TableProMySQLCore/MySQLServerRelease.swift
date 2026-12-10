import Foundation

// The release in what a MySQL-wire server reports, without the build or distribution text after it.
public enum MySQLServerRelease {
    // MariaDB before 11.0 opens its handshake with this for old replication clients: "5.5.5-10.11.6-MariaDB-log".
    private static let replicationPrefix = "5.5.5-"

    // "8.0.35-0ubuntu0.22.04.1" is 8.0.35 and "10.11.6-MariaDB-0+deb12u1-log" is 10.11.6.
    public static func version(fromBanner banner: String) -> String? {
        var text = Substring(banner.trimmingCharacters(in: .whitespaces))
        if text.hasPrefix(replicationPrefix), text.lowercased().contains("mariadb") {
            text = text.dropFirst(replicationPrefix.count)
        }
        return release(in: text)
    }

    // Databend's own release follows the MySQL number it answers with: "8.0.90-v1.2.881-ca29960f5c(rust-1.94.0-...)".
    public static func databendVersion(fromBanner banner: String) -> String? {
        let parts = banner.split(separator: "-", maxSplits: 2, omittingEmptySubsequences: false)
        guard parts.count > 1, parts[1].first == "v" else { return nil }
        return release(in: parts[1].dropFirst())
    }

    // The leading dotted number: "3.3.5-5f0b3d9" is 3.3.5, "4.2.1.0 (r100...)" is 4.2.1.0.
    public static func release(in text: Substring) -> String? {
        let number = text.prefix { $0.isNumber || $0 == "." }.trimmingCharacters(in: CharacterSet(charactersIn: "."))
        return number.first?.isNumber == true ? number : nil
    }
}
