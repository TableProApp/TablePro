//
//  JSONImportFieldDetectionTests.swift
//  TableProTests
//

import Foundation
import TableProPluginKit
import Testing

struct JSONImportFieldDetectionTests {
    private func write(_ bytes: Data, fileExtension: String) throws -> URL {
        let url = FileManager.default.temporaryDirectory
            .appendingPathComponent("json-import-detection-\(UUID().uuidString).\(fileExtension)")
        try bytes.write(to: url)
        return url
    }

    private func detect(_ bytes: Data, fileExtension: String, targetTable: String? = nil) throws -> [PluginImportField] {
        let url = try write(bytes, fileExtension: fileExtension)
        defer { try? FileManager.default.removeItem(at: url) }
        return try JSONImportParsing.detectFields(at: url, targetTable: targetTable)
    }

    private func detectLines(_ lines: [String]) throws -> [PluginImportField] {
        try detect(Data(lines.map { $0 + "\n" }.joined().utf8), fileExtension: "ndjson")
    }

    private func field(_ name: String, in fields: [PluginImportField]) throws -> PluginImportField {
        try #require(fields.first { $0.name == name })
    }

    /// TablePro's own JSON export leaves a null key out of a row, so a column can first appear
    /// deep into the file. Detection used to read 200 rows and never offer it.
    @Test("A key first seen after row 200 of a JSON Lines file is detected")
    func lateKeyInJSONLines() throws {
        var lines = (1...200).map { #"{"id":\#($0)}"# }
        lines.append(#"{"id":201,"note":"late","score":1.5}"#)
        let fields = try detectLines(lines)
        #expect(fields.map(\.name) == ["id", "note", "score"])
        #expect(try field("note", in: fields).sampleValue == "late")
        #expect(try field("note", in: fields).inferredType == .text)
        #expect(try field("score", in: fields).inferredType == .real)
    }

    @Test("A key first seen after element 200 of a JSON array is detected")
    func lateKeyInJSONArray() throws {
        var elements = (1...250).map { #"{"id":\#($0)}"# }
        elements[229] = #"{"id":230,"deleted_at":"2026-01-02"}"#
        let fields = try detect(Data("[\(elements.joined(separator: ","))]".utf8), fileExtension: "json")
        #expect(fields.map(\.name) == ["deleted_at", "id"])
        #expect(try field("deleted_at", in: fields).sampleValue == "2026-01-02")
    }

    @Test("A table-keyed file reports the fields of the target table")
    func tableKeyedFileUsesTheTargetTable() throws {
        let json = #"{"users":[{"id":1}],"orders":[{"id":1},{"id":2,"total":2.5}]}"#
        let fields = try detect(Data(json.utf8), fileExtension: "json", targetTable: "orders")
        #expect(fields.map(\.name) == ["id", "total"])
    }

    /// A JSON Lines file's fields do not depend on the table, and the import sheet asks again on
    /// every table pick. The second ask is answered without opening the file, which a file that
    /// can no longer be read proves: permissions are not part of what marks a file as changed.
    @Test("Picking another table does not read a JSON Lines file again")
    func anotherTableReusesTheFieldsOfAJSONLinesFile() throws {
        let url = try write(Data("{\"id\":1,\"name\":\"Ada\"}\n".utf8), fileExtension: "ndjson")
        defer {
            try? FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: url.path)
            try? FileManager.default.removeItem(at: url)
        }
        let plugin = JSONImportPlugin()
        #expect(try plugin.detectSourceFields(at: url, targetTable: "people").map(\.name) == ["id", "name"])

        try FileManager.default.setAttributes([.posixPermissions: 0o000], ofItemAtPath: url.path)

        #expect(try plugin.detectSourceFields(at: url, targetTable: "authors").map(\.name) == ["id", "name"])
    }

    @Test("A table-keyed JSON file still gives each table its own fields")
    func tableKeyedFileIsReadForEachTable() throws {
        let json = #"{"users":[{"id":1,"email":"a@b.c"}],"orders":[{"id":1,"total":2.5}]}"#
        let url = try write(Data(json.utf8), fileExtension: "json")
        defer { try? FileManager.default.removeItem(at: url) }
        let plugin = JSONImportPlugin()
        #expect(try plugin.detectSourceFields(at: url, targetTable: "users").map(\.name) == ["email", "id"])
        #expect(try plugin.detectSourceFields(at: url, targetTable: "orders").map(\.name) == ["id", "total"])
    }

    @Test("A field's type fits every value in the file, not only the first rows")
    func typeFitsEveryValue() throws {
        var lines = (1...300).map { #"{"code":\#($0)}"# }
        lines.append(#"{"code":"A-301"}"#)
        #expect(try field("code", in: detectLines(lines)).inferredType == .text)
    }

    @Test("A key first seen past the first megabyte is detected")
    func lateKeyPastTheFirstChunk() throws {
        let padding = String(repeating: "x", count: 1_000)
        var lines = Array(repeating: #"{"pad":"\#(padding)"}"#, count: 1_200)
        lines.append(#"{"pad":"y","city":"Hà Nội"}"#)
        let fields = try detectLines(lines)
        #expect(try field("city", in: fields).sampleValue == "Hà Nội")
    }

    /// Detection decoded the first 262,144 bytes as UTF-8 text, which fails outright when that
    /// byte falls inside a character, so the whole file read as having no fields.
    @Test("Text whose characters straddle the old prefix and the read chunk is detected")
    func multiByteCharacterAtTheOldPrefixEnd() throws {
        var bytes = Data()
        let namePrefixLength = #"{"name":""#.utf8.count
        func appendLine(_ line: String) {
            bytes.append(Data((line + "\n").utf8))
        }
        func appendPadding(untilNextLineStartsAt start: Int) {
            let fixedLength = #"{"pad":""}"#.utf8.count + 1
            appendLine(#"{"pad":""# + String(repeating: "x", count: start - bytes.count - fixedLength) + #""}"#)
        }
        appendPadding(untilNextLineStartsAt: 262_144 - 1 - namePrefixLength)
        appendLine(#"{"name":"東京"}"#)
        appendPadding(untilNextLineStartsAt: JSONLineReader.defaultChunkSize - 1 - namePrefixLength)
        appendLine(#"{"name":"東京","city":"Hà Nội"}"#)
        try #require(bytes[262_144] & 0xC0 == 0x80)
        try #require(bytes[JSONLineReader.defaultChunkSize] & 0xC0 == 0x80)

        let fields = try detect(bytes, fileExtension: "ndjson")
        #expect(fields.map(\.name) == ["city", "name", "pad"])
        #expect(try field("name", in: fields).sampleValue == "東京")
        #expect(try field("city", in: fields).sampleValue == "Hà Nội")
    }

    @Test("A JSON Lines file with CRLF line endings is detected")
    func crlfLineEndings() throws {
        let fields = try detect(Data("{\"a\":1}\r\n{\"a\":2,\"b\":\"x\"}\r\n".utf8), fileExtension: "jsonl")
        #expect(fields.map(\.name) == ["a", "b"])
        #expect(try field("a", in: fields).inferredType == .integer)
    }

    @Test("A string holding U+2028 stays one row")
    func lineSeparatorInsideAString() throws {
        let fields = try detectLines(["{\"note\":\"a\u{2028}b\"}"])
        #expect(try field("note", in: fields).sampleValue == "a\u{2028}b")
    }

    @Test("Unreadable and non-object lines are passed over")
    func unreadableLinesArePassedOver() throws {
        let fields = try detectLines([#"{"a":1}"#, "{ this is not json", "[1, 2]", "", #"{"b":2}"#])
        #expect(fields.map(\.name) == ["a", "b"])
    }

    @Test("A field that is only ever null is detected as text with no sample")
    func nullOnlyField() throws {
        let fields = try detectLines([#"{"a":null}"#, #"{"a":null}"#])
        #expect(try field("a", in: fields).inferredType == .text)
        #expect(try field("a", in: fields).sampleValue == nil)
    }

    @Test("Detection stops once its task is cancelled", arguments: ["ndjson", "json"])
    func cancelledDetectionStops(fileExtension: String) async throws {
        let contents = fileExtension == "json" ? #"[{"a":1}]"# : "{\"a\":1}\n"
        let url = try write(Data(contents.utf8), fileExtension: fileExtension)
        defer { try? FileManager.default.removeItem(at: url) }
        let detection = Task.detached {
            withUnsafeCurrentTask { $0?.cancel() }
            return try JSONImportParsing.detectFields(at: url, targetTable: nil)
        }
        await #expect(throws: CancellationError.self) {
            _ = try await detection.value
        }
    }

    @Test(
        "Numbers a numeric column would round or refuse are detected as text",
        arguments: [
            "12345678901234567890",
            "9223372036854775808",
            "-9223372036854775809",
            "1234567890123456789012345",
            "1234567890123456.78",
            "3.14159265358979323846",
            "999999999999999999999999999999999999999",
            "1.000000000000000000000000000000000000001",
            "1e-400"
        ]
    )
    func longNumbersAreDetectedAsText(_ literal: String) throws {
        let arrayFields = try detect(Data("[{\"value\":\(literal)}]".utf8), fileExtension: "json")
        #expect(try field("value", in: arrayFields).inferredType == .text)
        #expect(try field("value", in: arrayFields).sampleValue == literal)

        let objectFields = try detect(Data("{\"value\":\(literal)}".utf8), fileExtension: "json")
        #expect(try field("value", in: objectFields).inferredType == .text)
        #expect(try field("value", in: objectFields).sampleValue == literal)

        let lineFields = try detectLines(["{\"value\":\(literal)}"])
        #expect(try field("value", in: lineFields).inferredType == .text)
        #expect(try field("value", in: lineFields).sampleValue == literal)
    }

    @Test("Mixing a 64-bit integer past 2^53 with a decimal makes the column text")
    func mixedHighPrecisionIntegerAndDecimalIsText() throws {
        let array = #"[{"value":1.5},{"value":9007199254740993}]"#
        #expect(try field("value", in: detect(Data(array.utf8), fileExtension: "json")).inferredType == .text)
        #expect(try field("value", in: detectLines([#"{"value":1.5}"#, #"{"value":9007199254740993}"#])).inferredType == .text)
    }

    @Test(
        "Whole numbers that fit signed 64 bits stay integers",
        arguments: [
            ["0", "9223372036854775807", "-9223372036854775808"],
            ["1766700000000", "9007199254740993"]
        ]
    )
    func signed64BitIntegersStayIntegers(_ literals: [String]) throws {
        let rows = literals.map { #"{"value":\#($0)}"# }
        let json = "[\(rows.joined(separator: ","))]"
        #expect(try field("value", in: detect(Data(json.utf8), fileExtension: "json")).inferredType == .integer)
        #expect(try field("value", in: detectLines(rows)).inferredType == .integer)
    }

    @Test(
        "Decimals a Double gives back stay real",
        arguments: [
            ["10.50", "0.00", "-0.5"],
            ["1.5", "9007199254740992"],
            ["56.829999999999998", "0.30000000000000004", "0.1"],
            ["1E+20", "1.2345678901234567E+19", "5e-324"],
            ["1.000000000000000056e-01", "2.000000000000000111e-01"],
            ["0.10000000000000000555", "-2.50000000000000000000"]
        ]
    )
    func decimalsDoublePreservesStayReal(_ literals: [String]) throws {
        let rows = literals.map { #"{"value":\#($0)}"# }
        let json = "[\(rows.joined(separator: ","))]"
        #expect(try field("value", in: detect(Data(json.utf8), fileExtension: "json")).inferredType == .real)
        #expect(try field("value", in: detectLines(rows)).inferredType == .real)
    }

    @Test("Raw-text detection handles duplicate keys, escaped keys, UTF-8 BOM, and UTF-16")
    func rawNumberDetectionEdgeCases() throws {
        // Duplicate keys keep the first value, matching JSONSerialization.
        let dupFirstInt = #"[{"v":1,"v":12345678901234567890}]"#
        #expect(try field("v", in: detect(Data(dupFirstInt.utf8), fileExtension: "json")).inferredType == .integer)
        let dupFirstLong = #"[{"v":12345678901234567890,"v":1}]"#
        #expect(try field("v", in: detect(Data(dupFirstLong.utf8), fileExtension: "json")).inferredType == .text)

        // Escaped key matches its decoded field name.
        let escaped = #"[{"a\u0062":1.000000000000000000000000000000000000001}]"#
        #expect(try field("ab", in: detect(Data(escaped.utf8), fileExtension: "json")).inferredType == .text)

        // UTF-8 BOM on JSON Lines does not prevent scanning the raw number.
        let bomLine = Data([0xEF, 0xBB, 0xBF]) + Data("{\"v\":1.000000000000000000000000000000000000001}\n".utf8)
        #expect(try field("v", in: detect(bomLine, fileExtension: "ndjson")).inferredType == .text)

        // UTF-16 document decodes to UTF-8 before raw scanning.
        let utf16 = try #require(#"[{"v":1.000000000000000000000000000000000000001}]"#.data(using: .utf16))
        #expect(try field("v", in: detect(utf16, fileExtension: "json")).inferredType == .text)
    }

    @Test("Importing preserves every digit of numbers beyond JSONSerialization precision")
    func importPreservesLongNumbersVerbatim() async throws {
        let fortyDigits = "9999999999999999999999999999999999999999"
        let tinyDiff = "1.000000000000000000000000000000000000001"
        let underflow = "1e-400"
        let rowJSON = #"{"big":\#(fortyDigits),"dec":\#(tinyDiff),"tiny":\#(underflow),"ok":42}"#

        // NDJSON
        let lineRow = try #require(try JSONImportParsing.parseRow(fromLine: Data(rowJSON.utf8)))
        #expect(lineRow["big"] == .text(fortyDigits))
        #expect(lineRow["dec"] == .text(tinyDiff))
        #expect(lineRow["tiny"] == .text(underflow))
        #expect(lineRow["ok"] == .text("42"))

        // JSON array and single object
        for payload in ["[\(rowJSON)]", rowJSON] {
            let url = try write(Data(payload.utf8), fileExtension: "json")
            defer { try? FileManager.default.removeItem(at: url) }
            var elements = try JSONImportParsing.rowElements(at: url, targetTable: nil, checkCancellation: {}).elements
            defer { elements.close() }
            let element = try #require(try elements.next())
            let imported = try JSONImportParsing.row(from: element)
            #expect(imported["big"] == .text(fortyDigits))
            #expect(imported["dec"] == .text(tinyDiff))
            #expect(imported["tiny"] == .text(underflow))
            #expect(imported["ok"] == .text("42"))
        }
    }
}
