import Foundation

// MySQL sends a FLOAT with no declared decimals as six digits of text. It compares one with a literal as doubles, so
// even all of a FLOAT's own digits find no row.
nonisolated public enum MySQLFloatColumn {
    private static let widePrefix = "tablepro_whole_float_"

    // By the catalog's name for the type, such as `float`, `float unsigned` or `float(7,2)`.
    public static func isFloat(typeName: String) -> Bool {
        words(of: typeName).first?.prefix { $0 != "(" } == "float"
    }

    // `float(7,2)` prints both of its decimals, so the server sends all of it.
    public static func isCut(typeName: String) -> Bool {
        words(of: typeName).first == "float"
    }

    // The column a read adds beside a cut one, holding the same value as a DOUBLE, which the server prints in full.
    public static func wideName(of column: String) -> String {
        widePrefix + column
    }

    public static func column(ofWideName name: String) -> String? {
        let scalars = name.unicodeScalars
        guard scalars.starts(with: widePrefix.unicodeScalars) else { return nil }
        return String(scalars.dropFirst(widePrefix.unicodeScalars.count))
    }

    // The value a row holds, from the text it was shown as: `3.1415927` finds no row and `3.1415927410125732` does.
    // FLOAT(M,D) prints its D decimals past the digits that name the FLOAT, so its text is rounded back to one.
    public static func shownValue(_ text: String, typeName: String) -> String? {
        isCut(typeName: typeName) ? typedValue(text, typeName: typeName) : float(text).map { Double($0).description }
    }

    // Only for a value that names a FLOAT. 16777217 has none, and rounding it to 16777216 would find rows below it.
    public static func typedValue(_ text: String, typeName: String) -> String? {
        guard let float = float(text), let typed = Double(text) else { return nil }
        // The largest FLOAT is shown as MySQL's 3.4028234e38, where Swift prints a number above every FLOAT.
        let isShown = float.magnitude == .greatestFiniteMagnitude
            ? typed.magnitude == 3.4028234e38 : Double(float.description) == typed
        return isShown || isPrinted(text, of: float, typeName: typeName) ? Double(float).description : nil
    }

    // FLOAT(20,10) shows 3.1415927 as `3.1415927410`, with zeros in front under ZEROFILL.
    private static func isPrinted(_ text: String, of float: Float, typeName: String) -> Bool {
        let scale = typeName.split(separator: ",").dropFirst().first.flatMap { Int($0.prefix { $0.isNumber }) }
        guard let scale else { return false }
        return String(format: "%.*f", scale, Double(float)).drop { $0 == "0" } == text.drop { $0 == "0" }
    }

    // Swift also reads `inf`, `nan` and `0x1p3`, which MySQL does not.
    private static func float(_ text: String) -> Float? {
        guard !text.utf8.contains(where: { $0 | 0x20 == UInt8(ascii: "x") }) else { return nil }
        return Float(text).flatMap { $0.isFinite ? $0 : nil }
    }

    private static func words(of typeName: String) -> [Substring] {
        typeName.lowercased().split(whereSeparator: \.isWhitespace)
    }
}
