//
//  TabSeparatedText.swift
//  TablePro
//

import Foundation

// Tab-separated text as spreadsheets put it on the clipboard. They quote only a cell that holds a tab, a line break or
// a quote, and double the quotes inside it. So quotes around anything else, such as a JSON string, belong to the value,
// and a quote that is never closed or stands inside a cell is ordinary text.
enum TabSeparatedText {
    private struct Field {
        let value: String
        let end: String.UnicodeScalarView.Index
    }

    // Every line, empty ones included. Read by scalar: a CRLF, and a quote with a combining mark, are one Character.
    static func lines(in source: String) -> [[String]] {
        // Text off the pasteboard can be a bridged NSString, which is slow to index.
        var text = source
        text.makeContiguousUTF8()
        let scalars = text.unicodeScalars

        var lines: [[String]] = []
        var fields: [String] = []
        var position = scalars.startIndex
        while true {
            let field = quotedField(in: scalars, from: position) ?? plainField(in: scalars, from: position)
            fields.append(field.value)
            guard field.end < scalars.endIndex else { break }
            let separator = scalars[field.end]
            position = scalars.index(after: field.end)
            if separator == "\t" { continue }
            lines.append(fields)
            fields = []
            if separator == "\r", position < scalars.endIndex, scalars[position] == "\n" {
                position = scalars.index(after: position)
            }
        }
        lines.append(fields)
        return lines
    }

    private static func plainField(in scalars: String.UnicodeScalarView, from start: String.Index) -> Field {
        let end = scalars[start...].firstIndex(where: endsField) ?? scalars.endIndex
        return Field(value: String(scalars[start..<end]), end: end)
    }

    // Nil unless the field is quoted the way a spreadsheet does it.
    private static func quotedField(in scalars: String.UnicodeScalarView, from start: String.Index) -> Field? {
        guard start < scalars.endIndex, scalars[start] == "\"" else { return nil }
        var value = String.UnicodeScalarView()
        var neededQuotes = false
        var position = scalars.index(after: start)
        while position < scalars.endIndex {
            let scalar = scalars[position]
            let next = scalars.index(after: position)
            if scalar == "\"" {
                guard next < scalars.endIndex, scalars[next] == "\"" else {
                    guard neededQuotes, next == scalars.endIndex || endsField(scalars[next]) else { return nil }
                    return Field(value: String(value), end: next)
                }
                neededQuotes = true
                value.append(scalar)
                position = scalars.index(after: next)
                continue
            }
            if endsField(scalar) { neededQuotes = true }
            value.append(scalar)
            position = next
        }
        return nil
    }

    // A tab, or a line break as `CharacterSet.newlines` has them.
    private static func endsField(_ scalar: Unicode.Scalar) -> Bool {
        switch scalar.value {
        case 0x09...0x0D, 0x85, 0x2028, 0x2029: return true
        default: return false
        }
    }
}
