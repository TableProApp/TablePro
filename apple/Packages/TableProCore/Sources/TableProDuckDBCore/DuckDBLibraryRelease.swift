import Foundation

// `duckdb_library_version()` answers "v2.0.1", and a development build adds a postfix: "v1.2.1-dev123".
public enum DuckDBLibraryRelease {
    public static func version(fromLibraryVersion text: String) -> String? {
        var release = Substring(text.trimmingCharacters(in: .whitespaces))
        if release.first == "v" || release.first == "V" { release = release.dropFirst() }
        let number = release.prefix { $0 != "-" && !$0.isWhitespace }
        return number.first?.isNumber == true ? String(number) : nil
    }
}
