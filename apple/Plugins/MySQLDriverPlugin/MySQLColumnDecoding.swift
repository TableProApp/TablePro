//
//  MySQLColumnDecoding.swift
//  MySQLDriverPlugin
//

import Foundation
import TableProMySQLCore
import TableProPluginKit

// How a read takes its FLOAT columns. As text the server stops at six digits, and a prepared statement gets the stored
// four bytes. `.whole` sends the statement as text and reads it again prepared when the result has such a column;
// `.wholeExpected` prepares it first.
nonisolated internal enum MySQLFloatRead: Sendable {
    case serverText
    case whole
    case wholeExpected
}

nonisolated internal enum MySQLColumnDecoding: Equatable, Sendable {
    case geometry
    // The four bytes a prepared statement sends.
    case float(zerofillWidth: Int)
    case bit
    case bytes
    case text(MySQLCharacterSet)
    case databendBoolean
    case databendHexBytes
    /// A string MySQL 4.1 labels binary although it converted it to `character_set_results`.
    case utf8TextOrBytes

    private static let geometryType: UInt32 = 255
    private static let stringTypes: Set<UInt32> = [253, 254]

    init(
        typeRaw: UInt32,
        length: UInt = 0,
        charsetnr: UInt32,
        characterSetName: String?,
        flavor: MySQLServerFlavor = .mysql,
        binaryStringsAreText: Bool = false
    ) {
        let isBinary = MariaDBFieldClassifier.isBinary(typeRaw: typeRaw, charset: charsetnr)
        if binaryStringsAreText, isBinary, Self.stringTypes.contains(typeRaw) {
            self = .utf8TextOrBytes
        } else if flavor.isDatabend, DatabendResultShape.isBoolean(typeRaw: typeRaw, length: length) {
            self = .databendBoolean
        } else if flavor.isDatabend, isBinary {
            self = .databendHexBytes
        } else if typeRaw == Self.geometryType {
            self = flavor.isDatabend ? .text(.utf8mb4) : .geometry
        } else if MariaDBFieldClassifier.isBit(typeRaw: typeRaw) {
            self = .bit
        } else if isBinary {
            self = .bytes
        } else if charsetnr == mysqlBinaryCharset {
            self = .text(.utf8mb4)
        } else {
            self = .text(characterSetName.map(MySQLCharacterSet.init(serverName:)) ?? .utf8mb4)
        }
    }

    func decode(_ bytes: UnsafeRawBufferPointer, encoding: MySQLConnectionEncoding) -> PluginCellValue {
        switch self {
        case .geometry:
            return .text(GeometryWKBParser.parse(bytes))
        case .float(let zerofillWidth):
            return .text(Self.floatText(bytes, zerofillWidth: zerofillWidth))
        case .bit:
            return .text(MariaDBFieldClassifier.bitFieldToString(bytes))
        case .bytes:
            return .bytes(Data(bytes))
        case .text(let characterSet):
            return .text(encoding.presentedText(characterSet.decode(bytes)))
        case .databendBoolean:
            return .text(DatabendResultShape.booleanText(fromWireText: MySQLCharacterSet.utf8mb4.decode(bytes)))
        case .databendHexBytes:
            return .bytes(DatabendResultShape.binaryValue(fromWireText: Data(bytes)))
        case .utf8TextOrBytes:
            guard let text = String(bytes: bytes, encoding: .utf8) else { return .bytes(Data(bytes)) }
            return .text(encoding.presentedText(text))
        }
    }

    // The sink twin of `decode` (#4523): writes the cell into `sink`, from the field's bytes where they are already the
    // shown text (no String), and returns the bytes `mysqlDecodedByteCount` counts for it. Mirrors `decode` branch for
    // branch, so the stored value is byte-identical.
    @discardableResult
    func append(
        _ bytes: UnsafeRawBufferPointer,
        encoding: MySQLConnectionEncoding,
        column: Int,
        into sink: PluginColumnBatchSink
    ) -> Int {
        switch self {
        case .geometry:
            let text = GeometryWKBParser.parse(bytes)
            sink.appendText(column: column, utf8: text)
            return text.utf8.count
        case .float(let zerofillWidth):
            let text = Self.floatText(bytes, zerofillWidth: zerofillWidth)
            sink.appendText(column: column, utf8: text)
            return text.utf8.count
        case .bit:
            let text = MariaDBFieldClassifier.bitFieldToString(bytes)
            sink.appendText(column: column, utf8: text)
            return text.utf8.count
        case .bytes:
            sink.appendBytes(column: column, bytes)
            return bytes.count
        case .text(let characterSet):
            if encoding == .utf8, mysqlCharsetPassesUTF8Through(characterSet.name), mysqlBytesAreValidUTF8(bytes) {
                sink.appendText(column: column, bytes)
                return bytes.count
            }
            let text = encoding.presentedText(characterSet.decode(bytes))
            sink.appendText(column: column, utf8: text)
            return text.utf8.count
        case .databendBoolean:
            let text = DatabendResultShape.booleanText(fromWireText: MySQLCharacterSet.utf8mb4.decode(bytes))
            sink.appendText(column: column, utf8: text)
            return text.utf8.count
        case .databendHexBytes:
            let data = DatabendResultShape.binaryValue(fromWireText: Data(bytes))
            sink.appendBytes(column: column, data)
            return data.count
        case .utf8TextOrBytes:
            guard mysqlBytesAreValidUTF8(bytes) else {
                sink.appendBytes(column: column, bytes)
                return bytes.count
            }
            if encoding == .utf8 {
                sink.appendText(column: column, bytes)
                return bytes.count
            }
            let text = encoding.presentedText(MySQLCharacterSet.decodeUTF8ReplacingInvalid(bytes))
            sink.appendText(column: column, utf8: text)
            return text.utf8.count
        }
    }

    private static func floatText(_ bytes: UnsafeRawBufferPointer, zerofillWidth: Int) -> String {
        MySQLFloatText.text(of: bytes.loadUnaligned(as: Float.self), zerofillWidth: zerofillWidth)
    }
}

