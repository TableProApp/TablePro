//
//  JSONValueParserTests.swift
//  TableProTests
//

import Foundation
import TableProPluginKit
import Testing

struct JSONValueParserTests {
    private func rows(_ json: String, fileExtension: String) throws -> [[String: PluginCellValue]] {
        let url = FileManager.default.temporaryDirectory
            .appendingPathComponent("json-value-\(UUID().uuidString).\(fileExtension)")
        try Data(json.utf8).write(to: url)
        defer { try? FileManager.default.removeItem(at: url) }
        guard fileExtension == "json" else {
            return try json.split(separator: "\n").compactMap { try JSONImportParsing.parseRow(fromLine: Data($0.utf8)) }
        }
        var elements = try JSONImportParsing.rowElements(at: url, targetTable: nil, checkCancellation: {}).elements
        defer { elements.close() }
        var rows: [[String: PluginCellValue]] = []
        while let element = try elements.next() {
            rows.append(try JSONImportParsing.row(from: element))
        }
        return rows
    }

    private func imported(_ literal: String) throws -> PluginCellValue? {
        try JSONImportParsing.parseRow(fromLine: Data(#"{"v":\#(literal)}"#.utf8))?["v"]
    }

    @Test("A number `JSONSerialization` changes is imported with the digits of the file", arguments: [
        "9999999999999999999999999999999999999999",
        "1.000000000000000000000000000000000000001",
        "9007199254740993.0",
        "56.829999999999998",
        "0.10000000000000000555",
        "-0.614684806971192200E73",
        "1e-400",
        "-1E400",
        "1.2345678901234567891e150",
    ])
    func changedNumbersKeepTheirDigits(_ literal: String) throws {
        let row = #"{"v":\#(literal),"name":"A \"b\" \u00e9","none":null,"ok":true}"#
        let expected: [String: PluginCellValue] = [
            "v": .text(literal), "name": .text("A \"b\" é"), "none": .null, "ok": .text("true")
        ]
        #expect(try rows("[\(row)]", fileExtension: "json") == [expected])
        #expect(try rows(row, fileExtension: "json") == [expected])
        #expect(try rows(row, fileExtension: "jsonl") == [expected])
    }

    @Test("A number that comes back the same is imported as before", arguments: [
        ("1e5", "100000"),
        ("1.0", "1"),
        ("10.50", "10.5"),
        ("-0", "0"),
        ("5.00000000000000000", "5"),
        ("1234567890123456789", "1234567890123456789"),
        ("12345678901234567890", "12345678901234567890"),
        ("1234567890123456.78", "1234567890123456.78"),
    ])
    func otherNumbersAreUnchanged(literal: String, text: String) throws {
        #expect(try imported(literal) == .text(text))
    }

    @Test("A nested value keeps the digits of the numbers in it")
    func nestedNumbersKeepTheirDigits() throws {
        let nested = #"{"a":[1,1.000000000000000000000000000000000000001],"b":{"c":1e-400,"c":2}}"#
        #expect(try imported(nested) == .text(#"{"a":[1,1.000000000000000000000000000000000000001],"b":{"c":1e-400}}"#))
    }

    @Test("A broken value next to a long number is refused", arguments: [
        #"{"v":12345678901234567890"#,
        #"{"v":12345678901234567890 "w":1}"#,
        #"{"v":12345678901234567890,"w":tru}"#,
        #"{"v":012345678901234567890}"#,
        #"{"v":12345678901234567890} x"#,
        "{\"v\":12345678901234567890,\"w\":\"a\u{01}\"}",
    ])
    func brokenValuesAreRefused(_ json: String) {
        #expect(throws: (any Error).self) { try JSONValueParser.parse(Data(json.utf8)) }
    }

    @Test("Nesting deeper than `JSONSerialization` reads is refused, not followed")
    func deepNestingIsRefused() {
        let depth = 100_000
        let json = String(repeating: "[", count: depth) + "12345678901234567890" + String(repeating: "]", count: depth)
        #expect(throws: (any Error).self) { try JSONValueParser.parse(Data(json.utf8)) }
    }
}
