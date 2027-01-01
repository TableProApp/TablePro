//
//  ClickHouseTypedValue.swift
//  ClickHouseDriverPlugin
//

import Foundation
import TableProPluginKit

// A value bound for a column of a known type: `sql` holds one `?` for `parameter`.
nonisolated struct ClickHouseTypedValue {
    let sql: String
    let parameter: PluginCellValue

    init(_ parameter: PluginCellValue, sql: String = "?") {
        self.sql = sql
        self.parameter = parameter
    }

    init(_ value: PluginCellValue, for type: ClickHouseCellType) throws(ClickHouseCellValue.Misfit) {
        // Blank text for a Nullable column stands for no value, and the server's cast reads it as NULL.
        guard case .text(let text) = value, !(type.isNullable && text.allSatisfy(\.isWhitespace)) else {
            self.init(value)
            return
        }
        guard let item = ClickHouseCellValue.item(text, of: type) else {
            throw ClickHouseCellValue.Misfit(value: text.trimmingCharacters(in: .whitespaces), typeName: type.name)
        }
        let sent = try ClickHouseCellValue.sent(text, as: item, of: type)
        let value = PluginCellValue.text(sent.text)
        if sent.isBestEffort {
            self.init(value, sql: type.bestEffortCall)
        } else if type.holdsFloats, let json = ClickHouseCellValue.floatJSON(of: item, type) {
            // Before 26.7 a cast reads some floats as the one next to them, as `1.66`.
            self.init(.text(json), sql: "JSONExtract(?, '\(ClickHousePluginDriver.escapeStringLiteral(type.name))')")
        } else if case .map = type.kind {
            // ClickHouse casts no String to a Map, which an UPDATE needs, but does to an array of them.
            let list = ClickHousePluginDriver.escapeStringLiteral("Array(\(sent.readAs ?? type.name))")
            self.init(.text("[\(sent.text)]"), sql: "CAST(?, '\(list)')[1]")
        } else if let readAs = sent.readAs {
            self.init(value, sql: "CAST(?, '\(ClickHousePluginDriver.escapeStringLiteral(readAs))')")
        } else if type.isNullable, type.name != "String" {
            // Into a Nullable type the server casts text it cannot read as NULL. Into the type inside, it fails.
            self.init(value, sql: "CAST(? AS \(type.name))")
        } else if case .dynamic = type.kind {
            // INSERT data for a Dynamic is read as text, which a bare `{p1:String}` is too.
            self.init(value, sql: "CAST(? AS String)")
        } else {
            self.init(value)
        }
    }

    static func values(
        _ parameters: [PluginCellValue],
        typeNames: [String?],
        server: ClickHouseServerVersion?
    ) throws -> [ClickHouseTypedValue] {
        var types: [String: ClickHouseCellType] = [:]
        return try parameters.enumerated().map { index, value in
            guard index < typeNames.count, let name = typeNames[index] else { return ClickHouseTypedValue(value) }
            let type = types[name] ?? ClickHouseCellType(name, server: server)
            types[name] = type
            do throws(ClickHouseCellValue.Misfit) {
                // An INSERT stores NULL in a Map as {}.
                if case .map = type.kind, value.isNull {
                    throw ClickHouseCellValue.Misfit(value: "NULL", typeName: type.name)
                }
                return try ClickHouseTypedValue(value, for: type)
            } catch {
                throw ClickHouseError(message: String(
                    format: String(localized: "%1$@ does not fit the type %2$@."), error.shownValue, error.typeName
                ))
            }
        }
    }
}
