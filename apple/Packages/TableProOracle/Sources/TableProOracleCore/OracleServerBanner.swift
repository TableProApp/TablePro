import Foundation

public enum OracleServerBanner {
    // V$VERSION's BANNER as the server wrote it. A 60-character cut left
    // "Oracle Database 21c Express Edition Release 21.0.0.0.0 - Pro".
    public static func text(from banner: String) -> String? {
        let line = banner.split(whereSeparator: \.isNewline).first?.trimmingCharacters(in: .whitespaces)
        return line?.isEmpty == false ? line : nil
    }
}