// The charset names whose decode returns valid UTF-8 input unchanged, so the field's bytes are already the shown text:
// the UTF-8 family and latin1, which decodes valid UTF-8 as itself. Any other named charset transcodes, so its text is
// built; invalid bytes under these names are replaced by `decode`, so the raw path also needs `mysqlBytesAreValidUTF8`.
nonisolated private let mysqlUTF8PassthroughCharsetNames: Set<String> = ["utf8mb4", "utf8mb3", "ascii", "binary", "latin1"]

nonisolated private func mysqlCharsetPassesUTF8Through(_ name: String) -> Bool {
    mysqlUTF8PassthroughCharsetNames.contains(name)
}

nonisolated internal func mysqlBytesAreValidUTF8(_ bytes: UnsafeRawBufferPointer) -> Bool {
    var iterator = bytes.makeIterator()
    var decoder = UTF8()
    while true {
        switch decoder.decode(&iterator) {
        case .scalarValue: continue
        case .emptyInput: return true
        case .error: return false
        }
    }
}

nonisolated internal struct MySQLResultColumns {
    private(set) var names: [String] = []
    private(set) var typeCodes: [UInt32] = []
    private(set) var typeNames: [String] = []
    private(set) var decodings: [MySQLColumnDecoding] = []
    private(set) var metadata: [PluginColumnInfo] = []
    // A FLOAT with no declared decimals, which the server cuts to six digits as text. FLOAT(M,D) prints all of its D.
    var cutsFloats = false

    var count: Int { names.count }

    mutating func append(
        name: String,
        typeCode: UInt32,
        typeName: String,
        decoding: MySQLColumnDecoding,
        flags: UInt
    ) {
        names.append(name)
        typeCodes.append(typeCode)
        typeNames.append(typeName)
        decodings.append(decoding)
        metadata.append(makeColumnMeta(name: name, typeName: typeName, flags: flags))
    }

    func row(
        encoding: MySQLConnectionEncoding,
        value: (Int) -> UnsafeRawBufferPointer?
    ) -> [PluginCellValue] {
        decodings.indices.map { index in
            guard let bytes = value(index) else { return .null }
            return decodings[index].decode(bytes, encoding: encoding)
        }
    }

    // The sink twin of `row`: writes each cell into `sink` by its column's decoding and returns the row's bytes as
    // `mysqlDecodedByteCount` counts them. The caller ends the row.
    func writeRow(
        encoding: MySQLConnectionEncoding,
        into sink: PluginColumnBatchSink,
        value: (Int) -> UnsafeRawBufferPointer?
    ) -> Int {
        var bytes = 0
        for index in decodings.indices {
            guard let raw = value(index) else {
                sink.appendNull(column: index)
                continue
            }
            bytes += decodings[index].append(raw, encoding: encoding, column: index, into: sink)
        }
        return bytes
    }
}

nonisolated internal func mysqlSessionText(_ bytes: UnsafeRawBufferPointer, encoding: MySQLConnectionEncoding) -> String {
    encoding.presentedText(MySQLCharacterSet.decodeUTF8OrMySQLLatin1(bytes))
}

nonisolated internal func mysqlSessionText(cString: UnsafePointer<CChar>, encoding: MySQLConnectionEncoding) -> String {
    mysqlSessionText(UnsafeRawBufferPointer(start: cString, count: strlen(cString)), encoding: encoding)
}
