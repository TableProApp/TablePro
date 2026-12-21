import Foundation
@testable import TableProInfluxDBCore
import Testing

struct InfluxBoundedCSVTests {
    private static let body = Data("""
        time,host,load
        2026-01-01T00:00:00,a,1
        2026-01-01T00:00:01,b,
        2026-01-01T00:00:02,c,3.5
        """.utf8)

    @Test("A body inside both limits reads as the whole decoder reads it, however it is split")
    func wholeBody() throws {
        let whole = try InfluxResponseDecoder.decodeV3CSV(Self.body)
        for size in [1, 7, Self.body.count] {
            var reader = InfluxBoundedCSV(rowLimit: 100, byteLimit: 10_000)
            for start in stride(from: 0, to: Self.body.count, by: size) {
                try reader.consume(Self.body[start ..< min(start + size, Self.body.count)])
            }
            #expect(try reader.finish() == whole)
            #expect(!reader.isFull)
        }
    }

    @Test("The row that crosses the byte limit is kept and no row after it")
    func crossingRow() throws {
        // A row is a 20 byte timestamp, a one byte host and its load.
        var reader = InfluxBoundedCSV(rowLimit: 100, byteLimit: 22)
        try reader.consume(Self.body)
        #expect(reader.isFull)
        #expect(try reader.finish().rows == [
            ["2026-01-01T00:00:00Z", "a", "1"],
            ["2026-01-01T00:00:01Z", "b", nil]
        ])
    }

    @Test("A row that only reaches the byte limit does not fill it")
    func reachingTheLimit() throws {
        var reader = InfluxBoundedCSV(rowLimit: 100, byteLimit: 22)
        try reader.consume(Data("time,host,load\n2026-01-01T00:00:00,a,1\n".utf8))
        #expect(!reader.isFull)
        #expect(try reader.finish().rows.count == 1)
    }

    @Test("A full reader ignores the chunks after it")
    func ignoresLaterChunks() throws {
        var reader = InfluxBoundedCSV(rowLimit: 100, byteLimit: 1)
        try reader.consume(Data("v\nlong\n".utf8))
        try reader.consume(Data("next\n".utf8))
        #expect(try reader.finish().rows == [["long"]])
    }

    @Test("The row limit fills only when a row goes past it")
    func rowLimit() throws {
        var exact = InfluxBoundedCSV(rowLimit: 2, byteLimit: 10_000)
        try exact.consume(Data("v\n1\n2\n".utf8))
        #expect(try exact.finish().rows == [["1"], ["2"]])
        #expect(!exact.isFull)

        var past = InfluxBoundedCSV(rowLimit: 2, byteLimit: 10_000)
        try past.consume(Data("v\n1\n2\nx\n".utf8))
        let table = try past.finish()
        #expect(past.isFull)
        #expect(table.rows == [["1"], ["2"]])
        #expect(table.typeNames == ["integer"])
    }

    @Test("A body with a header and no rows keeps its columns")
    func headerOnly() throws {
        var reader = InfluxBoundedCSV(rowLimit: 2, byteLimit: 10)
        try reader.consume(Data("time,host\n".utf8))
        #expect(try reader.finish().columns == ["time", "host"])
        #expect(!reader.isFull)
    }
}
