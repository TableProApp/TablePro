//
//  InClauseConverterTests.swift
//  TableProTests
//

import Foundation
import TableProPluginKit

@testable import TablePro
import Testing

struct InClauseConverterTests {
    private func makeConverter(
        columnIndex: Int,
        columnTypes: [ColumnType],
        escape: ((String) -> String)? = nil,
        stringLiteralPrefix: String = ""
    ) -> InClauseConverter {
        InClauseConverter(
            columnIndex: columnIndex,
            columnTypes: columnTypes,
            escapeStringLiteral: escape,
            stringLiteralPrefix: stringLiteralPrefix
        )
    }

    // An `IN` list pasted into a query on a SQL Server database with a non-Unicode collation
    // matched the rows whose text the server had already damaged, never the rows copied.
    @Test("A text value carries the engine's literal prefix, and a number does not")
    func textValuesCarryThePrefix() {
        let converter = makeConverter(
            columnIndex: 0,
            columnTypes: [.text(rawType: nil)],
            stringLiteralPrefix: SQLStringLiteralPrefix.forDatabaseType(.mssql)
        )
        #expect(converter.generateInClause(rows: [[.text("日本語")], [.text("b")]]) == "(N'日本語', N'b')")

        let numbers = makeConverter(
            columnIndex: 0,
            columnTypes: [.integer(rawType: nil)],
            stringLiteralPrefix: SQLStringLiteralPrefix.forDatabaseType(.mssql)
        )
        #expect(numbers.generateInClause(rows: [[.text("1")], [.text("2")]]) == "(1, 2)")
    }

    @Test("Empty rows yields empty parens")
    func emptyRows() {
        let converter = makeConverter(columnIndex: 0, columnTypes: [.integer(rawType: nil)])
        let result = converter.generateInClause(rows: [])
        #expect(result == "()")
    }

    @Test("Integer column produces unquoted values")
    func integers() {
        let converter = makeConverter(columnIndex: 0, columnTypes: [.integer(rawType: nil)])
        let result = converter.generateInClause(rows: [["1"], ["2"], ["3"]])
        #expect(result == "(1, 2, 3)")
    }

    @Test("Text column produces quoted values")
    func text() {
        let converter = makeConverter(columnIndex: 0, columnTypes: [.text(rawType: nil)])
        let result = converter.generateInClause(rows: [["alice"], ["bob"]])
        #expect(result == "('alice', 'bob')")
    }

    @Test("Single quote in text is escaped by doubling when no driver escape is provided")
    func defaultEscape() {
        let converter = makeConverter(columnIndex: 0, columnTypes: [.text(rawType: nil)])
        let result = converter.generateInClause(rows: [["O'Brien"]])
        #expect(result == "('O''Brien')")
    }

    @Test("Driver-provided escape is used when available")
    func driverEscape() {
        let converter = makeConverter(
            columnIndex: 0,
            columnTypes: [.text(rawType: nil)],
            escape: { $0.replacingOccurrences(of: "'", with: "\\'") }
        )
        let result = converter.generateInClause(rows: [["O'Brien"]])
        #expect(result == "('O\\'Brien')")
    }

    @Test("NULL values are excluded so the IN clause matches its non-NULL siblings cleanly")
    func nullExcluded() {
        let converter = makeConverter(columnIndex: 0, columnTypes: [.integer(rawType: nil)])
        let result = converter.generateInClause(rows: [["1"], [nil], ["3"]])
        #expect(result == "(1, 3)")
    }

    @Test("All-NULL selection yields empty parens")
    func allNull() {
        let converter = makeConverter(columnIndex: 0, columnTypes: [.integer(rawType: nil)])
        let result = converter.generateInClause(rows: [[nil], [nil]])
        #expect(result == "()")
    }

    @Test("Integer column preserves HUGEINT values beyond Int64 range")
    func hugeIntInteger() {
        let converter = makeConverter(columnIndex: 0, columnTypes: [.integer(rawType: nil)])
        let max = "170141183460469231731687303715884105727"
        let min = "-170141183460469231731687303715884105728"
        let result = converter.generateInClause(rows: [[PluginCellValue.text(max)], [PluginCellValue.text(min)]])
        #expect(result == "(\(max), \(min))")
    }

