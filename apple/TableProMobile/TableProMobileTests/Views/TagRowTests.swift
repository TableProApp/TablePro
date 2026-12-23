@testable import TableProMobile
import Testing

struct TagRowTests {
    @Test("A tag's number says it counts connections", arguments: [
        (0, "0 connections"), (1, "1 connection"), (12, "12 connections")
    ])
    func usageNamesWhatItCounts(_ count: Int, _ expected: String) {
        #expect(TagRow.usage(connectionCount: count) == expected)
    }
}
