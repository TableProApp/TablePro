//
//  LibPQCellDecoding.swift
//  PostgreSQLDriverPlugin
//

import Foundation
import TableProPluginKit
import TableProPostgreSQLCore

nonisolated internal enum LibPQCellDecoding {
    private static let booleanOid: UInt32 = 16
    private static let byteaOid: UInt32 = 17

    static func value(from bytes: UnsafeRawBufferPointer, oid: UInt32) -> PluginCellValue {
        switch oid {
        case byteaOid:
            guard let data = LibPQByteaDecoder.decode(bytes: bytes) else { return .text(text(from: bytes)) }
            return .bytes(data)
        case booleanOid:
            return .text(text(from: bytes) == "t" ? "true" : "false")
        default:
            return .text(text(from: bytes))
        }
    }

    // The column-batch sink twin of `value(from:oid:)` (#4523), branch for branch: the engine's bytes go straight into
    // the column lane, and only bool builds a String. A non-null cell the caller already checked for.
    static func write(_ bytes: UnsafeRawBufferPointer, oid: UInt32, column: Int, into sink: PluginColumnBatchSink) {
        switch oid {
        case byteaOid:
            if let data = LibPQByteaDecoder.decode(bytes: bytes) {
                sink.appendBytes(column: column, data)
            } else {
                sink.appendText(column: column, bytes)
            }
        case booleanOid:
            sink.appendText(column: column, utf8: text(from: bytes) == "t" ? "true" : "false")
        default:
            sink.appendText(column: column, bytes)
        }
    }

    static func text(from bytes: UnsafeRawBufferPointer) -> String {
        String(decoding: bytes, as: UTF8.self) // swiftlint:disable:this optional_data_string_conversion
    }
}
