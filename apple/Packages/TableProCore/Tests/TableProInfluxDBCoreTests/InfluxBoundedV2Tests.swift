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

    // One body of the `cpu` series for host `a`, holding these points.
    private static func body(_ points: String, partial: Bool = false) -> String {
        let flag = partial ? #","partial":true"# : ""
        return #"{"results":[{"statement_id":0,"series":[{"name":"cpu","tags":{"host":"a"},"columns":["time","usage"],"#
            + #""values":[\#(points)]\#(flag)}]\#(flag)}]}"#
    }

    // Two chunk lines of the same series, as 2.x writes a series longer than `chunk_size`.
    private static let chunks = Data((
        body(#"["2024-10-27T03:30:00Z",12.5],["2024-10-27T03:31:00Z",13]"#, partial: true) + "\n"
            + body(#"["2024-10-27T03:32:00Z",14]"#) + "\n"
    ).utf8)

    private static let whole = Data(
        body(#"["2024-10-27T03:30:00Z",12.5],["2024-10-27T03:31:00Z",13],["2024-10-27T03:32:00Z",14]"#).utf8
    )

    private func read(_ body: Data, by size: Int, into reader: inout InfluxBoundedFluxCSV) throws {
        for start in stride(from: 0, to: body.count, by: size) {
            try reader.consume(body[start ..< min(start + size, body.count)])
        }
    }

    private func read(_ body: Data, by size: Int, into reader: inout InfluxBoundedV1Chunks) throws {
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

    @Test("InfluxQL chunks inside both limits read as the same rows in one body, however they are split")
    func wholeChunkedBody() throws {
        let whole = try InfluxResponseDecoder.decodeV1JSON(Self.whole)
        for size in [1, 17, Self.chunks.count] {
            var reader = InfluxBoundedV1Chunks(rowLimit: 100, byteLimit: 10_000)
            try read(Self.chunks, by: size, into: &reader)
            let table = try reader.finish()
            #expect(table == whole)
            #expect(!reader.isFull)
        }
    }

    @Test("An InfluxQL read keeps the point that crosses the byte limit and none after it")
    func chunkCrossingRow() throws {
        // A point is a one byte tag, a 20 byte time and its value.
        var reader = InfluxBoundedV1Chunks(rowLimit: 100, byteLimit: 25)
        try reader.consume(Self.chunks)
        let table = try reader.finish()
        #expect(reader.isFull)
        #expect(table.rows == [
            ["a", "2024-10-27T03:30:00Z", "12.5"],
            ["a", "2024-10-27T03:31:00Z", "13"],
        ])
    }

    @Test("An InfluxQL read over several measurements counts the name cell each row gets")
    func chunkMeasurementNames() throws {
        let first = String(repeating: "a", count: 40)
        let second = String(repeating: "b", count: 40)
        func line(_ name: String, _ points: String) -> String {
            #"{"results":[{"statement_id":0,"series":[{"name":"\#(name)","columns":["time","v"],"#
                + #""values":[\#(points)]}]}]}"# + "\n"
        }
        let body = Data((
            line(first, #"["2024-10-27T03:30:00Z",1],["2024-10-27T03:31:00Z",2]"#)
                + line(second, #"["2024-10-27T03:30:00Z",3],["2024-10-27T03:31:00Z",4]"#)
        ).utf8)
        // A point is a 20 byte time and a one byte value, 84 bytes for all four, and 61 with its name.
        var reader = InfluxBoundedV1Chunks(rowLimit: 100, byteLimit: 100)
        try reader.consume(body)
        let table = try reader.finish()
        #expect(reader.isFull)
        #expect(table.columns == ["name", "time", "v"])
        #expect(table.rows == [
            [first, "2024-10-27T03:30:00Z", "1"],
            [first, "2024-10-27T03:31:00Z", "2"],
        ])
    }

    @Test("An InfluxQL read fills its row limit only when a point goes past it")
    func chunkRowLimit() throws {
        var exact = InfluxBoundedV1Chunks(rowLimit: 3, byteLimit: 10_000)
        try exact.consume(Self.chunks)
        let exactRows = try exact.finish().rows
        #expect(exactRows.count == 3)
        #expect(!exact.isFull)

        var past = InfluxBoundedV1Chunks(rowLimit: 1, byteLimit: 10_000)
        try past.consume(Self.chunks)
        let pastRows = try past.finish().rows
        #expect(pastRows == [["a", "2024-10-27T03:30:00Z", "12.5"]])
        #expect(past.isFull)
    }

    @Test("An InfluxQL chunk that carries an error throws it")
    func chunkErrorThrows() {
        let line = Data((#"{"results":[{"statement_id":0,"error":"database not found: nope"}]}"# + "\n").utf8)
        #expect(throws: InfluxError.query("database not found: nope")) {
            var reader = InfluxBoundedV1Chunks(rowLimit: 100, byteLimit: 10_000)
            try reader.consume(line)
        }
    }
}
