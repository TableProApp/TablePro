import Foundation
import TableProWireIO
import Testing

struct JSONReplyReaderTests {
    private static let hits: [JSONReplyLimit.Step] = [.member("hits"), .member("hits")]
    private static let search = Data(#"""
    {"took":3, "note":"a \"hits\": [1]", "hits" : {"total":{"value":3},"hits":[
      {"_id":"1","_source":{"t":"}],\\","hits":{"hits":[7,8]}}},
      {"_id":"2","_source":{"t":"bb"}} ,
      {"_id":"3","_source":{"t":"ccc"}}
    ]},"aggregations":{"n":{"value":1}}}
    """#.utf8)

    private static func limit(
        _ paths: [[JSONReplyLimit.Step]],
        rowCap: Int? = nil,
        byteLimit: Int = .max,
        isEnough: @escaping @Sendable (Data) -> Bool = { _ in true }
    ) -> JSONReplyLimit {
        JSONReplyLimit(rowArrays: paths, rowCap: rowCap, byteLimit: byteLimit, isEnough: isEnough) { _ in 10 }
    }

    private static func read(_ body: Data, _ limit: JSONReplyLimit, by size: Int = 1) -> LimitedJSONReply {
        var reader = JSONReplyReader(limit)
        for start in stride(from: 0, to: body.count, by: size) {
            reader.read(body[start ..< min(start + size, body.count)])
        }
        return reader.reply()
    }

    private static func json(_ text: String) -> NSObject? {
        try? JSONSerialization.jsonObject(with: Data(text.utf8), options: [.fragmentsAllowed]) as? NSObject
    }

    private static func json(_ reply: LimitedJSONReply) -> NSObject? {
        try? JSONSerialization.jsonObject(with: reply.body, options: [.fragmentsAllowed]) as? NSObject
    }

    @Test("A reply inside the limit comes out byte for byte, however it is split", arguments: [1, 7, 4_096])
    func wholeReply(size: Int) {
        let reply = Self.read(Self.search, Self.limit([Self.hits]), by: size)
        #expect(reply.body == Self.search)
        #expect(!reply.isCut)
        #expect(reply.rows == 3)
        #expect(reply.bytes == 30)
    }

    @Test("The row that crosses the byte limit is the last one, and the reply is still one document", arguments: [1, 7, 4_096])
    func cutsAfterTheCrossingRow(size: Int) {
        let reply = Self.read(Self.search, Self.limit([Self.hits], byteLimit: 15), by: size)
        #expect(reply.isCut)
        #expect(reply.rows == 2)
        #expect(Self.json(reply) == Self.json(#"""
        {"took":3,"note":"a \"hits\": [1]","hits":{"total":{"value":3},"hits":[
        {"_id":"1","_source":{"t":"}],\\","hits":{"hits":[7,8]}}},{"_id":"2","_source":{"t":"bb"}}]}}
        """#))
    }

    @Test("Exactly the limit is not past it")
    func exactLimit() {
        #expect(!Self.read(Self.search, Self.limit([Self.hits], byteLimit: 30)).isCut)
        #expect(Self.read(Self.search, Self.limit([Self.hits], byteLimit: 29)).isCut)
    }

    @Test("One row past the cap is kept, which tells a cut reply from one that ended at the cap")
    func rowCap() {
        #expect(Self.read(Self.search, Self.limit([Self.hits], rowCap: 1)).rows == 2)
        #expect(!Self.read(Self.search, Self.limit([Self.hits], rowCap: 3)).isCut)
        #expect(!Self.read(Self.search, Self.limit([Self.hits], rowCap: 0)).isCut)
    }

    @Test("A reply whose decoder still needs a later member drops the rows left and keeps the rest")
    func readsOnForLaterMembers() {
        let body = Data(#"{"result":{"rows":[1,2 , 3,[4]],"schema":["n"]},"success":true}"#.utf8)
        let limit = Self.limit([[.member("result"), .member("rows")]], byteLimit: 5) { reply in
            String(data: reply, encoding: .utf8)?.contains("schema") == true
        }
        let reply = Self.read(body, limit)
        #expect(reply.isCut)
        #expect(String(data: reply.body, encoding: .utf8) == #"{"result":{"rows":[1],"schema":["n"]},"success":true}"#)
    }

    @Test("A reply read to its end drops only the rows past the limit")
    func readsToTheEnd() {
        let body = Data(#"{"results":[{"hits":[1, 2, 3]},{"hits":[ 4 ],"error":"no"}]}"#.utf8)
        let path: [JSONReplyLimit.Step] = [.member("results"), .anyElement, .member("hits")]
        let reply = Self.read(body, Self.limit([path], byteLimit: 15).readingToTheEnd())
        #expect(reply.isCut)
        #expect(Self.json(reply) == Self.json(#"{"results":[{"hits":[1,2]},{"hits":[],"error":"no"}]}"#))
    }

    @Test("Rows are counted across every array the path names")
    func severalArrays() {
        let body = Data(#"{"results":[{"hits":[1,2],"n":1},{"hits":[3,4]},{"hits":[5]}]}"#.utf8)
        let path: [JSONReplyLimit.Step] = [.member("results"), .anyElement, .member("hits")]
        let reply = Self.read(body, Self.limit([path], byteLimit: 25))
        #expect(String(data: reply.body, encoding: .utf8) == #"{"results":[{"hits":[1,2],"n":1},{"hits":[3]}]}"#)
    }

    @Test("A reply that is itself the array of rows is cut too")
    func topLevelArray() {
        let reply = Self.read(Data(#"["a,b","c]",true, null,-1.5e3]"#.utf8), Self.limit([[]], byteLimit: 35))
        #expect(Self.json(reply) == Self.json(#"["a,b","c]",true,null]"#))
    }

    @Test("An element that shows no row is kept and not counted")
    func elementsWithoutARow() {
        let limit = JSONReplyLimit(rowArrays: [[]], rowCap: nil, byteLimit: 5) { $0.count > 2 ? 10 : nil }
        let reply = Self.read(Data(#"[{},{},{"a":1},{"b":2}]"#.utf8), limit)
        #expect(String(data: reply.body, encoding: .utf8) == #"[{},{},{"a":1}]"#)
        #expect(reply.rows == 1)
    }

    @Test("A reply that ends too early, or is not JSON, is not mended", arguments: [
        #"{"hits":{"hits":[{"_id":"1"},{"_id""#, #"{"hits":{"hits":[1,]}}"#, "<html>busy</html>", "", "}]}"
    ])
    func brokenReplies(text: String) {
        let reply = Self.read(Data(text.utf8), Self.limit([Self.hits]))
        #expect(String(data: reply.body, encoding: .utf8) == text)
        #expect(!reply.isCut)
    }

    @Test("What is left of a limit starts where the last reply ended")
    func limitLeft() {
        let limit = Self.limit([[]], rowCap: 4, byteLimit: 35).less(rows: 3, bytes: 30)
        #expect(limit.maximumRows == 2)
        #expect(Self.read(Data("[1,2,3]".utf8), limit).rows == 1)
    }
}
