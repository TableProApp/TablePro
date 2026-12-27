// SQL*Plus reads a file by the line, a line of a string too: one that ends in `;` ends the statement, the next is a
// command, and one that starts with `@` is replaced by the file it names. So the line breaks go in as characters the
// value does not have, which TRANSLATE turns back; one CHR(10) for each would take the server seconds to parse.
public enum OracleTextLiteral {
    // SQL*Plus also refuses a long line, and the quotes in a piece can double it.
    private static let pieceBytes = 2_000
    private static let markers: [Unicode.Scalar] = Array("|~^`#$%@!?*+=<>:_".unicodeScalars)
    private static let hidden: [Unicode.Scalar] = ["\n", "\r", "\0"]

    // Nil for a value on one line, whose plain literal is already safe. No more bytes than the plain literal stores, so
    // what fit the 4,000 of a literal still does.
    public static func withoutLineBreaks(_ value: String) -> String? {
        guard value.utf8.contains(where: { $0 == 0x0A || $0 == 0x0D || $0 == 0 }) else { return nil }
        return "\n" + pieces(of: Array(value.unicodeScalars)).map(oneLine).joined(separator: "\n||") + "\n"
    }

    private static func pieces(of scalars: [Unicode.Scalar]) -> [ArraySlice<Unicode.Scalar>] {
        var pieces: [ArraySlice<Unicode.Scalar>] = []
        var start = 0
        var bytes = 0
        for (index, scalar) in scalars.enumerated() {
            let width = UTF8.width(scalar)
            if bytes + width > pieceBytes {
                pieces.append(scalars[start ..< index])
                start = index
                bytes = 0
            }
            bytes += width
        }
        pieces.append(scalars[start...])
        return pieces
    }

    private static func oneLine(_ piece: ArraySlice<Unicode.Scalar>) -> String {
        let held = Set(piece)
        let breaks = hidden.filter(held.contains)
        guard !breaks.isEmpty else { return literal(piece) }
        let free = markers.filter { !held.contains($0) }.prefix(breaks.count)
        guard free.count == breaks.count else {
            let middle = piece.startIndex + piece.count / 2
            return oneLine(piece[..<middle]) + "||" + oneLine(piece[middle...])
        }
        let markerOf = Dictionary(uniqueKeysWithValues: zip(breaks, free))
        let codes = breaks.map { "CHR(\($0.value))" }.joined(separator: "||")
        let from = String(String.UnicodeScalarView(free))
        return "TRANSLATE(\(literal(piece.map { markerOf[$0] ?? $0 }[...])), '\(from)', \(codes))"
    }

    private static func literal(_ scalars: ArraySlice<Unicode.Scalar>) -> String {
        SQLQuoting.stringLiteral(String(String.UnicodeScalarView(scalars)))
    }
}
