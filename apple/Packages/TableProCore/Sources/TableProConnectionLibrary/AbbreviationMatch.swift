import Foundation

/// Whether typed letters abbreviate a name: "pdb" for "Production DB", "ch" for "ClickHouse".
///
/// The first letter has to start a word. The rest follow in order, anywhere after it.
enum AbbreviationMatch {
    static func matches(_ abbreviation: String, in name: String) -> Bool {
        let letters = Array(name)
        let wanted = abbreviation.map { $0.lowercased() }
        guard let first = wanted.first,
              let start = letters.indices.first(where: { startsWord(at: $0, in: letters) && letters[$0].lowercased() == first })
        else { return false }
        var next = wanted.dropFirst()
        for letter in letters[(start + 1)...] where letter.lowercased() == next.first {
            next = next.dropFirst()
        }
        return next.isEmpty
    }

    private static func startsWord(at index: Int, in letters: [Character]) -> Bool {
        let letter = letters[index]
        guard letter.isLetter || letter.isNumber else { return false }
        guard index > 0 else { return true }
        let previous = letters[index - 1]
        return !(previous.isLetter || previous.isNumber) || (previous.isLowercase && letter.isUppercase)
    }
}
