import Foundation

// The shortest text that names the same FLOAT, laid out as the server prints one: plain up to 15 digits either side of
// the point, else `1.5e20`. The server's own text stops at six digits (FLT_DIG in its `strings/dtoa.cc`).
nonisolated public enum MySQLFloatText {
    private static let plainDigits = 15

    public static func text(of value: Float, zerofillWidth: Int = 0) -> String {
        guard value.isFinite else { return String(describing: value) }
        let text = (value.sign == .minus ? "-" : "") + unsignedText(of: value.magnitude)
        return String(repeating: "0", count: max(0, zerofillWidth - text.utf8.count)) + text
    }

    private static func unsignedText(of value: Float) -> String {
        guard value != 0 else { return "0" }
        let (digits, point) = shortestDigits(of: value)
        guard (1 - plainDigits ... plainDigits).contains(point) else {
            let fraction = digits.dropFirst()
            return "\(digits.prefix(1))\(fraction.isEmpty ? "" : ".")\(fraction)e\(point - 1)"
        }
        if point <= 0 { return "0." + String(repeating: "0", count: -point) + digits }
        guard digits.utf8.count > point else {
            return digits + String(repeating: "0", count: point - digits.utf8.count)
        }
        return "\(digits.prefix(point)).\(digits.dropFirst(point))"
    }

    // The value is `0.<digits>` times ten to the power of `point`. `Float.description` gives the shortest digits.
    private static func shortestDigits(of value: Float) -> (digits: String, point: Int) {
        // Swift rounds the largest FLOAT up to 3.4028235e38, which the server refuses as out of range.
        guard value != .greatestFiniteMagnitude else { return ("34028234", 39) }
        let parts = value.description.split(separator: "e", maxSplits: 1)
        let mantissa = parts[0].split(separator: ".", maxSplits: 1, omittingEmptySubsequences: false)
        let exponent = parts.count > 1 ? Int(parts[1]) ?? 0 : 0
        let fraction = mantissa.count > 1 ? mantissa[1] : ""
        let written = String(mantissa[0]) + fraction
        let leadingZeros = written.prefix { $0 == "0" }.count
        var digits = written.dropFirst(leadingZeros)
        while digits.last == "0" { digits.removeLast() }
        return (String(digits), mantissa[0].count - leadingZeros + exponent)
    }
}
