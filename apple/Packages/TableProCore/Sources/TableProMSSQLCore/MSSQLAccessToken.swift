import Foundation

public enum MSSQLAccessToken {
    // A token is one word of ASCII. Anything else is most often the JSON a command printed around it.
    public static func validated(_ raw: String) throws -> String {
        let token = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !token.isEmpty else {
            throw MSSQLCoreError.connectionFailed(String(localized: "Enter a Microsoft Entra ID access token."))
        }
        guard token.utf8.allSatisfy({ (0x21 ... 0x7E).contains($0) && $0 != UInt8(ascii: "\"") }) else {
            throw MSSQLCoreError.connectionFailed(String(
                localized: "This isn't an access token. Enter only the token, without quotes or the JSON around it."
            ))
        }
        return token
    }
}
