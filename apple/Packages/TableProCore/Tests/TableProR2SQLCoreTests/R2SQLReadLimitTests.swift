import Foundation
@testable import TableProR2SQLCore
import TableProWireIO
import Testing

struct R2SQLReadLimitTests {
    private static let schema = #"""
    "schema":[{"name":"id","descriptor":{"type":{"name":"int64"},"nullable":false}},
              {"name":"note","descriptor":{"type":{"name":"utf8"},"nullable":true}},
              {"name":"raw","descriptor":{"type":{"name":"bytes"},"nullable":true}}]
    """#
    private static let rows = #""rows":[{"id":1,"note":"first!"},{"id":2,"note":"second"},{"id":3,"raw":"AAEC"}]"#

    private static func read(_ body: String, rowCap: Int? = nil, byteLimit: Int) throws -> (R2SQLResult, isCut: Bool) {
        var reader = JSONReplyReader(R2SQLReadLimit.reply(rowCap: rowCap, byteLimit: byteLimit))
        reader.read(Data(body.utf8))
        let reply = reader.reply()
        let response = R2SQLHTTPResponse(statusCode: 200, body: reply.body, isCut: reply.isCut)
        return (try R2SQLResponseDecoder.decode(response), reply.isCut)
    }

    @Test("A read under a byte limit keeps the row that crosses it, whichever order the reply names its members in", arguments: [
        #"{"success":true,"errors":[],"result":{\#(schema),\#(rows)}}"#,
        #"{"result":{\#(schema),\#(rows)},"success":true,"errors":[]}"#,
        #"{"result":{\#(rows),\#(schema)},"success":true,"errors":[]}"#
    ])
    func keepsTheCrossingRow(body: String) throws {
        let (result, isCut) = try Self.read(body, byteLimit: 8)
        #expect(isCut)
        #expect(result.schema.map(\.name) == ["id", "note", "raw"])
        #expect(R2SQLRowMapper.map(result).rows == [
            [.text("1"), .text("first!"), .null],
            [.text("2"), .text("second"), .null]
        ])
    }

    @Test("A result inside the limit reads as it does without one")
    func wholeResult() throws {
        let body = #"{"success":true,"result":{\#(Self.schema),\#(Self.rows)}}"#
        let (result, isCut) = try Self.read(body, rowCap: 3, byteLimit: 1_000)
        #expect(!isCut)
        #expect(result == (try R2SQLResponseDecoder.decode(R2SQLHTTPResponse(statusCode: 200, body: Data(body.utf8)))))
        #expect(R2SQLRowMapper.map(result).rows.last == [.text("3"), .null, .bytes([0, 1, 2])])
    }

    @Test("A cell counts as the least it can show, so the read never stops short of the limit", arguments: [
        (#"{"raw":"AAEC","id":7}"#, 4), (#"{"f":1e20}"#, 5), (#"{"n":12345678901234567890}"#, 20), ("{}", 0)
    ])
    func cellsCountTheLeastTheyShow(row: String, bytes: Int) {
        #expect(R2SQLReadLimit.reply(rowCap: nil, byteLimit: 100).rowBytes(Data(row.utf8)) == bytes)
    }

    @Test("A cut reply is a result only if its envelope says the query succeeded", arguments: [
        #"{"result":{\#(schema),\#(rows)},"success":false,"errors":[]}"#,
        #"{"result":{\#(schema),\#(rows)}}"#
    ])
    func envelopeAfterTheRows(body: String) {
        #expect(throws: R2SQLError.self) { try Self.read(body, byteLimit: 8) }
    }

    @Test("A failure keeps its message")
    func failure() {
        let body = Data(#"{"success":false,"errors":[{"code":1,"message":"no such table"}],"result":null}"#.utf8)
        #expect(throws: R2SQLError.api(status: 400, errors: [R2SQLAPIError(code: 1, message: "no such table")])) {
            try R2SQLResponseDecoder.decode(R2SQLHTTPResponse(statusCode: 400, body: body))
        }
    }
}