    @Test("Boolean true variants normalize to TRUE")
    func boolTrue() {
        let converter = makeConverter(columnIndex: 0, columnTypes: [.boolean(rawType: nil)])
        let result = converter.generateInClause(rows: [["true"], ["1"], ["yes"], ["on"]])
        #expect(result == "(TRUE, TRUE, TRUE, TRUE)")
    }

    @Test("Boolean false variants normalize to FALSE")
    func boolFalse() {
        let converter = makeConverter(columnIndex: 0, columnTypes: [.boolean(rawType: nil)])
        let result = converter.generateInClause(rows: [["false"], ["0"], ["no"], ["off"]])
        #expect(result == "(FALSE, FALSE, FALSE, FALSE)")
    }

    @Test("Decimal column emits unquoted values")
    func decimals() {
        let converter = makeConverter(columnIndex: 0, columnTypes: [.decimal(rawType: nil)])
        let result = converter.generateInClause(rows: [["3.14"], ["2.71"]])
        #expect(result == "(3.14, 2.71)")
    }

    @Test("Picks the requested column index, not the first")
    func columnIndexHonored() {
        let converter = makeConverter(
            columnIndex: 1,
            columnTypes: [.text(rawType: nil), .integer(rawType: nil)]
        )
        let result = converter.generateInClause(rows: [["alice", "1"], ["bob", "2"]])
        #expect(result == "(1, 2)")
    }

    @Test("An engine without TRUE and FALSE gets 1 and 0")
    func numericBooleans() {
        var converter = makeConverter(columnIndex: 0, columnTypes: [.boolean(rawType: "bit")])
        converter.booleanLiteralStyle = .numeric
        #expect(converter.generateInClause(rows: [["1"], ["false"], ["yes"]]) == "(1, 0, 1)")
    }

    @Test("Binary values are written as the engine's binary literal, not dropped")
    func binaryValues() {
        var converter = makeConverter(columnIndex: 0, columnTypes: [.blob(rawType: "BINARY(16)")])
        converter.databaseType = .mysql
        let rows: [[PluginCellValue]] = [[.bytes(Data([0x41, 0x42]))], [.bytes(Data([0x00]))], [.null]]
        #expect(converter.generateInClause(rows: rows) == "(X'4142', X'00')")

        converter.databaseType = .mssql
        #expect(converter.generateInClause(rows: rows) == "(0x4142, 0x00)")

        converter.databaseType = .postgresql
        #expect(converter.generateInClause(rows: [[.bytes(Data([0x41]))]]) == "(decode('41', 'hex'))")
    }

    // DM8 reads `X'4142'` as an integer and a bare `0x` as a syntax error.
    @Test("A Dameng IN list writes 0x constants, and an empty value as an empty string")
    func damengBinaryValues() {
        var converter = makeConverter(columnIndex: 0, columnTypes: [.blob(rawType: "VARBINARY(16)")])
        converter.databaseType = .dameng
        let rows: [[PluginCellValue]] = [[.bytes(Data([0x41, 0x42]))], [.bytes(Data())], [.null]]
        #expect(converter.generateInClause(rows: rows) == "(0x4142, '')")
    }

    // SQLite keeps text in a BLOB column, and text never equals a blob there.
    @Test("Text in a binary column stays text, and with no engine bytes take the standard literal")
    func binaryColumnTextWithoutEngine() {
        let converter = makeConverter(columnIndex: 0, columnTypes: [.blob(rawType: "blob")])
        #expect(converter.generateInClause(rows: [["AB"], [.bytes(Data([0xFF]))]]) == "('AB', X'FF')")
    }

    @Test("The driver writes the values of a type it knows, and any it does not stay text")
    func typedValues() {
        let converter = InClauseConverter(
            columnIndex: 0, columnTypes: [.timestamp(rawType: "TIMESTAMP(0)")], escapeStringLiteral: nil,
            typedLiteral: { value, type in value.asText == "x" ? nil : "\(type)<\(value.asText ?? "")>" }
        )
        #expect(converter.generateInClause(rows: [["2020"], [nil], ["x"]]) == "(TIMESTAMP(0)<2020>, 'x')")
    }
}
