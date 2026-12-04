import Foundation

// The release a PostgreSQL-wire server names, without what a packager or a fork adds around it.
public enum PostgreSQLServerRelease {
    // `server_version` is PG_VERSION, which a distribution package extends after a space:
    // "16.4 (Debian 16.4-1.pgdg120+1)". A beta keeps its own word, "18beta1", which the numeric form reads as 18.0.
    public static func version(fromSetting setting: String) -> String? {
        let release = setting.trimmingCharacters(in: .whitespacesAndNewlines).prefix { !$0.isWhitespace }
        return release.isEmpty ? nil : String(release)
    }

    // Redshift's `server_version` is the 8.0.2 it forked from. Its own build closes `version()`:
    // "PostgreSQL 8.0.2 on i686-pc-linux-gnu, compiled by GCC gcc (GCC) 3.4.2 20041017 (Red Hat 3.4.2-6.fc3), Redshift 1.0.77467".
    public static func redshiftVersion(fromVersionText text: String) -> String? {
        guard let marker = text.range(of: "Redshift ", options: .backwards) else { return nil }
        return releaseNumber(at: text[marker.upperBound...])
    }

    // "CockroachDB CCL v24.1.0 (aarch64-apple-darwin21.2, built 2024/05/15 13:58:33, go1.22.2)"
    public static func cockroachVersion(fromVersionText text: String) -> String? {
        guard text.hasPrefix("CockroachDB") else { return nil }
        let token = text.split(whereSeparator: \.isWhitespace).first { word in
            word.count > 1 && word.first == "v" && word.dropFirst().first?.isNumber == true
        }
        return token.map { String($0.dropFirst()) }
    }

    // KingbaseES reports the PostgreSQL release it is built on in `server_version`, and its own in `version()`:
    // "KingbaseES V008R006C008B0014 on x86_64-pc-linux-gnu, compiled by gcc (GCC) 4.8.5 20150623, 64-bit".
    public static func kingbaseVersion(fromVersionText text: String) -> String? {
        let words = text.split(whereSeparator: \.isWhitespace)
        guard words.count > 1, words[0] == "KingbaseES", words[1].first?.isLetter == true,
              words[1].contains(where: \.isNumber) else { return nil }
        return String(words[1])
    }

    private static func releaseNumber(at text: Substring) -> String? {
        let release = text.prefix { $0.isNumber || $0 == "." }.trimmingCharacters(in: CharacterSet(charactersIn: "."))
        return release.isEmpty ? nil : release
    }
}
