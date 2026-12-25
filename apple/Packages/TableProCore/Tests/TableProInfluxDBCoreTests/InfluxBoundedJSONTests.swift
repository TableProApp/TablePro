import Foundation
@testable import TableProInfluxDBCore
import Testing

struct InfluxBoundedJSONTests {
    private static let body = Data(#"""
    {"results":[{"statement_id":0,"series":[
      {"name":"cpu","tags":{"host":"a"},"columns":["time","used"],"values":[["t1",10],["t2",20]]},
      {"name":"mem","tags":{"host":"b"},"columns":["time","free"],"values":[["t3",null],["t4",7]]}
    ]}]}
    """#.utf8)

    private static func read(
        _ statement: String = "SELECT * FROM cpu",
        rowLimit: Int = 100,
        byteLimit: Int
    ) throws -> (table: InfluxResultTable, isFull: Bool) {
        var reader = InfluxBoundedJSON(statement: statement, rowLimit: rowLimit, byteLimit: byteLimit)
        for start in stride(from: 0, to: body.count, by: 11) {
            reader.consume(body[start ..< min(start + 11, body.count)])
        }
        return (try reader.finish(), reader.isTruncated)
    }

    @Test("An InfluxQL body inside the limit reads as the whole decoder reads it")
    func wholeBody() throws {
        let read = try Self.read(byteLimit: 1_000)
        #expect(!read.isFull)
        #expect(read.table == (try InfluxResponseDecoder.decodeV1JSON(Self.body)))
    }

    @Test("The row that crosses the byte limit is the last, with the columns of the series read")
    func crossingRow() throws {
        let read = try Self.read(byteLimit: 5)
        #expect(read.isFull)
        #expect(read.table.columns == ["host", "time", "used"])
        #expect(read.table.rows == [["a", "t1", "10"], ["a", "t2", "20"]])
    }

    @Test("Rows cut from several measurements keep the columns of the whole result, the measurement's own included")
    func severalMeasurements() throws {
        let whole = try InfluxResponseDecoder.decodeV1JSON(Self.body)
        let read = try Self.read("SELECT * FROM /.*/", byteLimit: 5)
        #expect(read.isFull)
        #expect(read.table.columns == whole.columns)
        #expect(read.table.rows == Array(whole.rows.prefix(2)))
    }

    @Test("Only a plain SELECT from one name reads one measurement", arguments: [
        ("SELECT * FROM cpu", true),
        ("select mean(\"a, b\"), max(c) from \"db\".\"rp\".\"my cpu\"\nwhere time > now() - 1h group by host, time(1m) fill(0);", true),
        ("SELECT a / b FROM cpu LIMIT 5", true),
        ("SELECT * FROM cpu, mem", false),
        ("SELECT * FROM cpu,mem", false),
        ("SELECT * FROM /cpu.*/", false),
        ("SELECT * FROM db../cpu.*/", false),
        ("SELECT * FROM (SELECT * FROM cpu)", false),
        ("SHOW TAG KEYS FROM cpu", false)
    ])
    func readsOneMeasurement(statement: String, expected: Bool) {
        #expect(InfluxQLText.readsOneMeasurement(statement) == expected)
    }

    @Test("The limit runs on into the next series")
    func acrossSeries() throws {
        let read = try Self.read(byteLimit: 10)
        #expect(read.table.columns == ["name", "host", "time", "used", "free"])
        #expect(read.table.rows.map { $0[2] } == ["t1", "t2", "t3"])
    }

    @Test("A row counts the tags its series shows in it, except under a value column of the same name")
    func tagsCount() throws {
        func rowsRead(tags: String, byteLimit: Int) throws -> Int {
            let series = (0 ..< 9).map { index in
                #"{"name":"cpu","tags":{\#(tags)},"columns":["time","used"],"values":[["t\#(index)",1]]}"#
            }
            var reader = InfluxBoundedJSON(statement: "SELECT * FROM cpu GROUP BY *", rowLimit: 100, byteLimit: byteLimit)
            reader.consume(Data(#"{"results":[{"series":[\#(series.joined(separator: ","))]}]}"#.utf8))
            return try reader.finish().rows.count
        }
        #expect(try rowsRead(tags: #""host":"0123456789""#, byteLimit: 25) == 2)
        #expect(try rowsRead(tags: #""used":"0123456789""#, byteLimit: 25) == 9)
    }

    @Test("One row past the row limit says there were more")
    func rowLimit() throws {
        #expect(try Self.read(rowLimit: 1, byteLimit: 1_000).table.rows.count == 2)
        #expect(try !Self.read(rowLimit: 4, byteLimit: 1_000).isFull)
    }

    @Test("A statement the server refuses still throws its message")
    func refusedStatement() {
        var reader = InfluxBoundedJSON(statement: "SELECT * FROM cpu GROUP BY *", rowLimit: 10, byteLimit: 10)
        reader.consume(Data(#"{"results":[{"statement_id":0,"error":"database not found"}]}"#.utf8))
        #expect(throws: InfluxError.query("database not found")) { try reader.finish() }
    }
}
