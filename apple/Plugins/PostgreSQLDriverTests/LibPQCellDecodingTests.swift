//
//  LibPQCellDecodingTests.swift
//  TableProTests
//

import Foundation
import TableProPluginKit
import Testing

struct LibPQCellDecodingTests {
    private static let textOid: UInt32 = 25
    private static let booleanOid: UInt32 = 16
    private static let byteaOid: UInt32 = 17

    private func decode(_ bytes: [UInt8], oid: UInt32 = textOid) -> PluginCellValue {
        bytes.withUnsafeBytes { LibPQCellDecoding.value(from: $0, oid: oid) }
    }

    @Test("UTF-8 text decodes as written")
    func utf8Text() {
        #expect(decode(Array("メール café".utf8)) == .text("メール café"))
    }

    @Test("Bytes that are not UTF-8 become replacement characters, never Latin 1 guesses")
    func invalidUTF8IsNotFabricated() {
        let eucJPMail: [UInt8] = [0xA5, 0xE1, 0xA1, 0xBC, 0xA5, 0xEB]
        guard case .text(let text) = decode(eucJPMail) else {
            Issue.record("expected text")
            return
        }
        #expect(text.contains("\u{FFFD}"))
        #expect(text != "¥á¡¼¥ë")
    }

    @Test("A Latin 1 byte on its own is a replacement character, not é")
    func latin1ByteIsReplaced() {
        #expect(decode([0x63, 0x61, 0x66, 0xE9]) == .text("caf\u{FFFD}"))
    }

    @Test("Empty text stays empty")
    func emptyText() {
        #expect(decode([]) == .text(""))
    }

    @Test("Boolean t and f read as true and false")
    func booleans() {
        #expect(decode(Array("t".utf8), oid: Self.booleanOid) == .text("true"))
        #expect(decode(Array("f".utf8), oid: Self.booleanOid) == .text("false"))
    }

    @Test("bytea hex decodes to its bytes")
    func byteaHex() {
        #expect(decode(Array("\\xdeadbeef".utf8), oid: Self.byteaOid) == .bytes(Data([0xDE, 0xAD, 0xBE, 0xEF])))
    }

    @Test("A bytea value that is not in a bytea format stays text")
    func byteaFallsBackToText() {
        #expect(decode(Array("\\xzz".utf8), oid: Self.byteaOid) == .text("\\xzz"))
    }

    @Test("A bytea value in escape format keeps a raw high byte as it arrived")
    func byteaKeepsRawHighBytes() {
        #expect(decode([0xFF, 0x41], oid: Self.byteaOid) == .bytes(Data([0xFF, 0x41])))
    }

    @Test("A bytea value that does not parse falls back to its text")
    func malformedByteaFallsBackToText() {
        #expect(decode(Array("\\xZZ".utf8), oid: Self.byteaOid) == .text("\\xZZ"))
    }

    // The #4523 sink writer must put the same bytes into the store that the frozen `value(from:oid:)` cell carries.
    // Inputs here are already valid UTF-8, so the raw-buffer text path equals the frozen String decode byte for byte;
    // invalid UTF-8 is where the raw path keeps the server's bytes and the frozen path substitutes U+FFFD, so it is not
    // asserted equal.
    private enum SunkCell: Equatable {
        case null
        case text([UInt8])
        case bytes([UInt8])
    }

    private final class RecordingSink: PluginColumnBatchSink, @unchecked Sendable {
        var cell: SunkCell = .null
        func begin(columns: [String], columnTypeNames: [String], columnKinds: [PluginColumnValueKind]?) {}
        func appendNull(column: Int) { cell = .null }
        func appendText(column: Int, _ bytes: UnsafeRawBufferPointer) { cell = .text(Array(bytes)) }
        func appendBytes(column: Int, _ bytes: UnsafeRawBufferPointer) { cell = .bytes(Array(bytes)) }
        func appendDecimal(column: Int, _ bytes: UnsafeRawBufferPointer) { cell = .text(Array(bytes)) }
        func appendWideInt(column: Int, _ bytes: UnsafeRawBufferPointer) { cell = .text(Array(bytes)) }
        func appendBool(column: Int, _ value: Bool) {}
        func appendInt(column: Int, _ value: Int64) {}
        func appendInt32(column: Int, _ value: Int32) {}
        func appendUInt(column: Int, _ value: UInt64) {}
        func appendDouble(column: Int, _ value: Double) {}
        func appendDate(column: Int, days: Int64) {}
        func appendTimestamp(column: Int, micros: Int64) {}
        func endRow() -> Bool { true }
        func endBatch() -> Bool { true }
    }

    private func sink(_ bytes: [UInt8], oid: UInt32 = textOid) -> SunkCell {
        let sink = RecordingSink()
        bytes.withUnsafeBytes { LibPQCellDecoding.write($0, oid: oid, column: 0, into: sink) }
        return sink.cell
    }

    private func frozen(_ value: PluginCellValue) -> SunkCell {
        switch value {
        case .null: .null
        case .text(let text): .text(Array(text.utf8))
        case .bytes(let data): .bytes(Array(data))
        }
    }

    @Test("The sink writer puts the same bytes in the store as the frozen decode")
    func sinkWriterMatchesFrozenDecode() {
        let cases: [(bytes: [UInt8], oid: UInt32)] = [
            (Array("メール café".utf8), Self.textOid),
            (Array("".utf8), Self.textOid),
            (Array("1234".utf8), Self.textOid),
            (Array("t".utf8), Self.booleanOid),
            (Array("f".utf8), Self.booleanOid),
            (Array("\\xdeadbeef".utf8), Self.byteaOid),
            (Array("\\xzz".utf8), Self.byteaOid),
            ([0xFF, 0x41], Self.byteaOid),
        ]
        for item in cases {
            #expect(sink(item.bytes, oid: item.oid) == frozen(decode(item.bytes, oid: item.oid)))
        }
    }
}
