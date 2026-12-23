import Foundation
import TableProWireIO

public enum R2SQLReadLimit {
    // The envelope says whether the query succeeded and the schema names the columns, so a reply that gives its rows
    // before either is read on for them.
    public static func reply(rowCap: Int?, byteLimit: Int) -> JSONReplyLimit {
        JSONReplyLimit(
            rowArrays: [[.member("result"), .member("rows")]],
            rowCap: rowCap,
            byteLimit: byteLimit,
            isEnough: { body in
                guard let envelope = try? JSONDecoder().decode(R2SQLEnvelope.self, from: body) else { return false }
                return envelope.success && envelope.result?.schema.isEmpty == false
            },
            rowBytes: { row in
                (try? JSONDecoder().decode([String: R2SQLJSONValue].self, from: row))?.values.reduce(0) { total, value in
                    total + leastBytes(value)
                }
            }
        )
    }

    // A row does not say which strings are the Base64 of a binary column, nor which numbers a floating-point column
    // shows as `1e+20`, so each counts as the shorter of what it can show.
    private static func leastBytes(_ value: R2SQLJSONValue) -> Int {
        min(shownBytes(value, kind: .binary), shownBytes(value, kind: .floatingPoint))
    }

    private static func shownBytes(_ value: R2SQLJSONValue, kind: R2SQLValueKind) -> Int {
        switch R2SQLTypeMapper.cell(value, kind: kind) {
        case .null: 0
        case .text(let text): text.utf8.count
        case .bytes(let bytes): bytes.count
        }
    }
}
