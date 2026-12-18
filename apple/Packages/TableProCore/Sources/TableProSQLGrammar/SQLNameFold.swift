import Foundation

// A name as the loosest server compares it, for every lookup in a list of names a gate refuses or tiers: SQL Server
// ignores the blanks that close a bracketed name and, under a collation without `_WS` or `_AS`, the width and accents
// of a letter, and MariaDB looks `releaſe_lock` up as `RELEASE_LOCK`. In capitals.
enum SQLNameFold {
    static func folded(_ name: String) -> String {
        if name.utf8.allSatisfy({ $0 > 0x20 && $0 < 0x80 }) { return name.uppercased() }
        return StatementBlank.trimming(name)
            .folding(options: [.caseInsensitive, .diacriticInsensitive, .widthInsensitive], locale: nil)
            .uppercased()
    }
}
