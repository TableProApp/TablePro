import Foundation
import os

public struct CSVTypeInferrer {
    public typealias InferredType = InspectorColumnType

    public static let sampleSize = 200

    private static let booleanLiterals: Set<String> = [
        "true", "false", "yes", "no", "t", "f", "y", "n"
    ]

    private static let isoFormatter: OSAllocatedUnfairLock<ISO8601DateFormatter> = {
        let formatter = ISO8601DateFormatter()
        formatter.formatOptions = [.withInternetDateTime]
        return OSAllocatedUnfairLock(uncheckedState: formatter)
    }()

    private static let dateOnlyFormatter: OSAllocatedUnfairLock<ISO8601DateFormatter> = {
        let formatter = ISO8601DateFormatter()
        formatter.formatOptions = [.withFullDate]
        return OSAllocatedUnfairLock(uncheckedState: formatter)
    }()

    public static func infer(column values: [String]) -> InferredType {
        var sample: [String] = []
        sample.reserveCapacity(min(values.count, sampleSize))
        for value in values where !value.isEmpty {
            sample.append(value)
            if sample.count >= sampleSize { break }
        }
        guard !sample.isEmpty else { return .text }

        let numberTypes = sample.map(numberType)
        if numberTypes.allSatisfy({ $0 == .integer }) { return .integer }
        if !numberTypes.contains(nil), sample.allSatisfy(survivesDouble) { return .real }
        if sample.allSatisfy({ booleanLiterals.contains($0.lowercased()) }) { return .boolean }
        if sample.allSatisfy({ isDate($0) }) { return .date }
        return .text
    }

    public static func inferColumns(rows: [[String]], columnCount: Int) -> [InferredType] {
        var result: [InferredType] = []
        result.reserveCapacity(columnCount)
        for col in 0..<columnCount {
            var columnSample: [String] = []
            columnSample.reserveCapacity(min(rows.count, sampleSize))
            for row in rows where col < row.count {
                columnSample.append(row[col])
                if columnSample.count >= sampleSize { break }
            }
            result.append(infer(column: columnSample))
        }
        return result
    }

    // A number column keeps the value, not the text: `02134` comes back as 2134 and `+84` as 84. Nil makes the column text.
    private static func numberType(of text: String) -> InferredType? {
        let unsigned = text.first == "-" ? text.dropFirst() : text[...]
        let whole = unsigned.prefix(while: isDigit)
        guard text.first != "+", whole.count < 2 || whole.first != "0" else { return nil }
        if whole.count == unsigned.count {
            return Int64(text) == nil ? nil : .integer
        }
        return Double(text) == nil ? nil : .real
    }

    // Whether a double still gives back every digit written. Excel writes some numbers with 17 digits, one more than
    // the shortest form needs, so the digits are compared at the length the file used.
    private static func survivesDouble(_ text: String) -> Bool {
        guard let number = Double(text) else { return false }
        guard text.contains(where: isDigit) else { return true }
        let mantissa = text.prefix { $0 != "e" && $0 != "E" }.drop { $0 == "-" }
        guard mantissa.allSatisfy({ isDigit($0) || $0 == "." }) else { return false }
        let digits = significantDigits(mantissa)
        guard !digits.isEmpty else { return true }
        guard number.isFinite, digits.count <= 17 else { return false }
        let stored = String(format: "%.\(digits.count - 1)e", number.magnitude)
        return significantDigits(stored.prefix { $0 != "e" }) == digits
    }

    private static func significantDigits(_ mantissa: Substring) -> String {
        let digits = mantissa.filter(isDigit).drop { $0 == "0" }
        let trailingZeros = digits.reversed().prefix { $0 == "0" }.count
        return String(digits.dropLast(trailingZeros))
    }

    private static func isDigit(_ character: Character) -> Bool {
        ("0"..."9").contains(character)
    }

    private static func isDate(_ value: String) -> Bool {
        if isoFormatter.withLockUnchecked({ $0.date(from: value) }) != nil { return true }
        if dateOnlyFormatter.withLockUnchecked({ $0.date(from: value) }) != nil { return true }
        return false
    }
}
