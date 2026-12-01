import Foundation

public enum DamengServerRelease {
    public static let instanceQuery = "SELECT SVR_VERSION FROM SYS.V$INSTANCE"

    // V$INSTANCE's SVR_VERSION names the build, "DM Database Server x64 V8.1.3.62-Build(2024.07.03-234060-20108)ENT",
    // where V$VERSION's first BANNER only says "DM Database Server 64 V8".
    public static func version(fromServerVersion text: String) -> String? {
        guard let range = text.range(of: #"\bV(?=\d)"#, options: .regularExpression) else { return nil }
        let number = text[range.upperBound...].prefix { $0.isNumber || $0 == "." }
        let release = number.trimmingCharacters(in: CharacterSet(charactersIn: "."))
        return release.isEmpty ? nil : release
    }
}
