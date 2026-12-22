import Foundation
@testable import TableProInfluxDBCore
import Testing

struct InfluxBoundedV2Tests {
    private static let flux = Data([
        "#datatype,string,long,dateTime:RFC3339,string,double",
        ",result,table,_time,host,_value",
        ",_result,0,2024-10-27T03:33:20Z,a,12.5",
        ",_result,1,2024-10-27T03:34:20Z,b,50.1",
        "",
        "#datatype,string,long,dateTime:RFC3339,string,long",
        ",result,table,_time,region,count",
        ",_result,2,2024-10-27T03:33:20Z,eu,2",
        "",
        "",
    ].joined(separator: "\r\n").utf8)

    private func read(_ body: Data, by size: Int, into reader: inout InfluxBoundedFluxCSV) throws {
        for start in stride(from: 0, to: body.count, by: size) {
            try reader.consume(body[start ..< min(start + size, body.count)])
        }
    }

    @Test("A Flux body inside both limits reads as the whole decoder reads it, however it is split")
    func wholeFluxBody() throws {
        let whole = try InfluxResponseDecoder.decodeFluxCSV(Self.flux)
        for size in [1, 9, Self.flux.count] {
            var reader = InfluxBoundedFluxCSV(rowLimit: 100, byteLimit: 10_000)
            try read(Self.flux, by: size, into: &reader)
            let table = try reader.finish()
            #expect(table == whole)
            #expect(!reader.isFull)
        }
    }

    @Test("A Flux read keeps the row that crosses the byte limit and never reads the next table's header")
    func fluxCrossingRow() throws {
        // A row is a one byte table, a 20 byte time, a one byte host and its value.
        var reader = InfluxBoundedFluxCSV(rowLimit: 100, byteLimit: 30)
        try reader.consume(Self.flux)
        let table = try reader.finish()
        #expect(reader.isFull)
        #expect(table.columns == ["table", "_time", "host", "_value"])
        #expect(table.rows == [
            ["0", "2024-10-27T03:33:20Z", "a", "12.5"],
            ["1", "2024-10-27T03:34:20Z", "b", "50.1"],
        ])
    }

    @Test("A Flux read fills its row limit only when a row goes past it")
    func fluxRowLimit() throws {
        var exact = InfluxBoundedFluxCSV(rowLimit: 3, byteLimit: 10_000)
        try exact.consume(Self.flux)
        let exactRows = try exact.finish().rows
        #expect(exactRows.count == 3)
        #expect(!exact.isFull)

        var past = InfluxBoundedFluxCSV(rowLimit: 2, byteLimit: 10_000)
        try past.consume(Self.flux)
        let pastRows = try past.finish().rows
        #expect(pastRows.count == 2)
        #expect(past.isFull)
    }

    @Test("A Flux error table still throws the server's message")
    func fluxErrorThrows() {
        let body = Data([
            "#datatype,string,string",
            ",error,reference",
            #","runtime error @2:4-2:20: filter: type conflict","#,
            "",
        ].joined(separator: "\r\n").utf8)
        #expect(throws: InfluxError.query("runtime error @2:4-2:20: filter: type conflict")) {
            var reader = InfluxBoundedFluxCSV(rowLimit: 100, byteLimit: 10_000)
            try reader.consume(body)
        }
    }
}
