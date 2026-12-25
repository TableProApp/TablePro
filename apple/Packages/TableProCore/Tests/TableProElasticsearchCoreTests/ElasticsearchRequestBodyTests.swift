import Foundation
import TableProElasticsearchCore
import Testing

struct ElasticsearchRequestBodyTests {
    private static let bulk = #"{"index":{"_index":"orders","_id":"1"}}"# + "\n" + #"{"total":1}"#

    private func text(_ body: String) -> String? {
        String(data: ElasticsearchRequestBody.data(for: body), encoding: .utf8)
    }

    @Test("A body of one document per line ends with the line break _bulk and _msearch ask for")
    func endsWithALineBreak() {
        #expect(text(Self.bulk) == Self.bulk + "\n")
    }

    @Test("A body that already ends with a line break is sent as it is", arguments: ["\n", "\r\n"])
    func keepsItsOwnLineBreak(ending: String) {
        #expect(text(Self.bulk + ending) == Self.bulk + ending)
    }

    @Test("A single JSON document reads the same with the line break after it")
    func leavesOneDocumentUnchanged() throws {
        let data = ElasticsearchRequestBody.data(for: #"{"size":3}"#)
        let object = try #require(try JSONSerialization.jsonObject(with: data) as? [String: Int])

        #expect(object == ["size": 3])
    }
}
