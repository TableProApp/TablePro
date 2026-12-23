import Foundation
import TableProElasticsearchCore
import TableProWireIO
import Testing

struct ElasticsearchHitReplyTests {
    @Test("A search under a byte limit keeps the hit that crosses it")
    func keepsTheCrossingHit() throws {
        let body = #"{"took":1,"hits":{"total":{"value":4},"hits":[{"_id":"a"},{"_id":"bb"},{"_id":"c"},{"_id":"d"}]}}"#
        var reader = JSONReplyReader(ElasticsearchHitReply.limit(rowCap: nil, byteLimit: 2) { hit in
            (hit["_id"] as? String)?.utf8.count ?? 0
        })
        reader.read(Data(body.utf8))
        let json = try JSONSerialization.jsonObject(with: reader.reply().body) as? [String: Any]
        let hits = (json?["hits"] as? [String: Any])?["hits"] as? [[String: String]]
        #expect(hits == [["_id": "a"], ["_id": "bb"]])
        #expect(reader.isCut)
    }

    @Test("A console search is cut only when hits are all it answers", arguments: [
        ("GET", "/logs/_search", nil, true),
        ("POST", "/logs/_search?size=10000&sort=ts", #"{"query":{"match_all":{}}}"#, true),
        ("GET", "/_search", "", true),
        ("GET", "/logs/_search", #"{"aggs":{"n":{"value_count":{"field":"a"}}}}"#, false),
        ("GET", "/logs/_search", #"{"aggregations":{}}"#, false),
        ("GET", "/logs/_search", #"{"suggest":{}}"#, false),
        ("GET", "/logs/_search?suggest_field=a&suggest_text=b", nil, false),
        ("GET", "/logs/_search?source=%7B%22aggs%22%3A%7B%7D%7D", nil, false),
        ("GET", "/logs/_search", "{not json", false),
        ("GET", "/logs/_msearch", "{}", false),
        ("GET", "/_cat/indices?format=json", nil, false),
        ("DELETE", "/logs/_search", nil, false)
    ] as [(String, String, String?, Bool)])
    func consoleSearches(method: String, path: String, body: String?, expected: Bool) {
        #expect(ElasticsearchHitReply.isAllOf(method: method, path: path, body: body) == expected)
    }
}
