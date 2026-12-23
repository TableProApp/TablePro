//
//  ColumnChangeOrdering.swift
//  TablePro
//

import Foundation
import TableProPluginKit

/// Moves a column change only when its place would have the server refuse it.
///
/// A default or a computed column's expression can name other columns. The server refuses the expression until those
/// columns exist, and refuses to drop them while it stands. A name is also taken only once it is free. Everything else
/// keeps the order it came in, and so does a group of changes that wait for each other.
enum ColumnChangeOrdering {
    static func ordered(_ changes: [SchemaChange]) -> [SchemaChange] {
        guard changes.count > 1 else { return changes }
        let effects = changes.map(Effect.init)
        var pending = Array(changes.indices)
        var ordered: [SchemaChange] = []
        while !pending.isEmpty {
            let next = pending.firstIndex { candidate in
                !pending.contains { $0 != candidate && effects[$0].goesBefore(effects[candidate]) }
            } ?? 0
            ordered.append(changes[pending.remove(at: next)])
        }
        return ordered
    }

    private struct Effect {
        var taken: String?
        var released: String?
        var dropped: String?
        var oldExpressions: [String] = []
        var newExpressions: [String] = []

        init(_ change: SchemaChange) {
            switch change {
            case .addColumn(let column):
                taken = column.name
                newExpressions = Self.expressions(of: column)
            case .modifyColumn(let old, let new):
                if old.name != new.name {
                    released = old.name
                    taken = new.name
                }
                oldExpressions = Self.expressions(of: old)
                newExpressions = Self.expressions(of: new)
            case .deleteColumn(let column):
                released = column.name
                dropped = column.name
                oldExpressions = Self.expressions(of: column)
            default:
                break
            }
        }

        func goesBefore(_ other: Effect) -> Bool {
            if let released, let taken = other.taken, released.caseInsensitiveCompare(taken) == .orderedSame {
                return true
            }
            if let taken, other.newExpressions.contains(where: { Self.names(taken, in: $0) }) {
                return true
            }
            guard let dropped = other.dropped else { return false }
            return oldExpressions.contains { Self.names(dropped, in: $0) }
                && !newExpressions.contains { Self.names(dropped, in: $0) }
        }

        private static func expressions(of column: EditableColumnDefinition) -> [String] {
            [column.generationExpression, column.defaultValue].compactMap { $0?.nilIfEmpty }
        }

        // Reads a name inside a string literal as the column too: that only orders two changes that need no order.
        private static func names(_ column: String, in expression: String) -> Bool {
            guard !column.isEmpty else { return false }
            var start = expression.startIndex
            while let match = expression.range(of: column, options: .caseInsensitive, range: start..<expression.endIndex) {
                let before = match.lowerBound == expression.startIndex
                    ? nil : expression[expression.index(before: match.lowerBound)]
                let after = match.upperBound == expression.endIndex ? nil : expression[match.upperBound]
                if ![before, after].contains(where: { $0.map(isIdentifierCharacter) == true }) { return true }
                start = expression.index(after: match.lowerBound)
            }
            return false
        }

        private static func isIdentifierCharacter(_ character: Character) -> Bool {
            character.isLetter || character.isNumber || character == "_"
        }
    }
}
